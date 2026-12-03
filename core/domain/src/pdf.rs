//! PDF through PDFium (`pdfium.dll`, loaded at run time from the program
//! folder): page sizes, the outline, metadata and page rendering.
//!
//! PDFium is not thread-safe but has no thread affinity, so [`PdfEngine`]
//! may move between threads as long as no two calls overlap. [`crate::Core`]
//! keeps it behind one mutex. Documents are read through a callback from an
//! open file, so a large PDF is never loaded into memory whole.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_uint, c_ulong, c_void};
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::path::Path;

use libloading::os::windows::{Library, Symbol};

use crate::book::{PageHit, PagePoint, SearchOptions, Selection, TextLine, TextRect};
use crate::browse::Region;
use crate::text::{collapse_whitespace, utf16le};
use crate::{Error, ErrorKind, Result, TocEntry};

type Document = *mut c_void;
type Page = *mut c_void;
type BitmapHandle = *mut c_void;
type Bookmark = *mut c_void;
type Dest = *mut c_void;
type Action = *mut c_void;
type TextPage = *mut c_void;
type SearchHandle = *mut c_void;
type PageObject = *mut c_void;

mod inspection;
use inspection::{ImageMetadata, Matrix};

#[repr(C)]
struct SizeF {
    width: f32,
    height: f32,
}

/// FPDF_FILEACCESS. `c_ulong` is 32 bits on Windows, so PDFium reads files up to 4 GB this way.
#[repr(C)]
struct FileAccess {
    file_len: c_ulong,
    get_block: unsafe extern "C" fn(param: *mut c_void, position: c_ulong, buffer: *mut u8, size: c_ulong) -> c_int,
    param: *mut c_void,
}

/// The file and the access record PDFium reads through; both must outlive the document.
struct Source {
    file: File,
    access: FileAccess,
}

const FPDF_ERR_FILE: c_ulong = 2;
const FPDF_ERR_FORMAT: c_ulong = 3;
const FPDF_ERR_PASSWORD: c_ulong = 4;
const FPDF_ERR_SECURITY: c_ulong = 5;
const FPDF_ANNOT: c_int = 0x01;
const FPDF_BITMAP_BGRA: c_int = 4;
const PDFACTION_GOTO: c_ulong = 1;
const FPDF_MATCHCASE: c_ulong = 0x1;
const FPDF_MATCHWHOLEWORD: c_ulong = 0x2;
/// Matches found on one page beyond this are dropped.
pub(crate) const MAX_PAGE_HITS: usize = 1000;
/// Characters of context on each side of a match.
const CONTEXT: c_int = 40;
/// Points of tolerance when finding the character under the pointer.
const HIT_TOLERANCE: f64 = 4.0;
/// Device units per point for converting between page space and fractions of
/// the page, fine enough that rounding to whole units does not show.
const UNITS_PER_POINT: f32 = 64.0;
const MAX_OUTLINE: usize = 20_000;
const MAX_OUTLINE_DEPTH: u32 = 16;
/// Largest bitmap rendered: 16384 pixels on a side and 128 megapixels in all.
pub const MAX_SIDE: u32 = 16_384;
pub const MAX_PIXELS: u64 = 128 * 1024 * 1024;

/// Reads `size` bytes at `position` for PDFium. Never panics: it runs inside a C callback.
unsafe extern "C" fn read_block(param: *mut c_void, position: c_ulong, buffer: *mut u8, size: c_ulong) -> c_int {
    if param.is_null() || (buffer.is_null() && size > 0) {
        return 0;
    }
    // SAFETY: `param` is the `File` inside a live boxed `Source` (set in `open`);
    // PDFium passes a buffer writable for `size` bytes.
    let (file, buffer) = unsafe { (&*(param as *const File), std::slice::from_raw_parts_mut(buffer, size as usize)) };
    let mut done = 0usize;
    while done < buffer.len() {
        match file.seek_read(&mut buffer[done..], u64::from(position) + done as u64) {
            Ok(0) | Err(_) => return 0,
            Ok(n) => done += n,
        }
    }
    1
}

macro_rules! api {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Api {
            /// # Safety
            /// `library` must be a PDFium build whose exports have these signatures.
            #[allow(non_snake_case)]
            unsafe fn load(library: &Library) -> std::result::Result<Self, String> {
                $(
                    // SAFETY: the caller vouches for the export's signature.
                    let $name: Symbol<unsafe extern "C" fn($($arg),*) $(-> $ret)?> =
                        unsafe { library.get(concat!(stringify!($name), "\0").as_bytes()) }
                            .map_err(|e| format!("{} is missing: {e}", stringify!($name)))?;
                    let $name = *$name;
                )*
                Ok(Self { $($name,)* })
            }
        }
    };
}

api! {
    FPDF_InitLibrary: fn();
    FPDF_GetLastError: fn() -> c_ulong;
    FPDF_LoadCustomDocument: fn(*mut FileAccess, *const u8) -> Document;
    FPDF_CloseDocument: fn(Document);
    FPDF_GetPageCount: fn(Document) -> c_int;
    FPDF_GetFileVersion: fn(Document, *mut c_int) -> c_int;
    FPDF_GetPageSizeByIndexF: fn(Document, c_int, *mut SizeF) -> c_int;
    FPDF_GetMetaText: fn(Document, *const u8, *mut c_void, c_ulong) -> c_ulong;
    FPDF_LoadPage: fn(Document, c_int) -> Page;
    FPDF_ClosePage: fn(Page);
    FPDFPage_CountObjects: fn(Page) -> c_int;
    FPDFPage_GetObject: fn(Page, c_int) -> PageObject;
    FPDFPageObj_GetType: fn(PageObject) -> c_int;
    FPDFPageObj_GetMatrix: fn(PageObject, *mut Matrix) -> c_int;
    FPDFFormObj_CountObjects: fn(PageObject) -> c_int;
    FPDFFormObj_GetObject: fn(PageObject, c_ulong) -> PageObject;
    FPDFImageObj_GetImageMetadata: fn(PageObject, Page, *mut ImageMetadata) -> c_int;
    FPDFImageObj_GetImageFilterCount: fn(PageObject) -> c_int;
    FPDFImageObj_GetImageFilter: fn(PageObject, c_int, *mut c_void, c_ulong) -> c_ulong;
    FPDF_RenderPageBitmap: fn(BitmapHandle, Page, c_int, c_int, c_int, c_int, c_int, c_int);
    FPDFBitmap_CreateEx: fn(c_int, c_int, c_int, *mut c_void, c_int) -> BitmapHandle;
    FPDFBitmap_FillRect: fn(BitmapHandle, c_int, c_int, c_int, c_int, c_ulong) -> c_int;
    FPDFBitmap_Destroy: fn(BitmapHandle);
    FPDFBookmark_GetFirstChild: fn(Document, Bookmark) -> Bookmark;
    FPDFBookmark_GetNextSibling: fn(Document, Bookmark) -> Bookmark;
    FPDFBookmark_GetTitle: fn(Bookmark, *mut c_void, c_ulong) -> c_ulong;
    FPDFBookmark_GetDest: fn(Document, Bookmark) -> Dest;
    FPDFBookmark_GetAction: fn(Bookmark) -> Action;
    FPDFAction_GetType: fn(Action) -> c_ulong;
    FPDFAction_GetDest: fn(Document, Action) -> Dest;
    FPDFDest_GetDestPageIndex: fn(Document, Dest) -> c_int;
    FPDF_PageToDevice: fn(Page, c_int, c_int, c_int, c_int, c_int, f64, f64, *mut c_int, *mut c_int) -> c_int;
    FPDF_DeviceToPage: fn(Page, c_int, c_int, c_int, c_int, c_int, c_int, c_int, *mut f64, *mut f64) -> c_int;
    FPDFText_LoadPage: fn(Page) -> TextPage;
    FPDFText_ClosePage: fn(TextPage);
    FPDFText_CountChars: fn(TextPage) -> c_int;
    FPDFText_GetUnicode: fn(TextPage, c_int) -> u32;
    FPDFText_GetFontSize: fn(TextPage, c_int) -> f64;
    FPDFText_GetText: fn(TextPage, c_int, c_int, *mut u16) -> c_int;
    FPDFText_CountRects: fn(TextPage, c_int, c_int) -> c_int;
    FPDFText_GetRect: fn(TextPage, c_int, *mut f64, *mut f64, *mut f64, *mut f64) -> c_int;
    FPDFText_GetCharIndexAtPos: fn(TextPage, f64, f64, f64, f64) -> c_int;
    FPDFText_GetCharBox: fn(TextPage, c_int, *mut f64, *mut f64, *mut f64, *mut f64) -> c_int;
    FPDFText_FindStart: fn(TextPage, *const u16, c_ulong, c_int) -> SearchHandle;
    FPDFText_FindNext: fn(SearchHandle) -> c_int;
    FPDFText_GetSchResultIndex: fn(SearchHandle) -> c_int;
    FPDFText_GetSchCount: fn(SearchHandle) -> c_int;
    FPDFText_FindClose: fn(SearchHandle);
}

/// What is read from a PDF when it is opened.
pub struct PdfInfo {
    pub title: String,
    pub authors: String,
    pub pages: Vec<(f32, f32)>,
    pub outline: Vec<TocEntry>,
}

struct OpenDocument {
    handle: Document,
    _source: Box<Source>,
    page_count: u32,
    /// Each page's displayed size in points, for converting text positions.
    sizes: Vec<(f32, f32)>,
}

pub struct PdfEngine {
    api: Api,
    documents: HashMap<u64, OpenDocument>,
    // Declared last so it is unloaded after every document is closed.
    _library: Library,
}

// SAFETY: PDFium has no thread affinity; every call on the engine and its
// documents goes through `&mut self`, which the owner serializes with a mutex.
unsafe impl Send for PdfEngine {}

impl PdfEngine {
    pub fn load(path: &Path) -> Result<Self> {
        const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
        let engine_error = |message: String| Error::new(ErrorKind::Engine, message);
        // LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR requires an absolute path.
        let path = &std::path::absolute(path)
            .map_err(|e| engine_error(format!("The PDF engine path {} is not usable: {e}", path.display())))?;
        // SAFETY: loading PDFium runs only its own initialisation; the search
        // is limited to its folder and System32.
        let library =
            unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|e| engine_error(format!("The PDF engine ({}) could not be loaded: {e}", path.display())))?;
        // SAFETY: pdfium.dll is the PDFium build shipped with Folio, whose exports match `Api`.
        let api = unsafe { Api::load(&library) }
            .map_err(|e| engine_error(format!("The PDF engine ({}) is not a usable PDFium: {e}", path.display())))?;
        // SAFETY: called once, before any other PDFium call.
        unsafe { (api.FPDF_InitLibrary)() };
        Ok(Self { api, documents: HashMap::new(), _library: library })
    }

    pub fn open(&mut self, id: u64, path: &Path) -> Result<PdfInfo> {
        let file = File::open(path).map_err(|e| Error::io("The book could not be opened", &e))?;
        let length = file.metadata().map_err(|e| Error::io("The book could not be opened", &e))?.len();
        let file_len = c_ulong::try_from(length)
            .map_err(|_| Error::new(ErrorKind::Unsupported, "PDFs larger than 4 GB cannot be opened."))?;
        let mut source = Box::new(Source {
            file,
            access: FileAccess { file_len, get_block: read_block, param: std::ptr::null_mut() },
        });
        source.access.param = &source.file as *const File as *mut c_void;
        // SAFETY: `source` is boxed, so the access record and file keep their
        // addresses until the document is closed and the box dropped.
        let handle = unsafe { (self.api.FPDF_LoadCustomDocument)(&mut source.access, std::ptr::null()) };
        if handle.is_null() {
            // SAFETY: no arguments; reports the failure of the call above.
            return Err(match unsafe { (self.api.FPDF_GetLastError)() } {
                FPDF_ERR_FILE => Error::new(ErrorKind::Io, "The PDF could not be read."),
                FPDF_ERR_FORMAT => Error::new(ErrorKind::Damaged, "The file is not a valid PDF, or it is damaged."),
                FPDF_ERR_PASSWORD => Error::new(
                    ErrorKind::Password,
                    "This PDF is protected by a password. Folio cannot open password-protected PDFs yet.",
                ),
                FPDF_ERR_SECURITY => {
                    Error::new(ErrorKind::Unsupported, "This PDF uses a kind of protection Folio does not support.")
                }
                _ => Error::new(ErrorKind::Damaged, "The PDF could not be opened; it may be damaged."),
            });
        }
        // SAFETY: a live document.
        let count = unsafe { (self.api.FPDF_GetPageCount)(handle) }.max(0);
        let mut pages = Vec::with_capacity(count as usize);
        for index in 0..count {
            let mut size = SizeF { width: 0.0, height: 0.0 };
            // SAFETY: a live document, an index in range and a local output.
            let ok = unsafe { (self.api.FPDF_GetPageSizeByIndexF)(handle, index, &mut size) } != 0;
            let usable =
                ok && size.width.is_finite() && size.height.is_finite() && size.width > 0.0 && size.height > 0.0;
            // A page whose size cannot be read is shown at US Letter size.
            pages.push(if usable { (size.width, size.height) } else { (612.0, 792.0) });
        }
        let info = PdfInfo {
            title: self.meta(handle, "Title"),
            authors: self.meta(handle, "Author"),
            outline: self.outline(handle),
            pages,
        };
        if info.pages.is_empty() {
            // SAFETY: a live document, closed once.
            unsafe { (self.api.FPDF_CloseDocument)(handle) };
            return Err(Error::new(ErrorKind::Damaged, "The PDF has no pages."));
        }
        self.documents
            .insert(id, OpenDocument { handle, _source: source, page_count: count as u32, sizes: info.pages.clone() });
        Ok(info)
    }

    pub fn close(&mut self, id: u64) {
        if let Some(document) = self.documents.remove(&id) {
            // SAFETY: a live document, removed from the map so it is closed once.
            unsafe { (self.api.FPDF_CloseDocument)(document.handle) };
        }
    }

    /// Renders a page to `width` × `height` BGRA pixels (premultiplied, opaque),
    /// rows top to bottom with no padding, on a white page.
    pub fn render(&mut self, id: u64, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        self.draw(id, page, (width, height), [0, 0, width as c_int, height as c_int])
    }

    pub fn render_region(&mut self, id: u64, page: u32, region: Region) -> Result<Vec<u8>> {
        let (w, h) = region.full_size();
        let left = -(f64::from(region.bounds.left) * w).round() as c_int;
        let top = -(f64::from(region.bounds.top) * h).round() as c_int;
        self.draw(id, page, (region.width, region.height), [left, top, w.round() as c_int, h.round() as c_int])
    }

    fn draw(
        &mut self,
        id: u64,
        page: u32,
        (width, height): (u32, u32),
        [left, top, full_w, full_h]: [c_int; 4],
    ) -> Result<Vec<u8>> {
        let document =
            self.documents.get(&id).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "That PDF is not open."))?;
        if page >= document.page_count {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("The PDF has no page {}.", page + 1)));
        }
        if width == 0
            || height == 0
            || width > MAX_SIDE
            || height > MAX_SIDE
            || u64::from(width) * u64::from(height) > MAX_PIXELS
        {
            return Err(Error::new(
                ErrorKind::InvalidArgument,
                format!("A page cannot be drawn at {width} × {height}."),
            ));
        }
        let (w, h) = (width as c_int, height as c_int);
        let stride = width as usize * 4;
        let mut pixels = vec![0u8; stride * height as usize];
        // SAFETY: a live document and a page index in range.
        let handle = unsafe { (self.api.FPDF_LoadPage)(document.handle, page as c_int) };
        if handle.is_null() {
            return Err(Error::new(ErrorKind::Damaged, format!("Page {} could not be read.", page + 1)));
        }
        // SAFETY: `pixels` holds `stride * height` bytes and outlives the bitmap,
        // which is destroyed below before `pixels` is returned.
        unsafe {
            let bitmap =
                (self.api.FPDFBitmap_CreateEx)(w, h, FPDF_BITMAP_BGRA, pixels.as_mut_ptr().cast(), stride as c_int);
            if bitmap.is_null() {
                (self.api.FPDF_ClosePage)(handle);
                return Err(Error::new(ErrorKind::Engine, "The PDF engine could not allocate a page."));
            }
            (self.api.FPDFBitmap_FillRect)(bitmap, 0, 0, w, h, 0xFFFF_FFFF);
            (self.api.FPDF_RenderPageBitmap)(bitmap, handle, left, top, full_w, full_h, 0, FPDF_ANNOT);
            (self.api.FPDFBitmap_Destroy)(bitmap);
            (self.api.FPDF_ClosePage)(handle);
        }
        Ok(pixels)
    }

    fn meta(&self, document: Document, tag: &str) -> String {
        let tag = format!("{tag}\0");
        // SAFETY: a live document; a null buffer asks for the length.
        let needed = unsafe { (self.api.FPDF_GetMetaText)(document, tag.as_ptr(), std::ptr::null_mut(), 0) };
        if needed <= 2 || needed > 64 * 1024 {
            return String::new();
        }
        let mut buffer = vec![0u8; needed as usize];
        // SAFETY: the buffer holds `needed` bytes.
        unsafe { (self.api.FPDF_GetMetaText)(document, tag.as_ptr(), buffer.as_mut_ptr().cast(), needed) };
        collapse_whitespace(&utf16le(&buffer))
    }

    fn outline(&self, document: Document) -> Vec<TocEntry> {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        // SAFETY: a live document; null asks for the top level.
        let first = unsafe { (self.api.FPDFBookmark_GetFirstChild)(document, std::ptr::null_mut()) };
        self.walk_outline(document, first, 0, &mut seen, &mut entries);
        entries
    }

    /// Outlines can loop in damaged files, so each bookmark is visited once.
    fn walk_outline(
        &self,
        document: Document,
        mut bookmark: Bookmark,
        depth: u32,
        seen: &mut HashSet<usize>,
        entries: &mut Vec<TocEntry>,
    ) {
        while !bookmark.is_null() && entries.len() < MAX_OUTLINE && seen.insert(bookmark as usize) {
            let title = self.bookmark_title(bookmark);
            let target = self.bookmark_page(document, bookmark).map(|page| (page, String::new()));
            entries.push(TocEntry { title, depth, target });
            // SAFETY: a live document and bookmark.
            let child = unsafe { (self.api.FPDFBookmark_GetFirstChild)(document, bookmark) };
            self.walk_outline(document, child, (depth + 1).min(MAX_OUTLINE_DEPTH), seen, entries);
            // SAFETY: as above.
            bookmark = unsafe { (self.api.FPDFBookmark_GetNextSibling)(document, bookmark) };
        }
    }

    fn bookmark_title(&self, bookmark: Bookmark) -> String {
        // SAFETY: a live bookmark; a null buffer asks for the length.
        let needed = unsafe { (self.api.FPDFBookmark_GetTitle)(bookmark, std::ptr::null_mut(), 0) };
        if needed <= 2 || needed > 64 * 1024 {
            return String::new();
        }
        let mut buffer = vec![0u8; needed as usize];
        // SAFETY: the buffer holds `needed` bytes.
        unsafe { (self.api.FPDFBookmark_GetTitle)(bookmark, buffer.as_mut_ptr().cast(), needed) };
        collapse_whitespace(&utf16le(&buffer))
    }

    fn bookmark_page(&self, document: Document, bookmark: Bookmark) -> Option<u32> {
        // SAFETY: a live document and bookmark; the action and destination
        // handles belong to the document and are only read here.
        unsafe {
            let mut dest = (self.api.FPDFBookmark_GetDest)(document, bookmark);
            if dest.is_null() {
                let action = (self.api.FPDFBookmark_GetAction)(bookmark);
                if !action.is_null() && (self.api.FPDFAction_GetType)(action) == PDFACTION_GOTO {
                    dest = (self.api.FPDFAction_GetDest)(document, action);
                }
            }
            if dest.is_null() {
                return None;
            }
            u32::try_from((self.api.FPDFDest_GetDestPageIndex)(document, dest)).ok()
        }
    }
}

/// A page loaded with its text layer, closed when dropped. Positions are
/// converted through a virtual device the size of the displayed page at
/// [`UNITS_PER_POINT`], so fractions match what the renderer draws.
struct TextLayer<'a> {
    api: &'a Api,
    page: Page,
    text: TextPage,
    width: c_int,
    height: c_int,
}

impl Drop for TextLayer<'_> {
    fn drop(&mut self) {
        // SAFETY: both were loaded by `PdfEngine::text_layer` and are closed once, text first.
        unsafe {
            (self.api.FPDFText_ClosePage)(self.text);
            (self.api.FPDF_ClosePage)(self.page);
        }
    }
}

impl TextLayer<'_> {
    fn char_count(&self) -> c_int {
        // SAFETY: a live text page.
        unsafe { (self.api.FPDFText_CountChars)(self.text) }.max(0)
    }

    fn text(&self, start: c_int, count: c_int) -> String {
        if count <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; count as usize + 1];
        // SAFETY: the buffer holds count + 1 UTF-16 units, as the API requires.
        let written = unsafe { (self.api.FPDFText_GetText)(self.text, start, count, buffer.as_mut_ptr()) };
        let units = &buffer[..(written.max(1) as usize - 1).min(count as usize)];
        String::from_utf16_lossy(units)
    }

    fn to_fraction(&self, x: f64, y: f64) -> (f32, f32) {
        let (mut dx, mut dy) = (0, 0);
        // SAFETY: a live page and local outputs.
        unsafe { (self.api.FPDF_PageToDevice)(self.page, 0, 0, self.width, self.height, 0, x, y, &mut dx, &mut dy) };
        (dx as f32 / self.width as f32, dy as f32 / self.height as f32)
    }

    fn to_page(&self, point: PagePoint) -> (f64, f64) {
        let dx = (point.x.clamp(0.0, 1.0) * self.width as f32).round() as c_int;
        let dy = (point.y.clamp(0.0, 1.0) * self.height as f32).round() as c_int;
        let (mut x, mut y) = (0.0, 0.0);
        // SAFETY: a live page and local outputs.
        unsafe { (self.api.FPDF_DeviceToPage)(self.page, 0, 0, self.width, self.height, 0, dx, dy, &mut x, &mut y) };
        (x, y)
    }

    /// The rectangles covering `count` characters from `start`, one per line run.
    fn rects(&self, start: c_int, count: c_int) -> Vec<TextRect> {
        // SAFETY: a live text page; out-of-range values return 0.
        let n = unsafe { (self.api.FPDFText_CountRects)(self.text, start, count) };
        (0..n)
            .filter_map(|i| {
                let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, 0.0, 0.0);
                // SAFETY: an index below the count just returned, and local outputs.
                let ok =
                    unsafe { (self.api.FPDFText_GetRect)(self.text, i, &mut left, &mut top, &mut right, &mut bottom) };
                if ok == 0 {
                    return None;
                }
                let (x1, y1) = self.to_fraction(left, top);
                let (x2, y2) = self.to_fraction(right, bottom);
                Some(TextRect { left: x1.min(x2), top: y1.min(y2), right: x1.max(x2), bottom: y1.max(y2) })
            })
            .collect()
    }

    /// The character under a point, or the nearest one on the page.
    fn char_at(&self, point: PagePoint) -> Option<c_int> {
        let (x, y) = self.to_page(point);
        // SAFETY: a live text page.
        let index = unsafe { (self.api.FPDFText_GetCharIndexAtPos)(self.text, x, y, HIT_TOLERANCE, HIT_TOLERANCE) };
        if index >= 0 {
            return Some(index);
        }
        let mut best: Option<(f64, c_int)> = None;
        for i in 0..self.char_count() {
            let (mut left, mut right, mut bottom, mut top) = (0.0, 0.0, 0.0, 0.0);
            // SAFETY: an index in range and local outputs.
            if unsafe { (self.api.FPDFText_GetCharBox)(self.text, i, &mut left, &mut right, &mut bottom, &mut top) }
                == 0
                || right <= left
            {
                continue;
            }
            // Distance from the point to the box; lines weigh more than columns,
            // so a point beside a line picks that line.
            let dx = if x < left {
                left - x
            } else if x > right {
                x - right
            } else {
                0.0
            };
            let dy = if y < bottom {
                bottom - y
            } else if y > top {
                y - top
            } else {
                0.0
            };
            let distance = dx + dy * 4.0;
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, i));
            }
        }
        best.map(|(_, i)| i)
    }

    fn is_word_char(&self, index: c_int) -> bool {
        // SAFETY: callers keep the index in range.
        let code = unsafe { (self.api.FPDFText_GetUnicode)(self.text, index) };
        char::from_u32(code).is_some_and(|c| c.is_alphanumeric() || c == '\'' || c == '\u{2019}' || c == '-')
    }
}

impl PdfEngine {
    fn text_layer(&self, id: u64, page: u32) -> Result<TextLayer<'_>> {
        let document =
            self.documents.get(&id).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "That PDF is not open."))?;
        if page >= document.page_count {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("The PDF has no page {}.", page + 1)));
        }
        let (w, h) = document.sizes[page as usize];
        // SAFETY: a live document and a page index in range.
        let handle = unsafe { (self.api.FPDF_LoadPage)(document.handle, page as c_int) };
        if handle.is_null() {
            return Err(Error::new(ErrorKind::Damaged, format!("Page {} could not be read.", page + 1)));
        }
        // SAFETY: a live page.
        let text = unsafe { (self.api.FPDFText_LoadPage)(handle) };
        if text.is_null() {
            // SAFETY: the page loaded above, closed once.
            unsafe { (self.api.FPDF_ClosePage)(handle) };
            return Err(Error::new(ErrorKind::Damaged, format!("The text of page {} could not be read.", page + 1)));
        }
        Ok(TextLayer {
            api: &self.api,
            page: handle,
            text,
            width: ((w * UNITS_PER_POINT).round() as c_int).max(1),
            height: ((h * UNITS_PER_POINT).round() as c_int).max(1),
        })
    }

    /// The matches for `query` on one page, at most [`MAX_PAGE_HITS`].
    /// A page's text in reading order, as PDFium gives it, with `\n` line ends.
    pub fn page_text(&mut self, id: u64, page: u32) -> Result<String> {
        let layer = self.text_layer(id, page)?;
        let count = layer.char_count();
        if count == 0 {
            return Ok(String::new());
        }
        // PDFium ends lines with \r\n and marks soft hyphens it inserted with \u{2}.
        Ok(layer.text(0, count).replace("\r\n", "\n").replace('\r', "\n").replace('\u{2}', "-"))
    }

    /// Whether a page has any text.
    pub fn page_has_text(&mut self, id: u64, page: u32) -> Result<bool> {
        Ok(self.text_layer(id, page)?.char_count() > 0)
    }

    /// A page's text as lines, each with the size of most of its type.
    pub fn page_lines(&mut self, id: u64, page: u32) -> Result<Vec<TextLine>> {
        let layer = self.text_layer(id, page)?;
        let count = layer.char_count();
        let mut lines = Vec::new();
        let mut text = String::new();
        let mut sizes: Vec<f32> = Vec::new();
        let mut finish = |text: &mut String, sizes: &mut Vec<f32>| {
            sizes.sort_by(f32::total_cmp);
            let size = sizes.get(sizes.len() / 2).copied().unwrap_or(0.0);
            lines.push(TextLine { text: std::mem::take(text), size, estimated: false });
            sizes.clear();
        };
        for i in 0..count {
            // SAFETY: i is within the page's character count.
            let code = unsafe { (self.api.FPDFText_GetUnicode)(layer.text, i) };
            match code {
                0x0D => continue,
                0x0A => {
                    finish(&mut text, &mut sizes);
                    continue;
                }
                // PDFium marks a hyphen it found at a line's end with 2.
                0x02 => text.push('-'),
                _ => {
                    let Some(c) = char::from_u32(code) else { continue };
                    text.push(c);
                    if !c.is_whitespace() {
                        // SAFETY: as above.
                        sizes.push(unsafe { (self.api.FPDFText_GetFontSize)(layer.text, i) } as f32);
                    }
                }
            }
        }
        if !text.is_empty() {
            finish(&mut text, &mut sizes);
        }
        Ok(lines)
    }

    pub fn search(&mut self, id: u64, page: u32, query: &str, options: SearchOptions) -> Result<Vec<PageHit>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let layer = self.text_layer(id, page)?;
        let wide: Vec<u16> = query.encode_utf16().chain(std::iter::once(0)).collect();
        let mut flags = 0;
        if options.match_case {
            flags |= FPDF_MATCHCASE;
        }
        if options.whole_word {
            flags |= FPDF_MATCHWHOLEWORD;
        }
        let total = layer.char_count();
        let mut hits = Vec::new();
        // SAFETY: a live text page and a NUL-terminated UTF-16 query that outlives the search.
        let search = unsafe { (self.api.FPDFText_FindStart)(layer.text, wide.as_ptr(), flags, 0) };
        if search.is_null() {
            return Ok(hits);
        }
        // SAFETY: a live search handle, closed once below.
        while hits.len() < MAX_PAGE_HITS && unsafe { (self.api.FPDFText_FindNext)(search) } != 0 {
            // SAFETY: as above.
            let (start, count) =
                unsafe { ((self.api.FPDFText_GetSchResultIndex)(search), (self.api.FPDFText_GetSchCount)(search)) };
            if start < 0 || count <= 0 {
                break;
            }
            let before = (start - CONTEXT).max(0);
            let after = (start + count + CONTEXT).min(total);
            let mut context = collapse_whitespace(&layer.text(before, after - before));
            if before > 0 {
                context.insert(0, '…');
            }
            if after < total {
                context.push('…');
            }
            hits.push(PageHit { rects: layer.rects(start, count), context });
        }
        // SAFETY: the search started above, closed once.
        unsafe { (self.api.FPDFText_FindClose)(search) };
        Ok(hits)
    }

    /// The text between two points on a page, in reading order.
    pub fn select(&mut self, id: u64, page: u32, from: PagePoint, to: PagePoint, by_word: bool) -> Result<Selection> {
        let layer = self.text_layer(id, page)?;
        let total = layer.char_count();
        let (Some(a), Some(b)) = (layer.char_at(from), layer.char_at(to)) else {
            return Ok(Selection::default());
        };
        let (mut start, mut end) = (a.min(b), a.max(b));
        if by_word {
            while start > 0 && layer.is_word_char(start - 1) && layer.is_word_char(start) {
                start -= 1;
            }
            while end + 1 < total && layer.is_word_char(end + 1) && layer.is_word_char(end) {
                end += 1;
            }
        }
        let count = end - start + 1;
        let text = layer.text(start, count).replace("\r\n", "\n").replace('\r', "\n");
        Ok(Selection { text: text.trim_end_matches('\0').to_owned(), rects: layer.rects(start, count) })
    }
}

impl Drop for PdfEngine {
    fn drop(&mut self) {
        for (_, document) in self.documents.drain() {
            // SAFETY: each live document is closed once, before the library unloads.
            unsafe { (self.api.FPDF_CloseDocument)(document.handle) };
        }
    }
}

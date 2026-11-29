//! PDF through PDFium (`pdfium.dll`, loaded at run time from the program
//! folder): page sizes, the outline, metadata and page rendering.
//!
//! PDFium is not thread-safe but has no thread affinity, so [`PdfEngine`]
//! may move between threads as long as no two calls overlap. [`crate::Core`]
//! keeps it behind one mutex. Documents are read through a callback from an
//! open file, so a large PDF is never loaded into memory whole.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_ulong, c_void};
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::path::Path;

use libloading::os::windows::{Library, Symbol};

use crate::text::{collapse_whitespace, utf16le};
use crate::{Error, ErrorKind, Result, TocEntry};

type Document = *mut c_void;
type Page = *mut c_void;
type BitmapHandle = *mut c_void;
type Bookmark = *mut c_void;
type Dest = *mut c_void;
type Action = *mut c_void;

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
    FPDF_GetPageSizeByIndexF: fn(Document, c_int, *mut SizeF) -> c_int;
    FPDF_GetMetaText: fn(Document, *const u8, *mut c_void, c_ulong) -> c_ulong;
    FPDF_LoadPage: fn(Document, c_int) -> Page;
    FPDF_ClosePage: fn(Page);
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
        self.documents.insert(id, OpenDocument { handle, _source: source, page_count: count as u32 });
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
            (self.api.FPDF_RenderPageBitmap)(bitmap, handle, 0, 0, w, h, 0, FPDF_ANNOT);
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

impl Drop for PdfEngine {
    fn drop(&mut self) {
        for (_, document) in self.documents.drain() {
            // SAFETY: each live document is closed once, before the library unloads.
            unsafe { (self.api.FPDF_CloseDocument)(document.handle) };
        }
    }
}

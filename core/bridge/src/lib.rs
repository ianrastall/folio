//! Folio's internal C interface: the functions declared in
//! `core/include/folio/core.h`, which the C++ view models call in process.
//!
//! - Not exported from a DLL and not versioned: it changes with the code
//!   (stack standard §1.1). `core_c` is the versioned ABI for other programs.
//! - Strings cross as `fc_str` (UTF-8 pointer and length, not NUL-terminated).
//!   Input strings must be valid UTF-8.
//! - Results with variable-sized parts are returned as one allocation that
//!   owns every string and array it points to, freed by its own `_free`
//!   function. Pixels are written into memory the caller owns.
//! - Every function catches panics. A panic while working on one book is
//!   contained by the core to that book; any other becomes `FC_INTERNAL`.
//! - The core may be used from any thread, concurrently. Work happens on the
//!   calling thread, so the view models call off the GUI thread.

#![allow(clippy::missing_safety_doc)]

use std::any::Any;
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr;

use folio_core::book::{PagePoint, SearchOptions, TextRect};
use folio_core::browse::Region;
use folio_core::export::ExportFormat;
use folio_core::{BookInfo, Core, Drm, Error, ErrorKind, Layout, OcrOutcome, Position, RecentBook};

pub type FcStatus = i32;

pub const FC_OK: FcStatus = 0;
pub const FC_INVALID_ARGUMENT: FcStatus = 1;
pub const FC_NOT_FOUND: FcStatus = 2;
pub const FC_IO: FcStatus = 3;
pub const FC_UNSUPPORTED: FcStatus = 4;
pub const FC_DAMAGED: FcStatus = 5;
pub const FC_PASSWORD: FcStatus = 6;
pub const FC_ENGINE: FcStatus = 7;
pub const FC_INTERNAL: FcStatus = 8;
pub const FC_DRM: FcStatus = 9;

pub const FC_DRM_NONE: i32 = 0;
pub const FC_DRM_ADOBE: i32 = 1;
pub const FC_DRM_READIUM_LCP: i32 = 2;
pub const FC_DRM_APPLE: i32 = 3;
pub const FC_DRM_KINDLE: i32 = 4;
pub const FC_DRM_OTHER: i32 = 5;

pub const FC_LAYOUT_REFLOWABLE: i32 = 0;
pub const FC_LAYOUT_PAGED: i32 = 1;

/// A UTF-8 string: pointer and byte length, not NUL-terminated.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FcStr {
    pub data: *const u8,
    pub size: usize,
}

impl FcStr {
    const EMPTY: FcStr = FcStr { data: ptr::null(), size: 0 };

    fn of(text: &str) -> Self {
        FcStr { data: text.as_ptr(), size: text.len() }
    }

    /// The string the caller passed in.
    unsafe fn read<'a>(self) -> Result<&'a str, Error> {
        if self.size == 0 {
            return Ok("");
        }
        if self.data.is_null() {
            return Err(Error::new(ErrorKind::InvalidArgument, "A string pointer is null."));
        }
        let bytes = unsafe { std::slice::from_raw_parts(self.data, self.size) };
        std::str::from_utf8(bytes).map_err(|_| Error::new(ErrorKind::InvalidArgument, "A string is not UTF-8."))
    }
}

// ---- Errors -------------------------------------------------------------------------------

struct LastError {
    message: String,
    drm: i32,
}

thread_local! {
    static LAST: RefCell<LastError> = const { RefCell::new(LastError { message: String::new(), drm: FC_DRM_NONE }) };
}

fn status_of(kind: ErrorKind) -> FcStatus {
    match kind {
        ErrorKind::InvalidArgument => FC_INVALID_ARGUMENT,
        ErrorKind::NotFound => FC_NOT_FOUND,
        ErrorKind::Io => FC_IO,
        ErrorKind::Unsupported => FC_UNSUPPORTED,
        ErrorKind::Damaged => FC_DAMAGED,
        ErrorKind::Password => FC_PASSWORD,
        ErrorKind::Engine => FC_ENGINE,
        ErrorKind::Internal => FC_INTERNAL,
        ErrorKind::Drm => FC_DRM,
    }
}

fn drm_code(drm: Option<Drm>) -> i32 {
    match drm {
        None => FC_DRM_NONE,
        Some(Drm::Adobe) => FC_DRM_ADOBE,
        Some(Drm::ReadiumLcp) => FC_DRM_READIUM_LCP,
        Some(Drm::Apple) => FC_DRM_APPLE,
        Some(Drm::Kindle) => FC_DRM_KINDLE,
        Some(Drm::Other) => FC_DRM_OTHER,
    }
}

fn set_last(message: String, drm: i32) {
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        last.message = message;
        last.drm = drm;
    });
}

/// Runs one call: clears the thread's error, catches panics and records failures.
fn call(work: impl FnOnce() -> Result<(), Error>) -> FcStatus {
    set_last(String::new(), FC_DRM_NONE);
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(())) => FC_OK,
        Ok(Err(error)) => {
            let status = status_of(error.kind);
            set_last(error.message, drm_code(error.drm));
            status
        }
        Err(payload) => {
            set_last(format!("Internal error: {}", folio_core::panics::describe(payload.as_ref())), FC_DRM_NONE);
            FC_INTERNAL
        }
    }
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidArgument, message)
}

/// The message of the most recent failed call on this thread, or an empty
/// string. Valid until the next call on this thread.
#[unsafe(no_mangle)]
pub extern "C" fn fc_last_error() -> FcStr {
    // The thread-local outlives the returned view until the next call replaces it.
    LAST.with(|last| FcStr::of(&last.borrow().message))
}

/// The DRM scheme of the most recent `FC_DRM` failure on this thread.
#[unsafe(no_mangle)]
pub extern "C" fn fc_last_error_drm() -> i32 {
    LAST.with(|last| last.borrow().drm)
}

/// The workspace version, which equals the CMake project version.
#[unsafe(no_mangle)]
pub extern "C" fn fc_version() -> FcStr {
    FcStr::of(env!("CARGO_PKG_VERSION"))
}

// ---- Owned results ------------------------------------------------------------------------

/// Storage for the strings and arrays a result's view points into. Moving a
/// `String` or `Vec` into it does not move its heap buffer, so views stay valid.
#[derive(Default)]
struct Arena {
    strings: Vec<String>,
    arrays: Vec<Box<dyn Any>>,
}

impl Arena {
    fn str(&mut self, text: impl Into<String>) -> FcStr {
        let text = text.into();
        let view = FcStr { data: text.as_ptr(), size: text.len() };
        self.strings.push(text);
        view
    }

    fn array<T: 'static>(&mut self, items: Vec<T>) -> (*const T, usize) {
        let view = (if items.is_empty() { ptr::null() } else { items.as_ptr() }, items.len());
        self.arrays.push(Box::new(items));
        view
    }
}

/// A result: the C view first, so a pointer to this is a pointer to the view.
#[repr(C)]
struct Owned<T> {
    view: T,
    arena: Arena,
}

fn publish<T>(view: T, arena: Arena, out: *mut *mut T) {
    let owned = Box::new(Owned { view, arena });
    // SAFETY: `out` was checked non-null by the caller of `publish`.
    unsafe { *out = Box::into_raw(owned).cast::<T>() };
}

unsafe fn release<T>(view: *mut T) {
    if !view.is_null() {
        drop(unsafe { Box::from_raw(view.cast::<Owned<T>>()) });
    }
}

fn require_out<T>(out: *mut *mut T) -> Result<(), Error> {
    if out.is_null() {
        return Err(invalid("An output pointer is required."));
    }
    unsafe { *out = ptr::null_mut() };
    Ok(())
}

// ---- The core -----------------------------------------------------------------------------

pub struct FcCore {
    core: Core,
}

unsafe fn core_ref<'a>(core: *const FcCore) -> Result<&'a Core, Error> {
    unsafe { core.as_ref() }.map(|c| &c.core).ok_or_else(|| invalid("The core is null."))
}

/// Creates a core keeping its library in `data_dir`. `tesseract_dir` may be
/// empty, in which case OCR reports that Tesseract is missing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_core_create(
    data_dir: FcStr,
    pdfium_path: FcStr,
    tesseract_dir: FcStr,
    out: *mut *mut FcCore,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        folio_core::panics::install_hook();
        let data_dir = unsafe { data_dir.read()? };
        let pdfium = unsafe { pdfium_path.read()? };
        let tesseract = unsafe { tesseract_dir.read()? };
        if data_dir.is_empty() {
            return Err(invalid("A data folder is required."));
        }
        let tesseract = (!tesseract.is_empty()).then(|| Path::new(tesseract));
        let core = Core::with_ocr(Path::new(data_dir), Path::new(pdfium), tesseract);
        unsafe { *out = Box::into_raw(Box::new(FcCore { core })) };
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_core_destroy(core: *mut FcCore) {
    if !core.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(core) })));
    }
}

// ---- Formats ------------------------------------------------------------------------------

#[repr(C)]
pub struct FcFormat {
    pub key: FcStr,
    pub name: FcStr,
    pub extensions: *const FcStr,
    pub extension_count: usize,
    pub layout: i32,
}

#[repr(C)]
pub struct FcFormatList {
    pub formats: *const FcFormat,
    pub count: usize,
}

fn layout_code(layout: Layout) -> i32 {
    match layout {
        Layout::Reflowable => FC_LAYOUT_REFLOWABLE,
        Layout::Paged => FC_LAYOUT_PAGED,
    }
}

/// The formats Folio opens, with their extensions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_formats(out: *mut *mut FcFormatList) -> FcStatus {
    call(|| {
        require_out(out)?;
        let mut arena = Arena::default();
        let formats: Vec<FcFormat> = folio_core::formats::FORMATS
            .iter()
            .map(|info| {
                let extensions: Vec<FcStr> = info.extensions.iter().map(|e| FcStr::of(e)).collect();
                let (extensions, extension_count) = arena.array(extensions);
                FcFormat {
                    key: FcStr::of(info.key),
                    name: FcStr::of(info.name),
                    extensions,
                    extension_count,
                    layout: layout_code(info.layout),
                }
            })
            .collect();
        let (formats, count) = arena.array(formats);
        publish(FcFormatList { formats, count }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_format_list_free(list: *mut FcFormatList) {
    unsafe { release(list) }
}

// ---- Books --------------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FcPosition {
    pub index: u32,
    pub fraction: f64,
    pub progress: f64,
    pub zoom: f64,
}

#[repr(C)]
pub struct FcPageSize {
    pub width: f32,
    pub height: f32,
}

#[repr(C)]
pub struct FcSpineItem {
    pub path: FcStr,
    pub size: u64,
}

#[repr(C)]
pub struct FcTocEntry {
    pub title: FcStr,
    pub depth: u32,
    pub has_target: u8,
    pub target_index: u32,
    pub target_anchor: FcStr,
}

#[repr(C)]
pub struct FcBookInfo {
    pub id: u64,
    pub format_key: FcStr,
    pub format_name: FcStr,
    pub layout: i32,
    pub path: FcStr,
    pub title: FcStr,
    pub authors: FcStr,
    pub language: FcStr,
    pub pages: *const FcPageSize,
    pub page_count: usize,
    pub spine: *const FcSpineItem,
    pub spine_count: usize,
    pub toc: *const FcTocEntry,
    pub toc_count: usize,
    pub has_position: u8,
    pub position: FcPosition,
    pub searchable: u8,
    pub right_to_left: u8,
    pub two_pages: u8,
    pub ocr_available: u8,
}

fn book_view(info: BookInfo, arena: &mut Arena) -> FcBookInfo {
    let pages: Vec<FcPageSize> = info.pages.iter().map(|&(width, height)| FcPageSize { width, height }).collect();
    let spine: Vec<FcSpineItem> =
        info.spine.into_iter().map(|item| FcSpineItem { path: arena.str(item.path), size: item.size }).collect();
    let toc: Vec<FcTocEntry> = info
        .toc
        .into_iter()
        .map(|entry| {
            let (has_target, target_index, anchor) = match entry.target {
                Some((index, anchor)) => (1, index, anchor),
                None => (0, 0, String::new()),
            };
            FcTocEntry {
                title: arena.str(entry.title),
                depth: entry.depth,
                has_target,
                target_index,
                target_anchor: arena.str(anchor),
            }
        })
        .collect();
    let (pages, page_count) = arena.array(pages);
    let (spine, spine_count) = arena.array(spine);
    let (toc, toc_count) = arena.array(toc);
    let position =
        info.position.map(|p| FcPosition { index: p.index, fraction: p.fraction, progress: p.progress, zoom: p.zoom });
    FcBookInfo {
        id: info.id,
        format_key: FcStr::of(info.format.key()),
        format_name: FcStr::of(info.format.name()),
        layout: layout_code(info.layout),
        path: arena.str(info.path.to_string_lossy().into_owned()),
        title: arena.str(info.title),
        authors: arena.str(info.authors),
        language: arena.str(info.language),
        pages,
        page_count,
        spine,
        spine_count,
        toc,
        toc_count,
        has_position: position.is_some() as u8,
        position: position.unwrap_or_default(),
        searchable: info.searchable as u8,
        right_to_left: info.right_to_left as u8,
        two_pages: info.two_pages as u8,
        ocr_available: info.ocr_available as u8,
    }
}

/// Opens a book and records it in the library (`preview` 0), or opens it for
/// a look without touching the library (`preview` non-zero).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_open_book(
    core: *const FcCore,
    path: FcStr,
    preview: i32,
    out: *mut *mut FcBookInfo,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        let core = unsafe { core_ref(core)? };
        let path = Path::new(unsafe { path.read()? });
        let info = if preview != 0 { core.preview_book(path)? } else { core.open_book(path)? };
        let mut arena = Arena::default();
        let view = book_view(info, &mut arena);
        publish(view, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_book_info_free(info: *mut FcBookInfo) {
    unsafe { release(info) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_close_book(core: *const FcCore, id: u64) -> FcStatus {
    call(|| unsafe { core_ref(core)? }.close_book(id))
}

/// Draws a page of a paged book into `pixels`: `height` rows of `stride`
/// bytes, each starting with `width` BGRA pixels (premultiplied, opaque).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_render_page(
    core: *const FcCore,
    id: u64,
    page: u32,
    width: u32,
    height: u32,
    pixels: *mut u8,
    stride: usize,
) -> FcStatus {
    call(|| {
        let core = unsafe { core_ref(core)? };
        let row = width as usize * 4;
        if width == 0 || height == 0 || pixels.is_null() || stride < row {
            return Err(invalid("Give a size, a pixel buffer and a stride of at least four bytes a pixel."));
        }
        let bitmap = core.render_page(id, page, width, height)?;
        let target = unsafe { std::slice::from_raw_parts_mut(pixels, stride * height as usize) };
        let source_stride = bitmap.stride as usize;
        for y in 0..height as usize {
            target[y * stride..y * stride + row].copy_from_slice(&bitmap.pixels[y * source_stride..][..row]);
        }
        Ok(())
    })
}

#[repr(C)]
pub struct FcResource {
    pub media_type: FcStr,
    pub data: *const u8,
    pub size: usize,
}

/// Reflowable books: a file of the book by its path, with its media type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_read_resource(
    core: *const FcCore,
    id: u64,
    path: FcStr,
    out: *mut *mut FcResource,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        let core = unsafe { core_ref(core)? };
        let (media_type, bytes) = core.read_resource(id, unsafe { path.read()? })?;
        let mut arena = Arena::default();
        let media_type = arena.str(media_type);
        let (data, size) = arena.array(bytes);
        publish(FcResource { media_type, data, size }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_resource_free(resource: *mut FcResource) {
    unsafe { release(resource) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_save_position(core: *const FcCore, id: u64, position: *const FcPosition) -> FcStatus {
    call(|| {
        let core = unsafe { core_ref(core)? };
        let p = unsafe { position.as_ref() }.ok_or_else(|| invalid("A position is required."))?;
        let position = Position { index: p.index, fraction: p.fraction, progress: p.progress, zoom: p.zoom };
        core.save_position(id, position.sanitized())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_save_page_layout(
    core: *const FcCore,
    id: u64,
    two_pages: i32,
    right_to_left: i32,
) -> FcStatus {
    call(|| unsafe { core_ref(core)? }.save_page_layout(id, two_pages != 0, right_to_left != 0))
}

// ---- OCR and export ----------------------------------------------------------------------

/// What reading a page by OCR found.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct FcOcrOutcome {
    /// Non-zero when the page has text of its own and was not read.
    pub own_text: u8,
    pub words: u32,
    pub agreed: u32,
    pub reread: u32,
}

/// Paged books: reads a page's text by OCR when it has none of its own and
/// keeps it for search, selection and export. A page read before is not read
/// again. Takes seconds; call it off the GUI thread. `FC_ENGINE` means no OCR
/// engine can run, so no other page can be read either.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_ocr_page(core: *const FcCore, id: u64, page: u32, out: *mut FcOcrOutcome) -> FcStatus {
    call(|| {
        let out = unsafe { out.as_mut() }.ok_or_else(|| invalid("An output is required."))?;
        *out = match unsafe { core_ref(core)? }.ocr_page(id, page)? {
            OcrOutcome::OwnText => FcOcrOutcome { own_text: 1, ..FcOcrOutcome::default() },
            OcrOutcome::Read { words, agreed, reread } => FcOcrOutcome { own_text: 0, words, agreed, reread },
        };
        Ok(())
    })
}

pub const FC_EXPORT_MARKDOWN: u32 = 0;
pub const FC_EXPORT_TEXT: u32 = 1;
pub const FC_EXPORT_WORD: u32 = 2;

/// Writes the book's text to `path` as Markdown, plain text or Word
/// (`FC_EXPORT_*`). Scanned pages export the text read from them by OCR.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_export_book(core: *const FcCore, id: u64, format: u32, path: FcStr) -> FcStatus {
    call(|| {
        let format = match format {
            FC_EXPORT_MARKDOWN => ExportFormat::Markdown,
            FC_EXPORT_TEXT => ExportFormat::Text,
            FC_EXPORT_WORD => ExportFormat::Word,
            _ => return Err(invalid("Unknown export format.")),
        };
        let path = unsafe { path.read()? };
        unsafe { core_ref(core)? }.export_book(id, format, Path::new(path))
    })
}

// ---- Browse -------------------------------------------------------------------------------

#[repr(C)]
pub struct FcFact {
    pub label: FcStr,
    pub value: FcStr,
}

#[repr(C)]
pub struct FcInspection {
    pub facts: *const FcFact,
    pub fact_count: usize,
    /// Source pixels of the whole page for a scan, or 0 when unknown.
    pub native_width: f32,
    pub native_height: f32,
    /// Non-zero when the page has a text area: its centre as a fraction of the page.
    pub has_center: u8,
    pub center_x: f32,
    pub center_y: f32,
}

/// Facts about a book and one of its pages, for Browse. With `sample_only`
/// non-zero, only what a preview needs, without work over the whole book.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_inspect_book(
    core: *const FcCore,
    id: u64,
    page: u32,
    sample_only: i32,
    out: *mut *mut FcInspection,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        let core = unsafe { core_ref(core)? };
        let inspection =
            if sample_only != 0 { core.inspect_book_sample(id, page)? } else { core.inspect_book(id, page)? };
        let mut arena = Arena::default();
        let facts: Vec<FcFact> = inspection
            .facts
            .into_iter()
            .map(|fact| FcFact { label: arena.str(fact.label), value: arena.str(fact.value) })
            .collect();
        let (facts, fact_count) = arena.array(facts);
        let (native_width, native_height) = inspection.native_size.unwrap_or_default();
        let (center_x, center_y) = inspection.center.unwrap_or((0.5, 0.5));
        let view = FcInspection {
            facts,
            fact_count,
            native_width,
            native_height,
            has_center: inspection.center.is_some() as u8,
            center_x,
            center_y,
        };
        publish(view, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_inspection_free(inspection: *mut FcInspection) {
    unsafe { release(inspection) }
}

/// Paged books: draws the part of a page between `left`, `top`, `right` and
/// `bottom` (fractions of the page) at `width` by `height` pixels into
/// `pixels`, as `fc_render_page` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_render_region(
    core: *const FcCore,
    id: u64,
    page: u32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    width: u32,
    height: u32,
    pixels: *mut u8,
    stride: usize,
) -> FcStatus {
    call(|| {
        let core = unsafe { core_ref(core)? };
        let row = width as usize * 4;
        if width == 0 || height == 0 || pixels.is_null() || stride < row {
            return Err(invalid("Give a size, a pixel buffer and a stride of at least four bytes a pixel."));
        }
        let region = Region { bounds: TextRect { left, top, right, bottom }, width, height };
        let bitmap = core.render_region(id, page, region)?;
        let target = unsafe { std::slice::from_raw_parts_mut(pixels, stride * height as usize) };
        let source_stride = bitmap.stride as usize;
        for y in 0..height as usize {
            target[y * stride..y * stride + row].copy_from_slice(&bitmap.pixels[y * source_stride..][..row]);
        }
        Ok(())
    })
}

#[repr(C)]
pub struct FcSample {
    /// The reading-order document the text comes from.
    pub index: u32,
    pub text: FcStr,
}

/// Reflowable books: a sample of the text from document `from` on, for Browse.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_sample_text(core: *const FcCore, id: u64, from: u32, out: *mut *mut FcSample) -> FcStatus {
    call(|| {
        require_out(out)?;
        let (index, text) = unsafe { core_ref(core)? }.sample_text(id, from)?;
        let mut arena = Arena::default();
        let text = arena.str(text);
        publish(FcSample { index, text }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_sample_free(sample: *mut FcSample) {
    unsafe { release(sample) }
}

#[repr(C)]
pub struct FcCatalogMatch {
    /// Non-zero when the file name names a book of the D&D catalog.
    pub found: u8,
    /// Static strings, valid for the life of the program.
    pub title: FcStr,
    pub edition: FcStr,
    pub book_type: FcStr,
}

/// The book of the bundled D&D catalog a file's name and folders identify,
/// if any. Needs no core; the catalog is loaded on first use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_match_catalog(path: FcStr, out: *mut FcCatalogMatch) -> FcStatus {
    call(|| {
        let out = unsafe { out.as_mut() }.ok_or_else(|| invalid("An output is required."))?;
        let path = unsafe { path.read()? };
        *out = match folio_core::dnd::match_path(path) {
            Some(book) => FcCatalogMatch {
                found: 1,
                title: FcStr::of(&book.title),
                edition: FcStr::of(&book.edition),
                book_type: FcStr::of(&book.book_type),
            },
            None => FcCatalogMatch { found: 0, title: FcStr::EMPTY, edition: FcStr::EMPTY, book_type: FcStr::EMPTY },
        };
        Ok(())
    })
}

// ---- Library ------------------------------------------------------------------------------

#[repr(C)]
pub struct FcRecentBook {
    pub path: FcStr,
    pub title: FcStr,
    pub authors: FcStr,
    /// Empty for a format this version does not know.
    pub format_key: FcStr,
    pub format_name: FcStr,
    pub progress: f64,
    pub last_opened: i64,
    pub exists: u8,
}

#[repr(C)]
pub struct FcRecentList {
    pub books: *const FcRecentBook,
    pub count: usize,
    /// A problem with the library file, or empty.
    pub problem: FcStr,
}

fn recent_view(book: RecentBook, arena: &mut Arena) -> FcRecentBook {
    FcRecentBook {
        path: arena.str(book.path),
        title: arena.str(book.title),
        authors: arena.str(book.authors),
        format_key: book.format.map_or(FcStr::EMPTY, |f| FcStr::of(f.key())),
        format_name: arena.str(book.format_name),
        progress: book.progress,
        last_opened: book.last_opened,
        exists: book.exists as u8,
    }
}

/// The recent books, newest first, at most `limit`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_recent(core: *const FcCore, limit: u32, out: *mut *mut FcRecentList) -> FcStatus {
    call(|| {
        require_out(out)?;
        let (books, problem) = unsafe { core_ref(core)? }.recent(limit as usize);
        let mut arena = Arena::default();
        let books: Vec<FcRecentBook> = books.into_iter().map(|b| recent_view(b, &mut arena)).collect();
        let (books, count) = arena.array(books);
        let problem = arena.str(problem.unwrap_or_default());
        publish(FcRecentList { books, count, problem }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_recent_list_free(list: *mut FcRecentList) {
    unsafe { release(list) }
}

/// Empties the recent list. Saved positions are kept.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_clear_recent(core: *const FcCore) -> FcStatus {
    call(|| unsafe { core_ref(core)? }.clear_recent())
}

// ---- Text on pages ------------------------------------------------------------------------

/// A rectangle on a page as fractions of its displayed width and height.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FcRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[repr(C)]
pub struct FcPageHit {
    pub rects: *const FcRect,
    pub rect_count: usize,
    pub context: FcStr,
}

#[repr(C)]
pub struct FcPageHits {
    pub hits: *const FcPageHit,
    pub count: usize,
}

#[repr(C)]
pub struct FcSelection {
    pub text: FcStr,
    pub rects: *const FcRect,
    pub rect_count: usize,
}

fn rects(rects: &[folio_core::book::TextRect], arena: &mut Arena) -> (*const FcRect, usize) {
    let rects: Vec<FcRect> =
        rects.iter().map(|r| FcRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }).collect();
    arena.array(rects)
}

/// Paged books: the matches for `query` on one page (its own text or text read by OCR).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_search_page(
    core: *const FcCore,
    id: u64,
    page: u32,
    query: FcStr,
    match_case: i32,
    whole_word: i32,
    out: *mut *mut FcPageHits,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        let core = unsafe { core_ref(core)? };
        let options = SearchOptions { match_case: match_case != 0, whole_word: whole_word != 0 };
        let found = core.search_page(id, page, unsafe { query.read()? }, options)?;
        let mut arena = Arena::default();
        let hits: Vec<FcPageHit> = found
            .into_iter()
            .map(|hit| {
                let (rects, rect_count) = rects(&hit.rects, &mut arena);
                FcPageHit { rects, rect_count, context: arena.str(hit.context) }
            })
            .collect();
        let (hits, count) = arena.array(hits);
        publish(FcPageHits { hits, count }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_page_hits_free(hits: *mut FcPageHits) {
    unsafe { release(hits) }
}

#[repr(C)]
pub struct FcTextHit {
    pub ordinal: u32,
    pub context: FcStr,
}

#[repr(C)]
pub struct FcTextHits {
    pub hits: *const FcTextHit,
    pub count: usize,
}

/// Reflowable books: the matches for `query` in one document of the reading
/// order, numbered from 0 in the order the reader finds them again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_search_text(
    core: *const FcCore,
    id: u64,
    index: u32,
    query: FcStr,
    match_case: i32,
    whole_word: i32,
    out: *mut *mut FcTextHits,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        let core = unsafe { core_ref(core)? };
        let options = SearchOptions { match_case: match_case != 0, whole_word: whole_word != 0 };
        let found = core.search_text(id, index, unsafe { query.read()? }, options)?;
        let mut arena = Arena::default();
        let hits: Vec<FcTextHit> =
            found.into_iter().map(|hit| FcTextHit { ordinal: hit.ordinal, context: arena.str(hit.context) }).collect();
        let (hits, count) = arena.array(hits);
        publish(FcTextHits { hits, count }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_text_hits_free(hits: *mut FcTextHits) {
    unsafe { release(hits) }
}

/// Paged books: the text between two points on a page (fractions of its
/// displayed size), widened to whole words when `by_word` is non-zero.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn fc_select_text(
    core: *const FcCore,
    id: u64,
    page: u32,
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    by_word: i32,
    out: *mut *mut FcSelection,
) -> FcStatus {
    call(|| {
        require_out(out)?;
        let core = unsafe { core_ref(core)? };
        let from = PagePoint { x: from_x, y: from_y };
        let to = PagePoint { x: to_x, y: to_y };
        let selection = core.select_text(id, page, from, to, by_word != 0)?;
        let mut arena = Arena::default();
        let (rects, rect_count) = rects(&selection.rects, &mut arena);
        let text = arena.str(selection.text);
        publish(FcSelection { text, rects, rect_count }, arena, out);
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fc_selection_free(selection: *mut FcSelection) {
    unsafe { release(selection) }
}

#[cfg(test)]
mod tests;

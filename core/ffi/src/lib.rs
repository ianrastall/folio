//! C ABI facade over [`folio_core`] for the WinUI shell.
//!
//! Contract (ABI version 1):
//!
//! - Commands and queries are protobuf `Request` messages passed to
//!   `folio_call`; the reply is a `Response` held in a Rust-owned result
//!   handle. Bytes from `folio_result_bytes` stay valid until
//!   `folio_result_free`.
//! - Page bitmaps do not pass through protobuf: `folio_render_page` returns a
//!   bitmap handle, read with `folio_bitmap_data` and released with
//!   `folio_bitmap_free`. Pixels are BGRA, premultiplied and opaque, rows top
//!   to bottom, `stride` bytes apart; they stay valid until the handle is freed.
//! - Status codes report transport outcomes only. Domain failures are
//!   `Response.error`; for `folio_render_page`, status `FOLIO_OK` with a null
//!   bitmap and an error result.
//! - `folio_create` sets `*out_core` to null on failure. Every other output is
//!   null on failure.
//! - A core handle may be used from any thread, including concurrently. Calls
//!   do their work on the calling thread (opening a book, reading a resource,
//!   rendering a page), so the shell makes them off its UI thread.
//! - `folio_destroy` must not overlap any other call on the handle.
//! - A panic while opening or reading one book is contained by the core to
//!   that book: the call returns `FOLIO_OK` with an `Internal` error, the book
//!   is closed, and the handle stays usable. Any other panic that reaches this
//!   layer makes the handle unusable: `folio_call` and `folio_render_page`
//!   return `FOLIO_UNUSABLE`; `folio_destroy` remains valid.
//! - Memory is freed only by the side that allocated it.

pub mod convert;

#[allow(clippy::all)]
pub mod messages {
    include!(concat!(env!("OUT_DIR"), "/jupiter.folio.v1.rs"));
}

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use folio_core::book::{PagePoint, SearchOptions};
use folio_core::{Bitmap, Core};
use prost::Message;

use messages::{request, response};

pub const ABI_VERSION: u32 = 1;

pub const FOLIO_OK: i32 = 0;
pub const FOLIO_INVALID_ARGUMENT: i32 = 1;
pub const FOLIO_MALFORMED_REQUEST: i32 = 2;
pub const FOLIO_PANIC: i32 = 3;
pub const FOLIO_UNUSABLE: i32 = 4;
pub const FOLIO_CREATE_FAILED: i32 = 5;

const DEFAULT_RECENT: usize = 20;

pub struct CoreHandle {
    core: Core,
    poisoned: AtomicBool,
}

pub struct ResultHandle {
    bytes: Vec<u8>,
}

pub struct BitmapHandle {
    bitmap: Bitmap,
}

fn result(message: &impl Message) -> *mut ResultHandle {
    Box::into_raw(Box::new(ResultHandle { bytes: message.encode_to_vec() }))
}

fn error_response(request_id: u64, kind: messages::ErrorKind, message: impl Into<String>) -> messages::Response {
    messages::Response {
        request_id,
        result: Some(response::Result::Error(messages::Error {
            kind: kind as i32,
            message: message.into(),
            drm: messages::DrmScheme::Unspecified as i32,
        })),
    }
}

fn domain_error(request_id: u64, error: &folio_core::Error) -> messages::Response {
    messages::Response {
        request_id,
        result: Some(response::Result::Error(messages::Error {
            kind: convert::error_kind(error.kind) as i32,
            message: error.message.clone(),
            drm: convert::drm(error.drm) as i32,
        })),
    }
}

/// Reads `len` bytes at `ptr`; a null pointer is valid only with length zero.
///
/// # Safety
/// `ptr` must be valid for reads of `len` bytes for the duration of the call.
unsafe fn input<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees `ptr` is readable for `len` bytes during this call.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Dispatches one decoded request.
pub fn dispatch(core: &Core, req: messages::Request) -> messages::Response {
    let id = req.request_id;
    let ok = |r: response::Result| messages::Response { request_id: id, result: Some(r) };
    let done = |r: folio_core::Result<()>| match r {
        Ok(()) => ok(response::Result::Done(messages::Empty {})),
        Err(e) => domain_error(id, &e),
    };
    use request::Command as C;
    match req.command {
        Some(C::OpenBook(o)) => {
            if o.path.is_empty() {
                return error_response(id, messages::ErrorKind::InvalidArgument, "No file was given.");
            }
            let opened =
                if o.preview { core.preview_book(Path::new(&o.path)) } else { core.open_book(Path::new(&o.path)) };
            match opened {
                Ok(info) => ok(response::Result::Book(convert::book_to_message(&info))),
                Err(e) => domain_error(id, &e),
            }
        }
        Some(C::CloseBook(c)) => done(core.close_book(c.book_id)),
        Some(C::ReadResource(r)) => match core.read_resource(r.book_id, &r.path) {
            Ok((media_type, data)) => ok(response::Result::Resource(messages::Resource { media_type, data })),
            Err(e) => domain_error(id, &e),
        },
        Some(C::SavePosition(s)) => {
            let Some(position) = s.position else {
                return error_response(id, messages::ErrorKind::InvalidArgument, "No position was given.");
            };
            done(core.save_position(s.book_id, convert::position_from_message(&position)))
        }
        Some(C::RecentBooks(r)) => {
            let limit = if r.limit == 0 { DEFAULT_RECENT } else { r.limit as usize };
            let (books, problem) = core.recent(limit);
            ok(response::Result::Recent(messages::RecentList {
                books: books.iter().map(convert::recent_to_message).collect(),
                problem: problem.unwrap_or_default(),
            }))
        }
        Some(C::ClearRecent(_)) => done(core.clear_recent()),
        Some(C::SearchPage(q)) => {
            let options = SearchOptions { match_case: q.match_case, whole_word: q.whole_word };
            match core.search_page(q.book_id, q.page, &q.query, options) {
                Ok(hits) => ok(response::Result::PageHits(convert::page_hits(&hits))),
                Err(e) => domain_error(id, &e),
            }
        }
        Some(C::SavePageLayout(l)) => done(core.save_page_layout(l.book_id, l.two_pages, l.right_to_left)),
        Some(C::ExportBook(e)) => {
            use folio_core::export::ExportFormat as F;
            let format = match messages::ExportFormat::try_from(e.format) {
                Ok(messages::ExportFormat::Markdown) => F::Markdown,
                Ok(messages::ExportFormat::Text) => F::Text,
                Ok(messages::ExportFormat::Word) => F::Word,
                _ => return error_response(id, messages::ErrorKind::InvalidArgument, "No export format was given."),
            };
            if e.path.is_empty() {
                return error_response(id, messages::ErrorKind::InvalidArgument, "No file was given.");
            }
            done(core.export_book(e.book_id, format, Path::new(&e.path)))
        }
        Some(C::SampleText(s)) => match core.sample_text(s.book_id, s.from) {
            Ok((index, text)) => ok(response::Result::Sample(messages::Sample { index, text })),
            Err(e) => domain_error(id, &e),
        },
        Some(C::InspectBook(i)) => match if i.sample_only {
            core.inspect_book_sample(i.book_id, i.page)
        } else {
            core.inspect_book(i.book_id, i.page)
        } {
            Ok(inspection) => {
                let (native_width, native_height) = inspection.native_size.unwrap_or_default();
                ok(response::Result::Inspection(messages::BookFacts {
                    facts: inspection
                        .facts
                        .into_iter()
                        .map(|f| messages::BookFact { label: f.label, value: f.value })
                        .collect(),
                    native_width,
                    native_height,
                    center: inspection.center.map(|(x, y)| messages::BookPagePoint { x, y }),
                }))
            }
            Err(e) => domain_error(id, &e),
        },
        Some(C::MatchCatalog(request)) => {
            let books = request
                .paths
                .into_iter()
                .filter_map(|path| {
                    let book = folio_core::dnd::match_path(&path)?;
                    Some(messages::CatalogMatch {
                        path,
                        title: book.title.clone(),
                        edition: book.edition.clone(),
                        book_type: book.book_type.clone(),
                    })
                })
                .collect();
            ok(response::Result::CatalogMatches(messages::CatalogMatches { books }))
        }
        Some(C::OcrPage(o)) => match core.ocr_page(o.book_id, o.page) {
            Ok(folio_core::OcrOutcome::OwnText) => {
                ok(response::Result::Ocr(messages::OcrResult { own_text: true, ..Default::default() }))
            }
            Ok(folio_core::OcrOutcome::Read { words, agreed, reread }) => {
                ok(response::Result::Ocr(messages::OcrResult { own_text: false, words, agreed, reread }))
            }
            Err(e) => domain_error(id, &e),
        },
        Some(C::SearchText(q)) => {
            let options = SearchOptions { match_case: q.match_case, whole_word: q.whole_word };
            match core.search_text(q.book_id, q.index, &q.query, options) {
                Ok(hits) => ok(response::Result::TextHits(messages::TextHits {
                    hits: hits
                        .into_iter()
                        .map(|h| messages::TextHit { ordinal: h.ordinal, context: h.context })
                        .collect(),
                })),
                Err(e) => domain_error(id, &e),
            }
        }
        Some(C::SelectText(t)) => {
            let from = PagePoint { x: t.from_x, y: t.from_y };
            let to = PagePoint { x: t.to_x, y: t.to_y };
            match core.select_text(t.book_id, t.page, from, to, t.by_word) {
                Ok(selection) => ok(response::Result::Selection(convert::selection(&selection))),
                Err(e) => domain_error(id, &e),
            }
        }
        Some(C::ListFormats(_)) => ok(response::Result::Formats(messages::FormatList {
            formats: core.formats().iter().map(convert::format_info).collect(),
        })),
        None => error_response(id, messages::ErrorKind::UnknownCommand, "Unknown or missing command."),
    }
}

/// Creates a core from a `CoreConfig` with no FFI involved; used by `folio_create` and tests.
pub fn create(config: &messages::CoreConfig) -> Result<Core, Box<messages::Response>> {
    let fail = |message: &str| Box::new(error_response(0, messages::ErrorKind::InvalidArgument, message));
    let data_dir = if config.data_dir.is_empty() {
        folio_core::default_data_dir().ok_or_else(|| fail("LOCALAPPDATA is not set."))?
    } else {
        PathBuf::from(&config.data_dir)
    };
    let pdfium = if config.pdfium_path.is_empty() {
        folio_core::default_pdfium_path().ok_or_else(|| fail("The program folder is unknown."))?
    } else {
        PathBuf::from(&config.pdfium_path)
    };
    let tesseract = if config.tesseract_dir.is_empty() {
        folio_core::default_tesseract_path()
    } else {
        Some(PathBuf::from(&config.tesseract_dir))
    };
    Ok(Core::with_ocr(&data_dir, &pdfium, tesseract.as_deref()))
}

#[unsafe(no_mangle)]
pub extern "C" fn folio_abi_version() -> u32 {
    ABI_VERSION
}

/// # Safety
/// `config_ptr` must be readable for `config_len` bytes; `out_core` and
/// `out_error` must be writable pointers or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_create(
    config_ptr: *const u8,
    config_len: usize,
    out_core: *mut *mut CoreHandle,
    out_error: *mut *mut ResultHandle,
) -> i32 {
    if out_core.is_null() {
        return FOLIO_INVALID_ARGUMENT;
    }
    // SAFETY: checked non-null; the caller guarantees it is writable.
    unsafe { *out_core = std::ptr::null_mut() };
    if !out_error.is_null() {
        // SAFETY: the caller guarantees it is writable when non-null.
        unsafe { *out_error = std::ptr::null_mut() };
    }
    // SAFETY: forwarded caller guarantee.
    let Some(bytes) = (unsafe { input(config_ptr, config_len) }) else { return FOLIO_INVALID_ARGUMENT };
    folio_core::panics::install_hook();
    let outcome = catch_unwind(|| {
        let config = messages::CoreConfig::decode(bytes).map_err(|_| None)?;
        create(&config).map_err(Some)
    });
    match outcome {
        Ok(Ok(core)) => {
            let handle = CoreHandle { core, poisoned: AtomicBool::new(false) };
            // SAFETY: checked non-null above.
            unsafe { *out_core = Box::into_raw(Box::new(handle)) };
            FOLIO_OK
        }
        Ok(Err(None)) => FOLIO_MALFORMED_REQUEST,
        Ok(Err(Some(error))) => {
            if !out_error.is_null() {
                // SAFETY: checked non-null.
                unsafe { *out_error = result(error.as_ref()) };
            }
            FOLIO_CREATE_FAILED
        }
        Err(_) => FOLIO_PANIC,
    }
}

/// # Safety
/// `core` must be a live handle from `folio_create`; `request_ptr` readable
/// for `request_len` bytes; `out_result` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_call(
    core: *const CoreHandle,
    request_ptr: *const u8,
    request_len: usize,
    out_result: *mut *mut ResultHandle,
) -> i32 {
    if core.is_null() || out_result.is_null() {
        return FOLIO_INVALID_ARGUMENT;
    }
    // SAFETY: checked non-null; the caller guarantees it is writable.
    unsafe { *out_result = std::ptr::null_mut() };
    // SAFETY: the caller guarantees a live handle.
    let core = unsafe { &*core };
    if core.poisoned.load(Ordering::Acquire) {
        return FOLIO_UNUSABLE;
    }
    // SAFETY: forwarded caller guarantee.
    let Some(bytes) = (unsafe { input(request_ptr, request_len) }) else { return FOLIO_INVALID_ARGUMENT };
    let Ok(request) = messages::Request::decode(bytes) else { return FOLIO_MALFORMED_REQUEST };
    match catch_unwind(AssertUnwindSafe(|| dispatch(&core.core, request))) {
        Ok(response) => {
            // SAFETY: checked non-null above.
            unsafe { *out_result = result(&response) };
            FOLIO_OK
        }
        Err(_) => {
            core.poisoned.store(true, Ordering::Release);
            FOLIO_PANIC
        }
    }
}

/// Renders a fixed page at `width` × `height` pixels. On a domain failure the
/// status is `FOLIO_OK`, `*out_bitmap` is null and `*out_error` holds a
/// `Response` with an `Error`.
///
/// # Safety
/// `core` must be a live handle; `out_bitmap` and `out_error` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_render_page(
    core: *const CoreHandle,
    book_id: u64,
    page: u32,
    width: u32,
    height: u32,
    out_bitmap: *mut *mut BitmapHandle,
    out_error: *mut *mut ResultHandle,
) -> i32 {
    // SAFETY: forwarded with the same handle and output contract.
    unsafe { render_bitmap(core, out_bitmap, out_error, |core| core.render_page(book_id, page, width, height)) }
}

/// Renders a normalized page region, with bounds measured from the top left.
/// The status, outputs and ownership are the same as for `folio_render_page`.
///
/// # Safety
/// `core` must be a live handle; `out_bitmap` and `out_error` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_render_region(
    core: *const CoreHandle,
    book_id: u64,
    page: u32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    width: u32,
    height: u32,
    out_bitmap: *mut *mut BitmapHandle,
    out_error: *mut *mut ResultHandle,
) -> i32 {
    use folio_core::{book::TextRect, browse::Region};
    let region = Region { bounds: TextRect { left, top, right, bottom }, width, height };
    // SAFETY: forwarded with the same handle and output contract.
    unsafe { render_bitmap(core, out_bitmap, out_error, |core| core.render_region(book_id, page, region)) }
}

unsafe fn render_bitmap(
    core: *const CoreHandle,
    out_bitmap: *mut *mut BitmapHandle,
    out_error: *mut *mut ResultHandle,
    render: impl FnOnce(&Core) -> folio_core::Result<folio_core::Bitmap>,
) -> i32 {
    if core.is_null() || out_bitmap.is_null() || out_error.is_null() {
        return FOLIO_INVALID_ARGUMENT;
    }
    // SAFETY: checked non-null; the caller guarantees they are writable.
    unsafe {
        *out_bitmap = std::ptr::null_mut();
        *out_error = std::ptr::null_mut();
    }
    // SAFETY: the caller guarantees a live handle.
    let core = unsafe { &*core };
    if core.poisoned.load(Ordering::Acquire) {
        return FOLIO_UNUSABLE;
    }
    match catch_unwind(AssertUnwindSafe(|| render(&core.core))) {
        Ok(Ok(bitmap)) => {
            // SAFETY: checked non-null above.
            unsafe { *out_bitmap = Box::into_raw(Box::new(BitmapHandle { bitmap })) };
            FOLIO_OK
        }
        Ok(Err(error)) => {
            // SAFETY: checked non-null above.
            unsafe { *out_error = result(&domain_error(0, &error)) };
            FOLIO_OK
        }
        Err(_) => {
            core.poisoned.store(true, Ordering::Release);
            FOLIO_PANIC
        }
    }
}

/// # Safety
/// `bitmap` must be a live bitmap handle; every output writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_bitmap_data(
    bitmap: *const BitmapHandle,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
    out_width: *mut u32,
    out_height: *mut u32,
    out_stride: *mut u32,
) -> i32 {
    if bitmap.is_null()
        || out_ptr.is_null()
        || out_len.is_null()
        || out_width.is_null()
        || out_height.is_null()
        || out_stride.is_null()
    {
        return FOLIO_INVALID_ARGUMENT;
    }
    // SAFETY: the caller guarantees a live bitmap and writable outputs.
    unsafe {
        let bitmap = &(*bitmap).bitmap;
        *out_ptr = bitmap.pixels.as_ptr();
        *out_len = bitmap.pixels.len();
        *out_width = bitmap.width;
        *out_height = bitmap.height;
        *out_stride = bitmap.stride;
    }
    FOLIO_OK
}

/// # Safety
/// `bitmap` must be null or a bitmap handle not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_bitmap_free(bitmap: *mut BitmapHandle) {
    if !bitmap.is_null() {
        // SAFETY: created by Box::into_raw in `folio_render_page` and freed once.
        drop(unsafe { Box::from_raw(bitmap) });
    }
}

/// # Safety
/// `result` must be a live result handle; `out_ptr` and `out_len` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_result_bytes(
    result: *const ResultHandle,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> i32 {
    if result.is_null() || out_ptr.is_null() || out_len.is_null() {
        return FOLIO_INVALID_ARGUMENT;
    }
    // SAFETY: the caller guarantees a live result and writable outputs.
    unsafe {
        let bytes = &(*result).bytes;
        *out_ptr = bytes.as_ptr();
        *out_len = bytes.len();
    }
    FOLIO_OK
}

/// # Safety
/// `result` must be null or a result handle not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_result_free(result: *mut ResultHandle) {
    if !result.is_null() {
        // SAFETY: created by Box::into_raw in `result` and freed once.
        drop(unsafe { Box::from_raw(result) });
    }
}

/// # Safety
/// `core` must be null or a handle not yet destroyed, with no other call on it in progress.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn folio_destroy(core: *mut CoreHandle) {
    if core.is_null() {
        return;
    }
    // SAFETY: created by Box::into_raw in `folio_create` and destroyed once.
    let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(core) })));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_result(out: *mut ResultHandle) -> messages::Response {
        let (mut ptr, mut len) = (std::ptr::null(), 0usize);
        // SAFETY: a live result.
        assert_eq!(unsafe { folio_result_bytes(out, &mut ptr, &mut len) }, FOLIO_OK);
        // SAFETY: valid until freed below.
        let response = messages::Response::decode(unsafe { std::slice::from_raw_parts(ptr, len) }).unwrap();
        // SAFETY: freed once.
        unsafe { folio_result_free(out) };
        response
    }

    fn call(core: *const CoreHandle, request: messages::Request) -> messages::Response {
        let bytes = request.encode_to_vec();
        let mut out = std::ptr::null_mut();
        // SAFETY: a live handle and a local buffer.
        assert_eq!(unsafe { folio_call(core, bytes.as_ptr(), bytes.len(), &mut out) }, FOLIO_OK);
        decode_result(out)
    }

    fn create_core(dir: &Path, pdfium: &Path) -> *mut CoreHandle {
        let config = messages::CoreConfig {
            data_dir: dir.to_str().unwrap().into(),
            pdfium_path: pdfium.to_str().unwrap().into(),
            ..Default::default()
        }
        .encode_to_vec();
        let mut core = std::ptr::null_mut();
        // SAFETY: local buffers and outputs.
        let status = unsafe { folio_create(config.as_ptr(), config.len(), &mut core, std::ptr::null_mut()) };
        assert_eq!(status, FOLIO_OK);
        core
    }

    #[test]
    fn malformed_input_is_a_status() {
        let garbage = [0xFFu8, 0xFF, 0xFF];
        let mut core = std::ptr::null_mut();
        // SAFETY: local buffers.
        unsafe {
            assert_eq!(folio_create(garbage.as_ptr(), 3, &mut core, std::ptr::null_mut()), FOLIO_MALFORMED_REQUEST);
            assert_eq!(folio_create(std::ptr::null(), 3, &mut core, std::ptr::null_mut()), FOLIO_INVALID_ARGUMENT);
            assert!(core.is_null());
            assert_eq!(
                folio_call(std::ptr::null(), garbage.as_ptr(), 3, &mut std::ptr::null_mut()),
                FOLIO_INVALID_ARGUMENT
            );
        }
        assert_eq!(folio_abi_version(), ABI_VERSION);

        let dir = tempfile::tempdir().unwrap();
        let core = create_core(dir.path(), &dir.path().join("pdfium.dll"));
        let mut out = std::ptr::null_mut();
        // SAFETY: a live handle and a local buffer.
        assert_eq!(unsafe { folio_call(core, garbage.as_ptr(), 3, &mut out) }, FOLIO_MALFORMED_REQUEST);
        assert!(out.is_null());
        // SAFETY: destroyed once.
        unsafe { folio_destroy(core) };
    }

    #[test]
    fn round_trip_through_the_abi() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("book.epub");
        folio_core::fixtures::write_epub(&book, folio_core::fixtures::EpubStyle::Epub3).unwrap();
        let core = create_core(dir.path(), &dir.path().join("pdfium.dll"));

        let opened = call(
            core,
            messages::Request {
                request_id: 7,
                command: Some(request::Command::OpenBook(messages::OpenBook {
                    path: book.to_str().unwrap().into(),
                    preview: false,
                })),
            },
        );
        assert_eq!(opened.request_id, 7);
        let Some(response::Result::Book(info)) = opened.result else { panic!("unexpected {opened:?}") };
        assert_eq!(info.format, messages::BookFormat::Epub as i32);
        assert_eq!((info.layout, info.format_name.as_str()), (messages::BookLayout::Reflowable as i32, "EPUB"));
        assert_eq!(info.title, "A Sample Book");
        assert_eq!(info.spine.len(), 3);
        assert_eq!(info.toc[1].fragment, "section");
        assert!(!info.has_position);

        let resource = call(
            core,
            messages::Request {
                request_id: 8,
                command: Some(request::Command::ReadResource(messages::ReadResource {
                    book_id: info.book_id,
                    path: "OEBPS/images/figure.svg".into(),
                })),
            },
        );
        let Some(response::Result::Resource(r)) = resource.result else { panic!("unexpected {resource:?}") };
        assert_eq!(r.media_type, "image/svg+xml");

        let saved = call(
            core,
            messages::Request {
                request_id: 9,
                command: Some(request::Command::SavePosition(messages::SavePosition {
                    book_id: info.book_id,
                    position: Some(messages::Position { index: 1, fraction: 0.5, progress: 0.4, zoom: 0.0 }),
                })),
            },
        );
        assert!(matches!(saved.result, Some(response::Result::Done(_))));

        let recent = call(
            core,
            messages::Request {
                request_id: 10,
                command: Some(request::Command::RecentBooks(messages::RecentBooks { limit: 0 })),
            },
        );
        let Some(response::Result::Recent(list)) = recent.result else { panic!("unexpected {recent:?}") };
        assert_eq!(list.books.len(), 1);
        assert!((list.books[0].progress - 0.4).abs() < 1e-9);

        // Rendering an EPUB is a typed error, not a status.
        let (mut bitmap, mut error) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: a live handle and local outputs.
        assert_eq!(unsafe { folio_render_page(core, info.book_id, 0, 10, 10, &mut bitmap, &mut error) }, FOLIO_OK);
        assert!(bitmap.is_null());
        assert!(matches!(decode_result(error).result, Some(response::Result::Error(_))));

        let formats = call(
            core,
            messages::Request {
                request_id: 12,
                command: Some(request::Command::ListFormats(messages::ListFormats {})),
            },
        );
        let Some(response::Result::Formats(list)) = formats.result else { panic!("unexpected {formats:?}") };
        assert!(list.formats.iter().any(|f| f.name == "EPUB" && f.extensions == ["epub"]));

        let protected = book.with_file_name("drm.epub");
        folio_core::fixtures::write_epub(&protected, folio_core::fixtures::EpubStyle::Drm).unwrap();
        let refused = call(
            core,
            messages::Request {
                request_id: 13,
                command: Some(request::Command::OpenBook(messages::OpenBook {
                    path: protected.to_str().unwrap().into(),
                    preview: false,
                })),
            },
        );
        let Some(response::Result::Error(e)) = refused.result else { panic!("unexpected {refused:?}") };
        assert_eq!((e.kind, e.drm), (messages::ErrorKind::Drm as i32, messages::DrmScheme::Adobe as i32));

        let unknown = call(core, messages::Request { request_id: 11, command: None });
        let Some(response::Result::Error(e)) = unknown.result else { panic!("unexpected {unknown:?}") };
        assert_eq!(e.kind, messages::ErrorKind::UnknownCommand as i32);
        // SAFETY: destroyed once, with no call in progress.
        unsafe { folio_destroy(core) };
    }

    /// Runs where PDFium is available: FOLIO_TEST_PDFIUM names pdfium.dll.
    #[test]
    fn renders_through_the_abi() {
        let Some(pdfium) = std::env::var_os("FOLIO_TEST_PDFIUM") else { return };
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("book.pdf");
        folio_core::fixtures::write_pdf(&book).unwrap();
        let core = create_core(dir.path(), Path::new(&pdfium));
        let opened = call(
            core,
            messages::Request {
                request_id: 1,
                command: Some(request::Command::OpenBook(messages::OpenBook {
                    path: book.to_str().unwrap().into(),
                    preview: false,
                })),
            },
        );
        let Some(response::Result::Book(info)) = opened.result else { panic!("unexpected {opened:?}") };
        assert_eq!(info.pages.len(), 3);
        let (mut bitmap, mut error) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: a live handle and local outputs.
        assert_eq!(unsafe { folio_render_page(core, info.book_id, 2, 200, 150, &mut bitmap, &mut error) }, FOLIO_OK);
        assert!(error.is_null() && !bitmap.is_null());
        let (mut ptr, mut len, mut w, mut h, mut stride) = (std::ptr::null(), 0usize, 0u32, 0u32, 0u32);
        // SAFETY: a live bitmap and local outputs.
        assert_eq!(unsafe { folio_bitmap_data(bitmap, &mut ptr, &mut len, &mut w, &mut h, &mut stride) }, FOLIO_OK);
        assert_eq!((w, h, stride, len), (200, 150, 800, 120_000));
        let found = call(
            core,
            messages::Request {
                request_id: 2,
                command: Some(request::Command::SearchPage(messages::SearchPage {
                    book_id: info.book_id,
                    page: 0,
                    query: "lamp".into(),
                    match_case: false,
                    whole_word: true,
                })),
            },
        );
        let Some(response::Result::PageHits(hits)) = found.result else { panic!("unexpected {found:?}") };
        assert_eq!(hits.hits.len(), 3);
        let r = &hits.hits[0].rects[0];
        let y = (r.top + r.bottom) / 2.0;
        let selected = call(
            core,
            messages::Request {
                request_id: 3,
                command: Some(request::Command::SelectText(messages::SelectText {
                    book_id: info.book_id,
                    page: 0,
                    from_x: r.left + 0.01,
                    from_y: y,
                    to_x: r.left + 0.01,
                    to_y: y,
                    by_word: true,
                })),
            },
        );
        let Some(response::Result::Selection(s)) = selected.result else { panic!("unexpected {selected:?}") };
        assert_eq!(s.text, "lamp");
        // SAFETY: freed once each.
        unsafe {
            folio_bitmap_free(bitmap);
            folio_destroy(core);
        }
    }
}

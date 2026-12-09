//! The C interface from Rust, as the C++ wrapper uses it. The C++ side is
//! tested separately (tests/core) against the same functions.

use super::*;
use folio_core::fixtures::{self, EpubStyle};

fn text(s: FcStr) -> String {
    if s.size == 0 {
        return String::new();
    }
    String::from_utf8(unsafe { std::slice::from_raw_parts(s.data, s.size) }.to_vec()).unwrap()
}

fn new_core(dir: &Path) -> *mut FcCore {
    let data = dir.join("data").to_string_lossy().into_owned();
    let mut core = ptr::null_mut();
    let status = unsafe { fc_core_create(FcStr::of(&data), FcStr::of("missing-pdfium.dll"), FcStr::EMPTY, &mut core) };
    assert_eq!(status, FC_OK, "{}", text(fc_last_error()));
    core
}

#[test]
fn version_is_the_workspace_version() {
    assert_eq!(text(fc_version()), env!("CARGO_PKG_VERSION"));
}

#[test]
fn formats_list_every_format_with_extensions() {
    let mut list = ptr::null_mut();
    assert_eq!(unsafe { fc_formats(&mut list) }, FC_OK);
    let list_ref = unsafe { &*list };
    assert_eq!(list_ref.count, folio_core::formats::FORMATS.len());
    let formats = unsafe { std::slice::from_raw_parts(list_ref.formats, list_ref.count) };
    let pdf = formats.iter().find(|f| text(f.key) == "pdf").unwrap();
    assert_eq!(text(pdf.name), "PDF");
    assert_eq!(pdf.layout, FC_LAYOUT_PAGED);
    let extensions = unsafe { std::slice::from_raw_parts(pdf.extensions, pdf.extension_count) };
    assert_eq!(text(extensions[0]), "pdf");
    unsafe { fc_format_list_free(list) };
}

#[test]
fn an_epub_opens_reads_and_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("Sample.epub");
    fixtures::write_epub(&book, EpubStyle::Epub3).unwrap();
    let core = new_core(dir.path());
    let book_path = book.to_string_lossy().into_owned();

    let mut info = ptr::null_mut();
    let status = unsafe { fc_open_book(core, FcStr::of(&book_path), 0, &mut info) };
    assert_eq!(status, FC_OK, "{}", text(fc_last_error()));
    let view = unsafe { &*info };
    assert_eq!(text(view.format_key), "epub");
    assert_eq!(view.layout, FC_LAYOUT_REFLOWABLE);
    assert!(view.spine_count > 0 && view.toc_count > 0);
    assert!(!text(view.title).is_empty());
    let spine = unsafe { std::slice::from_raw_parts(view.spine, view.spine_count) };
    let first = text(spine[0].path);
    let id = view.id;

    let mut resource = ptr::null_mut();
    assert_eq!(unsafe { fc_read_resource(core, id, FcStr::of(&first), &mut resource) }, FC_OK);
    let resource_ref = unsafe { &*resource };
    assert!(text(resource_ref.media_type).contains("html"));
    assert!(resource_ref.size > 0);
    unsafe { fc_resource_free(resource) };

    let position = FcPosition { index: 1, fraction: 0.5, progress: 0.4, zoom: 0.0 };
    assert_eq!(unsafe { fc_save_position(core, id, &position) }, FC_OK);
    assert_eq!(unsafe { fc_close_book(core, id) }, FC_OK);
    unsafe { fc_book_info_free(info) };

    let mut recent = ptr::null_mut();
    assert_eq!(unsafe { fc_recent(core, 10, &mut recent) }, FC_OK);
    let recent_ref = unsafe { &*recent };
    assert_eq!(recent_ref.count, 1);
    let books = unsafe { std::slice::from_raw_parts(recent_ref.books, recent_ref.count) };
    assert_eq!(text(books[0].path), book_path);
    assert_eq!(text(books[0].format_key), "epub");
    assert!((books[0].progress - 0.4).abs() < 1e-9);
    unsafe { fc_recent_list_free(recent) };

    // Reopening restores the saved place.
    let mut again = ptr::null_mut();
    assert_eq!(unsafe { fc_open_book(core, FcStr::of(&book_path), 0, &mut again) }, FC_OK);
    let again_ref = unsafe { &*again };
    assert_eq!(again_ref.has_position, 1);
    assert_eq!(again_ref.position.index, 1);
    unsafe { fc_book_info_free(again) };
    unsafe { fc_core_destroy(core) };
}

#[test]
fn failures_report_their_kind_message_and_drm() {
    let dir = tempfile::tempdir().unwrap();
    let core = new_core(dir.path());
    let mut info = ptr::null_mut();

    let missing = dir.path().join("missing.epub").to_string_lossy().into_owned();
    assert_eq!(unsafe { fc_open_book(core, FcStr::of(&missing), 0, &mut info) }, FC_NOT_FOUND);
    assert!(info.is_null());
    assert!(!text(fc_last_error()).is_empty());

    let locked = dir.path().join("Locked.epub");
    fixtures::write_epub(&locked, EpubStyle::Drm).unwrap();
    let locked = locked.to_string_lossy().into_owned();
    assert_eq!(unsafe { fc_open_book(core, FcStr::of(&locked), 0, &mut info) }, FC_DRM);
    assert_eq!(fc_last_error_drm(), FC_DRM_ADOBE);

    // A successful call clears the thread's error.
    let mut recent = ptr::null_mut();
    assert_eq!(unsafe { fc_recent(core, 1, &mut recent) }, FC_OK);
    unsafe { fc_recent_list_free(recent) };
    assert!(text(fc_last_error()).is_empty());
    assert_eq!(fc_last_error_drm(), FC_DRM_NONE);

    let bad = [0xffu8, 0xfe];
    let not_utf8 = FcStr { data: bad.as_ptr(), size: bad.len() };
    assert_eq!(unsafe { fc_open_book(core, not_utf8, 0, &mut info) }, FC_INVALID_ARGUMENT);
    assert_eq!(unsafe { fc_open_book(ptr::null(), FcStr::of(&missing), 0, &mut info) }, FC_INVALID_ARGUMENT);
    unsafe { fc_core_destroy(core) };
}

#[test]
fn a_pdf_page_renders_into_the_callers_buffer() {
    // Runs where PDFium is available: FOLIO_TEST_PDFIUM names pdfium.dll.
    let Some(pdfium) = std::env::var_os("FOLIO_TEST_PDFIUM") else { return };
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("Sample.pdf");
    fixtures::write_pdf(&book).unwrap();
    let data = dir.path().join("data").to_string_lossy().into_owned();
    let pdfium = pdfium.to_string_lossy().into_owned();
    let mut core = ptr::null_mut();
    assert_eq!(unsafe { fc_core_create(FcStr::of(&data), FcStr::of(&pdfium), FcStr::EMPTY, &mut core) }, FC_OK);

    let book_path = book.to_string_lossy().into_owned();
    let mut info = ptr::null_mut();
    assert_eq!(unsafe { fc_open_book(core, FcStr::of(&book_path), 1, &mut info) }, FC_OK, "{}", text(fc_last_error()));
    let view = unsafe { &*info };
    assert_eq!(view.layout, FC_LAYOUT_PAGED);
    assert!(view.page_count >= 1);

    // A padded stride: the padding is left alone.
    let (width, height, stride) = (120u32, 160u32, 512usize);
    let mut pixels = vec![0x5au8; stride * height as usize];
    let status = unsafe { fc_render_page(core, view.id, 0, width, height, pixels.as_mut_ptr(), stride) };
    assert_eq!(status, FC_OK, "{}", text(fc_last_error()));
    assert!(pixels.chunks(stride).all(|row| row[width as usize * 4..].iter().all(|&b| b == 0x5a)));
    assert!(pixels.chunks(stride).all(|row| row[..width as usize * 4].chunks(4).all(|p| p[3] == 0xff)));

    let short = unsafe { fc_render_page(core, view.id, 0, width, height, pixels.as_mut_ptr(), 4) };
    assert_eq!(short, FC_INVALID_ARGUMENT);
    unsafe { fc_book_info_free(info) };
    unsafe { fc_core_destroy(core) };
}

#[test]
fn struct_layouts_match_core_h() {
    // tests/core/core_test.cpp static_asserts the same numbers for the C structs.
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<FcStr>(), 16);
    assert_eq!((offset_of!(FcTocEntry, target_index), size_of::<FcTocEntry>()), (24, 48));
    assert_eq!((offset_of!(FcBookInfo, pages), offset_of!(FcBookInfo, position)), (112, 168));
    assert_eq!((offset_of!(FcBookInfo, ocr_available), size_of::<FcBookInfo>()), (203, 208));
    assert_eq!((offset_of!(FcRecentBook, progress), size_of::<FcRecentBook>()), (80, 104));
    assert_eq!((size_of::<FcPageHit>(), size_of::<FcSelection>()), (32, 32));
    assert_eq!((size_of::<FcTextHit>(), size_of::<FcTextHits>()), (24, 16));
    assert_eq!((offset_of!(FcOcrOutcome, words), size_of::<FcOcrOutcome>()), (4, 16));
    assert_eq!((offset_of!(FcInspection, native_width), offset_of!(FcInspection, center_y)), (16, 32));
    assert_eq!((size_of::<FcInspection>(), size_of::<FcSample>()), (40, 24));
    assert_eq!((offset_of!(FcCatalogMatch, title), size_of::<FcCatalogMatch>()), (8, 56));
}

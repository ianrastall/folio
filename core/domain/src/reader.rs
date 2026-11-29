//! [`Core`]: the open books, the library and the PDF engine behind one
//! command layer. Every method may be called from any thread. The library,
//! the PDF engine and each EPUB archive have their own locks, so reading an
//! EPUB resource never waits for a PDF page to render.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::epub::Epub;
use crate::library::{self, Library, Opened};
use crate::pdf::PdfEngine;
use crate::{BookInfo, Error, ErrorKind, Format, Position, RecentBook, Result};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A rendered page: BGRA, premultiplied and opaque, rows top to bottom.
#[derive(Debug)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Vec<u8>,
}

struct OpenBook {
    path: PathBuf,
    format: Format,
    epub: Option<Arc<Epub>>,
}

pub struct Core {
    pdfium_path: PathBuf,
    library: Mutex<Library>,
    /// Loaded when the first PDF is opened, so EPUB reading never needs it.
    pdf: Mutex<Option<PdfEngine>>,
    books: Mutex<HashMap<u64, OpenBook>>,
    next_id: AtomicU64,
}

impl Core {
    pub fn new(data_dir: &Path, pdfium_path: &Path) -> Self {
        Self {
            pdfium_path: pdfium_path.to_owned(),
            library: Mutex::new(Library::open(data_dir)),
            pdf: Mutex::new(None),
            books: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Opens a PDF or EPUB, records it in the library and returns its
    /// structure with the saved position.
    pub fn open_book(&self, path: &Path) -> Result<BookInfo> {
        if !path.is_file() {
            return Err(Error::new(ErrorKind::NotFound, format!("{} was not found.", path.display())));
        }
        let format = detect_format(path)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut info = BookInfo {
            id,
            format,
            path: path.to_owned(),
            title: String::new(),
            authors: String::new(),
            pages: Vec::new(),
            spine: Vec::new(),
            toc: Vec::new(),
            position: None,
            language: String::new(),
            right_to_left: false,
        };
        let mut epub = None;
        match format {
            Format::Pdf => {
                let mut engine = lock(&self.pdf);
                if engine.is_none() {
                    *engine = Some(PdfEngine::load(&self.pdfium_path)?);
                }
                let pdf = engine.as_mut().expect("loaded above").open(id, path)?;
                info.title = pdf.title;
                info.authors = pdf.authors;
                info.pages = pdf.pages;
                info.toc = pdf.outline;
            }
            Format::Epub => {
                let book = Epub::open(path)?;
                info.title = book.title.clone();
                info.authors = book.authors.clone();
                info.spine = book.spine.clone();
                info.toc = book.toc.clone();
                info.language = book.language.clone();
                info.right_to_left = book.right_to_left;
                epub = Some(Arc::new(book));
            }
        }
        if info.title.is_empty() {
            info.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let (size, fingerprint) = library::fingerprint(path).unwrap_or_default();
        let opened = Opened { title: info.title.clone(), authors: info.authors.clone(), format, size, fingerprint };
        info.position = lock(&self.library).record_open(path, opened).map(|p| clamp_position(&info, p));
        lock(&self.books).insert(id, OpenBook { path: path.to_owned(), format, epub });
        Ok(info)
    }

    pub fn close_book(&self, id: u64) -> Result<()> {
        let book = lock(&self.books).remove(&id).ok_or_else(not_open)?;
        if book.format == Format::Pdf
            && let Some(engine) = lock(&self.pdf).as_mut()
        {
            engine.close(id);
        }
        Ok(())
    }

    /// EPUB only: a file from the book's archive, with its media type.
    pub fn read_resource(&self, id: u64, path: &str) -> Result<(String, Vec<u8>)> {
        let epub = lock(&self.books)
            .get(&id)
            .ok_or_else(not_open)?
            .epub
            .clone()
            .ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "Only EPUB books have resources."))?;
        epub.read(path)
    }

    pub fn render_page(&self, id: u64, page: u32, width: u32, height: u32) -> Result<Bitmap> {
        if lock(&self.books).get(&id).map(|b| b.format) != Some(Format::Pdf) {
            return Err(not_open());
        }
        let mut engine = lock(&self.pdf);
        let engine = engine.as_mut().ok_or_else(not_open)?;
        let pixels = engine.render(id, page, width, height)?;
        Ok(Bitmap { width, height, stride: width * 4, pixels })
    }

    pub fn save_position(&self, id: u64, position: Position) -> Result<()> {
        let path = lock(&self.books).get(&id).ok_or_else(not_open)?.path.clone();
        lock(&self.library).save_position(&path, position)
    }

    /// The recent list, newest first, and any problem with the library file.
    pub fn recent(&self, limit: usize) -> (Vec<RecentBook>, Option<String>) {
        let library = lock(&self.library);
        (library.recent(limit), library.problem().map(str::to_owned))
    }

    pub fn clear_recent(&self) -> Result<()> {
        lock(&self.library).clear_recent()
    }
}

fn not_open() -> Error {
    Error::new(ErrorKind::InvalidArgument, "That book is not open.")
}

/// A saved position that no longer fits the book (it was replaced by a
/// different edition) is moved to the nearest valid place.
fn clamp_position(info: &BookInfo, position: Position) -> Position {
    let count = match info.format {
        Format::Pdf => info.pages.len(),
        Format::Epub => info.spine.len(),
    };
    let last = u32::try_from(count.saturating_sub(1)).unwrap_or(u32::MAX);
    let mut position = position.sanitized();
    if position.index > last {
        position.index = last;
        position.fraction = 0.0;
    }
    position
}

/// PDF or EPUB by content, falling back to the extension.
fn detect_format(path: &Path) -> Result<Format> {
    let mut head = [0u8; 1024];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| Error::io("The book could not be opened", &e))?;
    let head = &head[..read];
    if head.windows(5).any(|w| w == b"%PDF-") {
        return Ok(Format::Pdf);
    }
    if head.starts_with(b"PK\x03\x04") {
        return Ok(Format::Epub);
    }
    let extension = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "pdf" => Ok(Format::Pdf),
        "epub" => Ok(Format::Epub),
        _ => Err(Error::new(ErrorKind::Unsupported, "Folio opens PDF and EPUB files only.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn opens_reads_and_remembers_an_epub() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Epub3).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let info = core.open_book(&path).unwrap();
        assert_eq!(info.format, Format::Epub);
        assert!(info.position.is_none());
        let (media_type, _) = core.read_resource(info.id, &info.spine[0].path).unwrap();
        assert_eq!(media_type, "application/xhtml+xml");
        core.save_position(info.id, Position { index: 1, fraction: 0.5, progress: 0.6, zoom: 0.0 }).unwrap();
        core.close_book(info.id).unwrap();
        assert!(core.read_resource(info.id, &info.spine[0].path).is_err());

        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let again = core.open_book(&path).unwrap();
        assert_eq!(again.position.map(|p| p.index), Some(1));
        let (recent, problem) = core.recent(10);
        assert!(problem.is_none());
        assert_eq!(recent[0].title, "A Sample Book");
        assert!(recent[0].exists);
    }

    #[test]
    fn a_pdf_without_the_engine_is_an_engine_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.pdf");
        fixtures::write_pdf(&path).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        assert_eq!(core.open_book(&path).unwrap_err().kind, ErrorKind::Engine);
    }

    #[test]
    fn other_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, b"hello").unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        assert_eq!(core.open_book(&path).unwrap_err().kind, ErrorKind::Unsupported);
        assert_eq!(core.open_book(&dir.path().join("absent.pdf")).unwrap_err().kind, ErrorKind::NotFound);
    }

    /// Runs where PDFium is available: FOLIO_TEST_PDFIUM names pdfium.dll.
    #[test]
    fn renders_a_pdf_with_pdfium() {
        let Some(pdfium) = std::env::var_os("FOLIO_TEST_PDFIUM") else { return };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.pdf");
        fixtures::write_pdf(&path).unwrap();
        let core = Core::new(dir.path(), Path::new(&pdfium));
        let info = core.open_book(&path).unwrap();
        assert_eq!(info.format, Format::Pdf);
        assert_eq!(info.title, "Sample PDF");
        assert_eq!(info.authors, "Ada Writer");
        assert_eq!(info.pages, [(612.0, 792.0), (612.0, 792.0), (792.0, 612.0)]);
        let outline: Vec<(&str, Option<u32>)> =
            info.toc.iter().map(|e| (e.title.as_str(), e.target.as_ref().map(|t| t.0))).collect();
        assert_eq!(outline, [("Page one", Some(0)), ("Page three", Some(2))]);

        let bitmap = core.render_page(info.id, 0, 306, 396).unwrap();
        assert_eq!(bitmap.pixels.len(), 306 * 396 * 4);
        // White paper with some dark ink.
        assert_eq!(&bitmap.pixels[..4], &[255, 255, 255, 255]);
        assert!(bitmap.pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 128));
        assert_eq!(core.render_page(info.id, 3, 10, 10).unwrap_err().kind, ErrorKind::InvalidArgument);
        assert_eq!(core.render_page(info.id, 0, 0, 10).unwrap_err().kind, ErrorKind::InvalidArgument);
        core.close_book(info.id).unwrap();
        assert!(core.render_page(info.id, 0, 10, 10).is_err());
    }
}

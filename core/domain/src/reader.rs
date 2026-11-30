//! [`Core`]: the open books, the library and the format engines behind one
//! command layer. Every method may be called from any thread. The library,
//! the PDF engine and each book have their own locks, so reading a resource
//! from one book never waits for a page of another to render.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::book::{Content, Layout, PageHit, PagePoint, SearchOptions, Selection};
use crate::formats::{self, Engines, FormatInfo};
use crate::library::{self, Library, Opened};
use crate::textsearch::{self, TextHit};
use crate::{BookInfo, Error, ErrorKind, Position, RecentBook, Result};

/// Book ids are unique in the process, because the PDF engine is shared by every core.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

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
    content: Content,
    /// Reflowable: the reading order's paths.
    spine: Vec<String>,
}

pub struct Core {
    engines: Engines,
    library: Mutex<Library>,
    books: Mutex<HashMap<u64, Arc<OpenBook>>>,
}

impl Core {
    pub fn new(data_dir: &Path, pdfium_path: &Path) -> Self {
        Self {
            engines: Engines::new(pdfium_path),
            library: Mutex::new(Library::open(data_dir)),
            books: Mutex::new(HashMap::new()),
        }
    }

    /// The formats Folio opens, for file pickers and messages.
    pub fn formats(&self) -> &'static [FormatInfo] {
        formats::FORMATS
    }

    /// Opens a book in any supported format, records it in the library and
    /// returns its structure with the saved position.
    pub fn open_book(&self, path: &Path) -> Result<BookInfo> {
        if !path.is_file() {
            return Err(Error::new(ErrorKind::NotFound, format!("{} was not found.", path.display())));
        }
        let format = formats::detect(path)?;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let loaded = formats::load(format, path, id, &self.engines)?;
        let mut info = BookInfo {
            id,
            format,
            layout: loaded.content.layout(),
            searchable: loaded.searchable(),
            path: path.to_owned(),
            title: loaded.title,
            authors: loaded.authors,
            pages: loaded.pages,
            spine: loaded.spine,
            toc: loaded.toc,
            position: None,
            language: loaded.language,
            right_to_left: loaded.right_to_left,
            two_pages: false,
        };
        if info.title.is_empty() {
            info.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let (size, fingerprint) = library::fingerprint(path).unwrap_or_default();
        let opened = Opened { title: info.title.clone(), authors: info.authors.clone(), format, size, fingerprint };
        info.position = lock(&self.library).record_open(path, opened).map(|p| clamp_position(&info, p));
        let layout = lock(&self.library).page_layout(path);
        info.two_pages = layout.two_pages.unwrap_or(false);
        info.right_to_left = layout.right_to_left.unwrap_or(info.right_to_left);
        let spine = info.spine.iter().map(|item| item.path.clone()).collect();
        lock(&self.books).insert(id, Arc::new(OpenBook { path: path.to_owned(), content: loaded.content, spine }));
        Ok(info)
    }

    fn book(&self, id: u64) -> Result<Arc<OpenBook>> {
        lock(&self.books).get(&id).cloned().ok_or_else(not_open)
    }

    /// Closes a book. Work already running on it (a page being drawn) finishes first.
    pub fn close_book(&self, id: u64) -> Result<()> {
        lock(&self.books).remove(&id).map(drop).ok_or_else(not_open)
    }

    /// Reflowable books: a file from the book, with its media type.
    pub fn read_resource(&self, id: u64, path: &str) -> Result<(String, Vec<u8>)> {
        match &self.book(id)?.content {
            Content::Reflowable(resources) => resources.read(path),
            Content::Paged(_) => Err(Error::new(ErrorKind::InvalidArgument, "Paged books have no resources.")),
        }
    }

    /// Paged books: a page drawn at `width` × `height` pixels.
    pub fn render_page(&self, id: u64, page: u32, width: u32, height: u32) -> Result<Bitmap> {
        let book = self.book(id)?;
        let Content::Paged(pages) = &book.content else {
            return Err(Error::new(ErrorKind::InvalidArgument, "Reflowable books have no fixed pages."));
        };
        let pixels = pages.render(page, width, height)?;
        Ok(Bitmap { width, height, stride: width * 4, pixels })
    }

    fn pages(&self, id: u64) -> Result<Arc<dyn crate::book::Pages>> {
        match &self.book(id)?.content {
            Content::Paged(pages) => Ok(Arc::clone(pages)),
            Content::Reflowable(_) => {
                Err(Error::new(ErrorKind::InvalidArgument, "Reflowable books have no fixed pages."))
            }
        }
    }

    /// Paged books: the matches for `query` on one page. The shell searches a
    /// book page by page, so the engine is free to draw pages in between and a
    /// search can stop at any page.
    pub fn search_page(&self, id: u64, page: u32, query: &str, options: SearchOptions) -> Result<Vec<PageHit>> {
        self.pages(id)?.search(page, query, options)
    }

    /// Reflowable books: the matches for `query` in one document of the
    /// reading order, numbered as the reader page finds them again
    /// (see [`crate::textsearch`]).
    pub fn search_text(&self, id: u64, index: u32, query: &str, options: SearchOptions) -> Result<Vec<TextHit>> {
        let book = self.book(id)?;
        let Content::Reflowable(resources) = &book.content else {
            return Err(Error::new(ErrorKind::InvalidArgument, "Paged books are searched page by page."));
        };
        let path = book
            .spine
            .get(index as usize)
            .ok_or_else(|| Error::new(ErrorKind::InvalidArgument, format!("The book has no section {}.", index + 1)))?;
        let (media_type, bytes) = resources.read(path)?;
        // As a browser reads it: the charset the media type gives, then the document's own.
        let declared = media_type
            .split(';')
            .find_map(|p| p.trim().strip_prefix("charset=").map(|c| c.trim_matches('"').to_owned()))
            .or_else(|| formats::declared_encoding(&bytes));
        let markup = formats::decode_markup(&bytes, declared.as_deref());
        Ok(textsearch::search(&markup, query, options))
    }

    /// Paged books: the text between two points on a page.
    pub fn select_text(&self, id: u64, page: u32, from: PagePoint, to: PagePoint, by_word: bool) -> Result<Selection> {
        self.pages(id)?.select(page, from, to, by_word)
    }

    pub fn save_position(&self, id: u64, position: Position) -> Result<()> {
        let path = self.book(id)?.path.clone();
        lock(&self.library).save_position(&path, position)
    }

    /// Remembers how the reader lays out a book's pages: side by side, and in which direction.
    pub fn save_page_layout(&self, id: u64, two_pages: bool, right_to_left: bool) -> Result<()> {
        let path = self.book(id)?.path.clone();
        lock(&self.library).save_page_layout(&path, two_pages, right_to_left)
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
    let count = match info.layout {
        Layout::Paged => info.pages.len(),
        Layout::Reflowable => info.spine.len(),
    };
    let last = u32::try_from(count.saturating_sub(1)).unwrap_or(u32::MAX);
    let mut position = position.sanitized();
    if position.index > last {
        position.index = last;
        position.fraction = 0.0;
    }
    position
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, fixtures};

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
    fn remembers_a_book_s_page_layout() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("book.epub");
        fixtures::write_epub(&book, fixtures::EpubStyle::Epub3).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let info = core.open_book(&book).unwrap();
        assert!(!info.two_pages && !info.right_to_left);
        core.save_page_layout(info.id, true, true).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let again = core.open_book(&book).unwrap();
        assert!(again.two_pages && again.right_to_left);
        core.save_page_layout(again.id, false, false).unwrap();
        assert!(!Core::new(dir.path(), &dir.path().join("absent-pdfium.dll")).open_book(&book).unwrap().right_to_left);
    }

    #[test]
    fn searches_the_documents_of_a_reflowable_book() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Epub3).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let info = core.open_book(&path).unwrap();
        assert!(info.searchable);
        let options = SearchOptions::default();
        let found: Vec<(u32, usize)> = (0..info.spine.len() as u32)
            .map(|i| (i, core.search_text(info.id, i, "a SECTION", options).unwrap().len()))
            .filter(|(_, n)| *n > 0)
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        let hits = core.search_text(info.id, found[0].0, "section", options).unwrap();
        assert!(hits[0].context.contains("A section"), "{:?}", hits[0]);
        assert!(core.search_text(info.id, info.spine.len() as u32, "x", options).is_err());
    }

    #[test]
    fn a_missing_pdf_engine_is_an_engine_error() {
        // The engine is shared by the process, so this checks loading itself
        // rather than opening a PDF, which another test may already have done.
        let dir = tempfile::tempdir().unwrap();
        let error = crate::pdf::PdfEngine::load(&dir.path().join("absent-pdfium.dll")).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Engine);
    }

    #[test]
    fn other_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.xyz");
        std::fs::write(&path, b"hello").unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let error = core.open_book(&path).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert!(error.message.contains("EPUB, PDF"), "{}", error.message);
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

        // Search: every page of the fixture repeats the same sentences.
        let options = SearchOptions::default();
        let hits = core.search_page(info.id, 0, "lamp", options).unwrap();
        assert_eq!(hits.len(), 3, "{hits:?}");
        let first = &hits[0];
        assert!(first.context.contains("lamp on the desk"), "{}", first.context);
        let rect = first.rects[0];
        assert!(
            rect.left > 0.05 && rect.right < 0.5 && rect.top > 0.1 && rect.bottom < 0.3 && rect.top < rect.bottom,
            "{rect:?}"
        );
        assert!(
            core.search_page(info.id, 0, "LAMP", SearchOptions { match_case: true, whole_word: false })
                .unwrap()
                .is_empty()
        );
        assert!(
            core.search_page(info.id, 0, "lam", SearchOptions { match_case: false, whole_word: true })
                .unwrap()
                .is_empty()
        );
        assert!(core.search_page(info.id, 0, "   ", options).unwrap().is_empty());
        assert_eq!(core.search_page(info.id, 9, "lamp", options).unwrap_err().kind, ErrorKind::InvalidArgument);

        // Selection: from the start of the match to its end, then by word.
        let mid_y = (rect.top + rect.bottom) / 2.0;
        let selected = core
            .select_text(
                info.id,
                0,
                PagePoint { x: rect.left + 0.001, y: mid_y },
                PagePoint { x: rect.right - 0.001, y: mid_y },
                false,
            )
            .unwrap();
        assert_eq!(selected.text, "lamp");
        let word = core
            .select_text(
                info.id,
                0,
                PagePoint { x: rect.left + 0.01, y: mid_y },
                PagePoint { x: rect.left + 0.01, y: mid_y },
                true,
            )
            .unwrap();
        assert_eq!(word.text, "lamp");
        assert_eq!(word.rects.len(), 1);
        // A point in the margin selects the nearest text rather than nothing.
        let margin = core
            .select_text(info.id, 0, PagePoint { x: 0.01, y: mid_y }, PagePoint { x: 0.01, y: mid_y }, true)
            .unwrap();
        assert_eq!(margin.text, "The");
        assert_eq!(core.render_page(info.id, 0, 0, 10).unwrap_err().kind, ErrorKind::InvalidArgument);
        core.close_book(info.id).unwrap();
        assert!(core.render_page(info.id, 0, 10, 10).is_err());
    }
}

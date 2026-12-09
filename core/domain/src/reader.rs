//! [`Core`]: the open books, the library and the format engines behind one
//! command layer. Every method may be called from any thread. The library,
//! the PDF engine and each book have their own locks, so reading a resource
//! from one book never waits for a page of another to render.
//!
//! A panic while opening or reading one book is contained to that book
//! (see [`Core::guarded`]): the book is closed, later calls on it say it
//! stopped, and the library and the other open books carry on. Panics in
//! library work are not contained here; the C ABI marks the whole core
//! unusable for those.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::book::{Content, Layout, PageHit, PagePoint, Resources, SearchOptions, Selection, TextRect};
use crate::browse::{self, Fact, Inspection, Region};
use crate::export;
use crate::formats::{self, Engines, FormatInfo};
use crate::library::{self, Library, Opened};
use crate::ocr::{Ocr, OcrPage};
use crate::textsearch::{self, TextHit};
use crate::{BookInfo, Error, ErrorKind, Position, RecentBook, Result};

/// Book ids are unique in the process, because the PDF engine is shared by every core.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn missing_page(page: u32) -> Error {
    Error::new(ErrorKind::InvalidArgument, format!("The book has no page {}.", u64::from(page) + 1))
}

fn read_markup(resources: &dyn Resources, path: &str) -> Result<String> {
    let (media_type, bytes) = resources.read(path)?;
    // As a browser reads it: the charset the media type gives, then the document's own.
    let declared = media_type
        .split(';')
        .find_map(|p| p.trim().strip_prefix("charset=").map(|c| c.trim_matches('"').to_owned()))
        .or_else(|| formats::declared_encoding(&bytes));
    Ok(formats::decode_markup(&bytes, declared.as_deref()))
}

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
    /// What an export needs to know about the book.
    title: String,
    authors: String,
    language: String,
    toc: Vec<crate::TocEntry>,
    page_count: u32,
    /// Paged books: each page's size in points.
    page_sizes: Vec<(f32, f32)>,
    /// Names this file's pages in the OCR store: its fingerprint.
    ocr_key: String,
    /// Pages read by OCR, loaded from the store or read in this session.
    ocr_pages: Mutex<HashMap<u32, Arc<OcrPage>>>,
}

/// What `Core::ocr_page` found for a page.
#[derive(Debug, Clone, PartialEq)]
pub enum OcrOutcome {
    /// The page has text of its own and was not read.
    OwnText,
    /// The page was read (now, or earlier and kept).
    Read { words: u32, agreed: u32, reread: u32 },
}

/// Where a page's text comes from.
enum PageText {
    Own,
    Ocr(Arc<OcrPage>),
    None,
}

pub struct Core {
    engines: Engines,
    library: Mutex<Library>,
    books: Mutex<HashMap<u64, Arc<OpenBook>>>,
    /// Books closed by a contained panic, so later calls on them say why.
    stopped: Mutex<HashSet<u64>>,
    ocr: Ocr,
}

impl Core {
    pub fn new(data_dir: &Path, pdfium_path: &Path) -> Self {
        Self::with_ocr(data_dir, pdfium_path, crate::default_tesseract_path().as_deref())
    }

    /// A core whose bundled Tesseract is under `tesseract` (`bin\tesseract.exe`, `tessdata\`).
    pub fn with_ocr(data_dir: &Path, pdfium_path: &Path, tesseract: Option<&Path>) -> Self {
        Self {
            ocr: Ocr::new(data_dir, tesseract),
            engines: Engines::new(pdfium_path),
            library: Mutex::new(Library::open(data_dir)),
            books: Mutex::new(HashMap::new()),
            stopped: Mutex::new(HashSet::new()),
        }
    }

    /// The formats Folio opens, for file pickers and messages.
    pub fn formats(&self) -> &'static [FormatInfo] {
        formats::FORMATS
    }

    /// Opens a book in any supported format, records it in the library and
    /// returns its structure with the saved position.
    pub fn open_book(&self, path: &Path) -> Result<BookInfo> {
        self.open(path, true)
    }

    /// Opens a book to look at, as Browse does: the library is not touched,
    /// so the book is not added to the recent list and no position is given.
    pub fn preview_book(&self, path: &Path) -> Result<BookInfo> {
        self.open(path, false)
    }

    fn open(&self, path: &Path, record: bool) -> Result<BookInfo> {
        if !path.is_file() {
            return Err(Error::new(ErrorKind::NotFound, format!("{} was not found.", path.display())));
        }
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        // Detection and loading touch only the new book, so a panic in them
        // leaves nothing half-changed: the file is refused and Folio carries on.
        let (format, loaded) = catch_unwind(AssertUnwindSafe(|| {
            let format = formats::detect(path)?;
            Ok((format, formats::load(format, path, id, &self.engines)?))
        }))
        .unwrap_or_else(|payload| {
            Err(Error::new(
                ErrorKind::Damaged,
                format!(
                    "Folio could not read this file because of an internal error ({}).",
                    crate::panics::describe(&*payload)
                ),
            ))
        })?;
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
            ocr_available: false,
        };
        if info.layout == Layout::Paged && self.ocr.available() {
            info.ocr_available = true;
            info.searchable = true;
        }
        if info.title.is_empty() {
            info.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let (size, fingerprint) = library::fingerprint(path).unwrap_or_default();
        let opened = Opened {
            title: info.title.clone(),
            authors: info.authors.clone(),
            format,
            size,
            fingerprint: fingerprint.clone(),
        };
        if record {
            info.position = lock(&self.library).record_open(path, opened).map(|p| clamp_position(&info, p));
            let layout = lock(&self.library).page_layout(path);
            info.two_pages = layout.two_pages.unwrap_or(false);
            info.right_to_left = layout.right_to_left.unwrap_or(info.right_to_left);
        }
        let spine = info.spine.iter().map(|item| item.path.clone()).collect();
        let book = OpenBook {
            path: path.to_owned(),
            content: loaded.content,
            spine,
            title: info.title.clone(),
            authors: info.authors.clone(),
            language: info.language.clone(),
            toc: info.toc.clone(),
            page_count: u32::try_from(info.pages.len()).unwrap_or(u32::MAX),
            page_sizes: info.pages.clone(),
            ocr_key: if fingerprint.is_empty() { String::new() } else { format!("{fingerprint}-{size}") },
            ocr_pages: Mutex::new(HashMap::new()),
        };
        lock(&self.books).insert(id, Arc::new(book));
        Ok(info)
    }

    fn book(&self, id: u64) -> Result<Arc<OpenBook>> {
        if let Some(book) = lock(&self.books).get(&id) {
            return Ok(Arc::clone(book));
        }
        Err(if lock(&self.stopped).contains(&id) { stopped() } else { not_open() })
    }

    /// Runs `work` on one open book. A panic inside it closes that book only:
    /// its state may be half-changed, so it is dropped, and later calls on it
    /// return the same error. Other books and the library are untouched.
    fn guarded<T>(&self, id: u64, work: impl FnOnce(&OpenBook) -> Result<T>) -> Result<T> {
        let book = self.book(id)?;
        match catch_unwind(AssertUnwindSafe(|| work(&book))) {
            Ok(result) => result,
            Err(payload) => {
                lock(&self.stopped).insert(id);
                lock(&self.books).remove(&id);
                Err(Error::new(
                    ErrorKind::Internal,
                    format!("{} ({})", stopped().message, crate::panics::describe(&*payload)),
                ))
            }
        }
    }

    /// Closes a book. Work already running on it (a page being drawn) finishes first.
    pub fn close_book(&self, id: u64) -> Result<()> {
        if lock(&self.stopped).remove(&id) {
            return Ok(());
        }
        lock(&self.books).remove(&id).map(drop).ok_or_else(not_open)
    }

    /// Reflowable books: a file from the book, with its media type.
    pub fn read_resource(&self, id: u64, path: &str) -> Result<(String, Vec<u8>)> {
        self.guarded(id, |book| match &book.content {
            Content::Reflowable(resources) => resources.read(path),
            Content::Paged(_) => Err(Error::new(ErrorKind::InvalidArgument, "Paged books have no resources.")),
        })
    }

    /// Paged books: a page drawn at `width` × `height` pixels.
    pub fn render_page(&self, id: u64, page: u32, width: u32, height: u32) -> Result<Bitmap> {
        self.guarded(id, |book| {
            let Content::Paged(pages) = &book.content else {
                return Err(Error::new(ErrorKind::InvalidArgument, "Reflowable books have no fixed pages."));
            };
            let pixels = pages.render(page, width, height)?;
            Ok(Bitmap { width, height, stride: width * 4, pixels })
        })
    }

    /// Facts for the sampled page and its book, independent of the shell's display.
    pub fn inspect_book(&self, id: u64, page: u32) -> Result<Inspection> {
        self.inspect(id, page, true)
    }

    /// Only the facts needed for a Browse preview, without work over the rest of the book.
    pub fn inspect_book_sample(&self, id: u64, page: u32) -> Result<Inspection> {
        self.inspect(id, page, false)
    }

    fn inspect(&self, id: u64, page: u32, whole_book: bool) -> Result<Inspection> {
        self.guarded(id, |book| match &book.content {
            Content::Reflowable(resources) => {
                let mut facts = resources.facts();
                facts.push(Fact::new("Sections", book.spine.len()));
                if whole_book
                    && let Ok(words) = book.spine.iter().try_fold(0usize, |sum, path| {
                        let markup = read_markup(resources.as_ref(), path)?;
                        let text = textsearch::document_text(&markup);
                        let count = text
                            .split(|c| c.is_whitespace())
                            .filter(|word| word.iter().any(|c| c.is_alphanumeric()))
                            .count();
                        Ok::<_, Error>(sum + count)
                    })
                {
                    facts.push(Fact::new("Words", words));
                }
                facts.push(Fact::new("Contents", if book.toc.is_empty() { "No" } else { "Yes" }));
                Ok(Inspection { facts, ..Inspection::default() })
            }
            Content::Paged(pages) => {
                if page >= book.page_count {
                    return Err(missing_page(page));
                }
                let size = std::fs::metadata(&book.path).ok().map(|m| m.len());
                let mut inspection =
                    if whole_book { pages.inspect(page, size)? } else { pages.inspect_sample(page, size)? };
                if inspection.center.is_none()
                    && let Some(read) = self.ocr_read(book, page)
                {
                    inspection.center = browse::center(read.words.iter().map(|word| {
                        let [left, top, right, bottom] = word.rect;
                        TextRect { left, top, right, bottom }
                    }));
                }
                Ok(inspection)
            }
        })
    }

    pub fn render_region(&self, id: u64, page: u32, region: Region) -> Result<Bitmap> {
        self.guarded(id, |book| {
            let pages = paged(book)?;
            if page >= book.page_count {
                return Err(missing_page(page));
            }
            region.check()?;
            let pixels = pages.render_region(page, region)?;
            Ok(Bitmap { width: region.width, height: region.height, stride: region.width * 4, pixels })
        })
    }

    /// Paged books: the matches for `query` on one page. The shell searches a
    /// book page by page, so the engine is free to draw pages in between and a
    /// search can stop at any page.
    pub fn search_page(&self, id: u64, page: u32, query: &str, options: SearchOptions) -> Result<Vec<PageHit>> {
        self.guarded(id, |book| match self.page_text(book, page)? {
            PageText::Own => paged(book)?.search(page, query, options),
            PageText::Ocr(read) => Ok(read.layout().search(query, options)),
            PageText::None => Ok(Vec::new()),
        })
    }

    /// Reflowable books: the matches for `query` in one document of the
    /// reading order, numbered as the reader page finds them again
    /// (see [`crate::textsearch`]).
    pub fn search_text(&self, id: u64, index: u32, query: &str, options: SearchOptions) -> Result<Vec<TextHit>> {
        self.guarded(id, |book| {
            let Content::Reflowable(resources) = &book.content else {
                return Err(Error::new(ErrorKind::InvalidArgument, "Paged books are searched page by page."));
            };
            let path = book.spine.get(index as usize).ok_or_else(|| {
                Error::new(ErrorKind::InvalidArgument, format!("The book has no section {}.", index + 1))
            })?;
            let markup = read_markup(resources.as_ref(), path)?;
            Ok(textsearch::search(&markup, query, options))
        })
    }

    /// Paged books: the text between two points on a page.
    pub fn select_text(&self, id: u64, page: u32, from: PagePoint, to: PagePoint, by_word: bool) -> Result<Selection> {
        self.guarded(id, |book| match self.page_text(book, page)? {
            PageText::Own => paged(book)?.select(page, from, to, by_word),
            PageText::Ocr(read) => Ok(read.layout().select(from, to, by_word)),
            PageText::None => Ok(Selection::default()),
        })
    }

    /// Writes the book's text to `path` as Markdown, plain text or Word.
    /// Reflowable books are read document by document, paged books page by
    /// page from their text layer; see [`crate::export`].
    pub fn export_book(&self, id: u64, format: export::ExportFormat, path: &Path) -> Result<()> {
        let document = self.guarded(id, |book| {
            let source =
                export::Source { title: &book.title, authors: &book.authors, language: &book.language, toc: &book.toc };
            match &book.content {
                Content::Reflowable(resources) => {
                    let spine: Vec<crate::SpineItem> =
                        book.spine.iter().map(|path| crate::SpineItem { path: path.clone(), size: 0 }).collect();
                    export::read_reflowable(&source, resources.as_ref(), &spine)
                }
                Content::Paged(pages) => export::read_paged(&source, book.page_count, |page| {
                    let own = pages.lines(page)?;
                    if own.iter().any(|l| !l.text.trim().is_empty()) {
                        return Ok(own);
                    }
                    let height = book.page_sizes.get(page as usize).map_or(792.0, |s| s.1);
                    Ok(self.ocr_read(book, page).map(|read| read.lines(height)).unwrap_or_default())
                }),
            }
        })?;
        export::write(&document, format, path)
    }

    /// Reflowable books: a sample of the book's text, for Browse. From
    /// document `from` of the reading order on (wrapping round), the first
    /// with at least [`SAMPLE_MIN`] characters of text gives up to
    /// [`SAMPLE_MAX`], ending at a word. Returns the document's index and the text.
    pub fn sample_text(&self, id: u64, from: u32) -> Result<(u32, String)> {
        self.guarded(id, |book| {
            let Content::Reflowable(resources) = &book.content else {
                return Err(Error::new(ErrorKind::InvalidArgument, "Paged books are sampled by drawing a page."));
            };
            let count = book.spine.len();
            if count == 0 {
                return Ok((0, String::new()));
            }
            let mut longest: (u32, String) = (0, String::new());
            for step in 0..count.min(64) {
                let index = (from as usize + step) % count;
                let Ok(markup) = read_markup(resources.as_ref(), &book.spine[index]) else { continue };
                let text: String = textsearch::document_text(&markup).into_iter().collect();
                let text = text.trim();
                let index = u32::try_from(index).unwrap_or(0);
                if text.chars().count() >= SAMPLE_MIN {
                    return Ok((index, cut_at_word(text, SAMPLE_MAX)));
                }
                if text.len() > longest.1.len() {
                    longest = (index, cut_at_word(text, SAMPLE_MAX));
                }
            }
            Ok(longest)
        })
    }

    /// Paged books: reads a page's text by OCR when it has none of its own,
    /// through the cascade in [`crate::ocr`], and keeps it for search,
    /// selection and export. A page read before is not read again.
    pub fn ocr_page(&self, id: u64, page: u32) -> Result<OcrOutcome> {
        self.guarded(id, |book| {
            let pages = paged(book)?;
            if page >= book.page_count {
                return Err(Error::new(ErrorKind::InvalidArgument, format!("The book has no page {}.", page + 1)));
            }
            if pages.page_has_text(page)? {
                return Ok(OcrOutcome::OwnText);
            }
            let read = match self.ocr_read(book, page) {
                Some(read) => read,
                None => {
                    let size = book.page_sizes.get(page as usize).copied().unwrap_or((612.0, 792.0));
                    let read = Arc::new(self.ocr.read(&book.ocr_key, pages.as_ref(), page, size)?);
                    lock(&book.ocr_pages).insert(page, Arc::clone(&read));
                    read
                }
            };
            let words = u32::try_from(read.words.len()).unwrap_or(u32::MAX);
            Ok(OcrOutcome::Read { words, agreed: read.agreed, reread: read.reread })
        })
    }

    /// A page read by OCR earlier: in memory, or kept in the store.
    fn ocr_read(&self, book: &OpenBook, page: u32) -> Option<Arc<OcrPage>> {
        if let Some(read) = lock(&book.ocr_pages).get(&page) {
            return Some(Arc::clone(read));
        }
        if book.ocr_key.is_empty() {
            return None;
        }
        let read = Arc::new(self.ocr.cached(&book.ocr_key, page)?);
        lock(&book.ocr_pages).insert(page, Arc::clone(&read));
        Some(read)
    }

    fn page_text(&self, book: &OpenBook, page: u32) -> Result<PageText> {
        if paged(book)?.page_has_text(page)? {
            return Ok(PageText::Own);
        }
        Ok(self.ocr_read(book, page).map_or(PageText::None, PageText::Ocr))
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

/// Browse samples: a document with less text than this is skipped (a cover,
/// a title page), and a sample is at most this long.
const SAMPLE_MIN: usize = 600;
const SAMPLE_MAX: usize = 1500;

fn cut_at_word(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max).collect();
    let end = cut.rfind(char::is_whitespace).unwrap_or(cut.len());
    format!("{}…", cut[..end].trim_end())
}

fn paged(book: &OpenBook) -> Result<&Arc<dyn crate::book::Pages>> {
    match &book.content {
        Content::Paged(pages) => Ok(pages),
        Content::Reflowable(_) => Err(Error::new(ErrorKind::InvalidArgument, "Reflowable books have no fixed pages.")),
    }
}

fn not_open() -> Error {
    Error::new(ErrorKind::InvalidArgument, "That book is not open.")
}

fn stopped() -> Error {
    Error::new(
        ErrorKind::Internal,
        "This book stopped after an internal error in Folio. Close its tab and open it again; other books are not affected.",
    )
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
    fn previews_leave_the_library_alone_and_sample_reflowable_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Epub3).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let info = core.preview_book(&path).unwrap();
        assert!(info.position.is_none());
        assert!(core.recent(10).0.is_empty());
        let (index, text) = core.sample_text(info.id, 0).unwrap();
        assert!((index as usize) < info.spine.len());
        assert!(!text.is_empty() && !text.contains('<'), "{text}");
        core.close_book(info.id).unwrap();
        assert_eq!(cut_at_word("one two three four", 9), "one two…");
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

    /// Pages that panic when drawn, as a bug in a format adapter would.
    struct Faulty;

    impl crate::book::Pages for Faulty {
        fn render(&self, _page: u32, _width: u32, _height: u32) -> Result<Vec<u8>> {
            let pages: Vec<u8> = Vec::new();
            Ok(vec![pages[3]])
        }
    }

    #[test]
    fn a_panic_in_one_book_stops_only_that_book() {
        crate::panics::install_hook();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Epub3).unwrap();
        let core = Core::new(dir.path(), &dir.path().join("absent-pdfium.dll"));
        let good = core.open_book(&path).unwrap();
        let faulty = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        lock(&core.books).insert(
            faulty,
            Arc::new(OpenBook {
                path: dir.path().join("faulty"),
                content: Content::Paged(Arc::new(Faulty)),
                spine: Vec::new(),
                title: String::new(),
                authors: String::new(),
                language: String::new(),
                toc: Vec::new(),
                page_count: 1,
                page_sizes: vec![(612.0, 792.0)],
                ocr_key: String::new(),
                ocr_pages: Mutex::new(HashMap::new()),
            }),
        );

        let error = core.render_page(faulty, 0, 10, 10).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Internal);
        assert!(
            error.message.contains("index out of bounds") && error.message.contains("reader.rs"),
            "{}",
            error.message
        );
        // The book is closed, and says why when asked again.
        let again = core.render_page(faulty, 0, 10, 10).unwrap_err();
        assert_eq!(again.kind, ErrorKind::Internal);
        assert!(again.message.contains("stopped"), "{}", again.message);
        // The other book and the library carry on.
        assert!(core.read_resource(good.id, &good.spine[0].path).is_ok());
        core.save_position(good.id, Position { index: 1, fraction: 0.0, progress: 0.5, zoom: 0.0 }).unwrap();
        core.close_book(faulty).unwrap();
        assert_eq!(core.render_page(faulty, 0, 10, 10).unwrap_err().kind, ErrorKind::InvalidArgument);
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

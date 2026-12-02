//! The library: every book Folio has opened, with its saved position, kept
//! in `library.json` in the data folder.
//!
//! Format version 1:
//!
//! ```json
//! { "version": 1, "books": [ { "path": "D:\\Books\\a.epub", "title": "A", "authors": "B",
//!   "format": "epub", "size": 1234, "fingerprint": "0f3c…", "last_opened": 1764400000,
//!   "recent": true, "position": { "index": 3, "fraction": 0.25, "progress": 0.1, "zoom": 0.0 } } ] }
//! ```
//!
//! Writes go to a temporary file in the same folder, which is flushed to disk
//! and then renamed over the old file, so an interrupted write leaves the
//! previous library whole. A file that cannot be read, or that has a newer
//! version, is never overwritten: the library then works in memory only and
//! reports the problem.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Error, ErrorKind, Format, Position, RecentBook, Result, text};

pub const FILE_NAME: &str = "library.json";
pub const VERSION: u32 = 1;
/// The oldest books beyond this many are forgotten.
pub const MAX_BOOKS: usize = 2000;
/// Bytes read from the start of a file for its fingerprint.
const FINGERPRINT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    path: String,
    title: String,
    #[serde(default)]
    authors: String,
    /// The format's key ("epub", "pdf"). A string, so a library written by a
    /// newer Folio with more formats still loads.
    format: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    last_opened: i64,
    #[serde(default)]
    recent: bool,
    #[serde(default)]
    position: Option<Position>,
    /// How the reader chose to lay out a paged book's pages, where they chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    two_pages: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    right_to_left: Option<bool>,
}

/// How the reader chose to lay out a book's pages, where they chose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageLayout {
    pub two_pages: Option<bool>,
    pub right_to_left: Option<bool>,
}

#[derive(Serialize, Deserialize)]
struct Model {
    version: u32,
    #[serde(default)]
    books: Vec<Entry>,
}

/// What is recorded about a book when it is opened.
#[derive(Debug, Clone)]
pub struct Opened {
    pub title: String,
    pub authors: String,
    pub format: Format,
    pub size: u64,
    pub fingerprint: String,
}

pub struct Library {
    file: PathBuf,
    books: Vec<Entry>,
    /// False when the file on disk must not be replaced.
    writable: bool,
    problem: Option<String>,
}

impl Library {
    /// Reads the library in `data_dir`. This never fails: a missing file is
    /// an empty library, and an unreadable one is reported by [`Library::problem`].
    pub fn open(data_dir: &Path) -> Self {
        let file = data_dir.join(FILE_NAME);
        let mut library = Self { file, books: Vec::new(), writable: true, problem: None };
        let text = match fs::read(&library.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return library,
            Err(e) => {
                library.refuse(format!("The library could not be read ({e}). Reading positions are not being saved."));
                return library;
            }
        };
        match serde_json::from_slice::<Model>(&text) {
            Ok(model) if model.version > VERSION => library.refuse(format!(
                "The library was written by a newer version of Folio (format {}). Reading positions are not being saved.",
                model.version
            )),
            Ok(model) => library.books = model.books,
            Err(e) => library.refuse(format!(
                "The library file is damaged ({e}). It has been left as it is, and reading positions are not being saved."
            )),
        }
        library
    }

    fn refuse(&mut self, problem: String) {
        self.writable = false;
        self.problem = Some(problem);
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Records that `path` was opened and returns its saved position. A book
    /// not known at this path is matched by fingerprint to an entry whose file
    /// is gone, so a moved or renamed book keeps its place.
    pub fn record_open(&mut self, path: &Path, opened: Opened) -> Option<Position> {
        let path_text = path.to_string_lossy().into_owned();
        let index = self.find(&path_text).or_else(|| {
            (!opened.fingerprint.is_empty())
                .then(|| {
                    self.books.iter().position(|b| {
                        b.fingerprint == opened.fingerprint && b.size == opened.size && !Path::new(&b.path).exists()
                    })
                })
                .flatten()
        });
        let entry = match index {
            Some(i) => &mut self.books[i],
            None => {
                self.books.push(Entry {
                    path: String::new(),
                    title: String::new(),
                    authors: String::new(),
                    format: String::new(),
                    size: 0,
                    fingerprint: String::new(),
                    last_opened: 0,
                    recent: true,
                    position: None,
                    two_pages: None,
                    right_to_left: None,
                });
                self.books.last_mut().expect("just pushed")
            }
        };
        entry.path = path_text;
        entry.title = opened.title;
        entry.authors = opened.authors;
        entry.format = opened.format.key().to_owned();
        entry.size = opened.size;
        entry.fingerprint = opened.fingerprint;
        entry.last_opened = now();
        entry.recent = true;
        let position = entry.position;
        let _ = self.save();
        position
    }

    pub fn save_position(&mut self, path: &Path, position: Position) -> Result<()> {
        let path_text = path.to_string_lossy();
        let Some(i) = self.find(&path_text) else {
            return Err(Error::new(ErrorKind::NotFound, "The book is not in the library."));
        };
        self.books[i].position = Some(position.sanitized());
        self.save()
    }

    /// The page layout the reader chose for a book.
    pub fn page_layout(&self, path: &Path) -> PageLayout {
        self.find(&path.to_string_lossy())
            .map(|i| PageLayout { two_pages: self.books[i].two_pages, right_to_left: self.books[i].right_to_left })
            .unwrap_or_default()
    }

    pub fn save_page_layout(&mut self, path: &Path, two_pages: bool, right_to_left: bool) -> Result<()> {
        let Some(i) = self.find(&path.to_string_lossy()) else {
            return Err(Error::new(ErrorKind::NotFound, "The book is not in the library."));
        };
        self.books[i].two_pages = Some(two_pages);
        self.books[i].right_to_left = Some(right_to_left);
        self.save()
    }

    /// The most recently opened books still on the recent list, newest first.
    pub fn recent(&self, limit: usize) -> Vec<RecentBook> {
        let mut books: Vec<&Entry> = self.books.iter().filter(|b| b.recent).collect();
        books.sort_by_key(|b| std::cmp::Reverse(b.last_opened));
        books
            .into_iter()
            .take(limit)
            .map(|b| RecentBook {
                path: b.path.clone(),
                title: b.title.clone(),
                authors: b.authors.clone(),
                format: Format::from_key(&b.format),
                format_name: Format::from_key(&b.format)
                    .map_or_else(|| b.format.to_uppercase(), |f| f.name().to_owned()),
                progress: b.position.map_or(0.0, |p| p.progress),
                last_opened: b.last_opened,
                exists: Path::new(&b.path).is_file(),
            })
            .collect()
    }

    /// Empties the recent list. Saved positions are kept.
    pub fn clear_recent(&mut self) -> Result<()> {
        for book in &mut self.books {
            book.recent = false;
        }
        self.save()
    }

    fn find(&self, path: &str) -> Option<usize> {
        let key = key(path);
        self.books.iter().position(|b| self::key(&b.path) == key)
    }

    fn save(&mut self) -> Result<()> {
        if !self.writable {
            return Err(Error::new(ErrorKind::Io, self.problem.clone().unwrap_or_default()));
        }
        if self.books.len() > MAX_BOOKS {
            self.books.sort_by_key(|b| std::cmp::Reverse(b.last_opened));
            self.books.truncate(MAX_BOOKS);
        }
        let model = Model { version: VERSION, books: self.books.clone() };
        let bytes = serde_json::to_vec_pretty(&model)
            .map_err(|e| Error::new(ErrorKind::Internal, format!("The library could not be encoded: {e}")))?;
        match write_atomically(&self.file, &bytes) {
            Ok(()) => {
                self.problem = None;
                Ok(())
            }
            Err(e) => {
                let error = Error::io("The library could not be saved", &e);
                self.problem = Some(format!("{error}. Reading positions are not being saved."));
                Err(error)
            }
        }
    }
}

/// Paths compare without regard to case or separator, as Windows does.
fn key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn write_atomically(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = file.with_extension("json.tmp");
    {
        let mut out = fs::File::create(&temporary)?;
        out.write_all(bytes)?;
        out.sync_all()?;
    }
    // On Windows this is MoveFileEx with MOVEFILE_REPLACE_EXISTING.
    fs::rename(&temporary, file)
}

/// The file's size and a hash of its first 64 KiB, as a hex string.
pub fn fingerprint(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut head = Vec::with_capacity(FINGERPRINT_BYTES);
    Read::take(&mut file, FINGERPRINT_BYTES as u64).read_to_end(&mut head)?;
    Ok((size, format!("{:016x}", text::fnv1a(&head))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(title: &str, fingerprint: &str) -> Opened {
        Opened {
            title: title.into(),
            authors: "Author".into(),
            format: Format::Epub,
            size: 10,
            fingerprint: fingerprint.into(),
        }
    }

    fn position(index: u32) -> Position {
        Position { index, fraction: 0.5, progress: 0.25, zoom: 0.0 }
    }

    #[test]
    fn positions_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("a.epub");
        fs::write(&book, b"x").unwrap();
        let mut library = Library::open(dir.path());
        assert_eq!(library.record_open(&book, opened("A", "f1")), None);
        library.save_position(&book, position(3)).unwrap();

        let mut library = Library::open(dir.path());
        assert!(library.problem().is_none());
        // The same file under a different case is the same book.
        let upper = PathBuf::from(book.to_string_lossy().to_uppercase());
        assert_eq!(library.record_open(&upper, opened("A", "f1")), Some(position(3)));
        let recent = library.recent(10);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].progress, 0.25);
    }

    #[test]
    fn a_moved_book_keeps_its_position() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old.epub");
        let new = dir.path().join("new.epub");
        fs::write(&old, b"x").unwrap();
        let mut library = Library::open(dir.path());
        library.record_open(&old, opened("A", "same"));
        library.save_position(&old, position(7)).unwrap();
        fs::rename(&old, &new).unwrap();
        assert_eq!(library.record_open(&new, opened("A", "same")), Some(position(7)));
        assert_eq!(library.recent(10).len(), 1);
    }

    #[test]
    fn clearing_recent_keeps_positions() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("a.pdf");
        let mut library = Library::open(dir.path());
        library.record_open(&book, opened("A", "f"));
        library.save_position(&book, position(2)).unwrap();
        library.clear_recent().unwrap();
        assert!(library.recent(10).is_empty());
        assert_eq!(library.record_open(&book, opened("A", "f")), Some(position(2)));
        assert_eq!(library.recent(10).len(), 1);
    }

    #[test]
    fn a_damaged_or_newer_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE_NAME);
        for content in [&b"{ not json"[..], &br#"{"version": 99, "books": []}"#[..]] {
            fs::write(&file, content).unwrap();
            let mut library = Library::open(dir.path());
            assert!(library.problem().is_some());
            library.record_open(&dir.path().join("a.epub"), opened("A", "f"));
            assert!(library.save_position(&dir.path().join("a.epub"), position(1)).is_err());
            assert_eq!(fs::read(&file).unwrap(), content);
        }
    }

    #[test]
    fn positions_are_sanitized() {
        let dir = tempfile::tempdir().unwrap();
        let book = dir.path().join("a.pdf");
        let mut library = Library::open(dir.path());
        library.record_open(&book, opened("A", "f"));
        let wild = Position { index: 1, fraction: f64::NAN, progress: 7.0, zoom: -3.0 };
        library.save_position(&book, wild).unwrap();
        let saved = library.record_open(&book, opened("A", "f")).unwrap();
        assert_eq!(saved, Position { index: 1, fraction: 0.0, progress: 1.0, zoom: -1.0 });
        // Actual size is kept as it is.
        library.save_position(&book, Position { zoom: -2.0, ..saved }).unwrap();
        assert_eq!(library.record_open(&book, opened("A", "f")).unwrap().zoom, -2.0);
    }

    #[test]
    fn the_oldest_books_are_forgotten_beyond_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path());
        for i in 0..MAX_BOOKS + 5 {
            library.books.push(Entry {
                path: format!("C:\\b{i}.pdf"),
                title: String::new(),
                authors: String::new(),
                format: "pdf".into(),
                size: 0,
                fingerprint: String::new(),
                last_opened: i as i64,
                recent: true,
                position: None,
                two_pages: None,
                right_to_left: None,
            });
        }
        library.save().unwrap();
        assert_eq!(Library::open(dir.path()).books.len(), MAX_BOOKS);
    }
}

//! Folio's domain core.
//!
//! [`Core`] owns the open books, the library of recently opened books with
//! their saved positions ([`library`]) and the file formats ([`formats`]).
//! Every format becomes one of two kinds of book ([`book`]): a reflowable
//! book (a reading order of XHTML documents, as EPUB has) or a paged book
//! (fixed pages drawn to bitmaps, as PDF has). The shell has one view for
//! each kind. The core has no dependency on any shell: the C ABI facade in
//! `core/ffi` and the CLI in `cli/` both use it directly.

pub mod book;
pub mod browse;
pub mod dnd;
pub mod drm;
pub mod epub;
pub mod export;
pub mod fixtures;
pub mod formats;
pub mod library;
pub mod ocr;
pub mod panics;
mod paths;
pub mod pdf;
mod reader;
mod scale;
mod text;
pub mod textsearch;

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use book::Layout;
pub use drm::Drm;
pub use reader::{Bitmap, Core, OcrOutcome};

/// The kinds of expected failure. The shell words its messages from these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidArgument,
    NotFound,
    Io,
    Unsupported,
    Damaged,
    Password,
    Engine,
    Internal,
    /// The book is protected by DRM; [`Error::drm`] names the scheme.
    Drm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// Set with [`ErrorKind::Drm`].
    pub drm: Option<Drm>,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), drm: None }
    }

    pub(crate) fn io(context: &str, error: &std::io::Error) -> Self {
        let kind = match error.kind() {
            std::io::ErrorKind::NotFound => ErrorKind::NotFound,
            _ => ErrorKind::Io,
        };
        Self::new(kind, format!("{context}: {error}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// A file format Folio opens. [`formats::FORMATS`] lists each with its
/// name, extensions and layout; adding a format adds a variant here and an
/// adapter in [`formats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Pdf,
    Epub,
    Fb2,
    Text,
    Html,
    Markdown,
    Comic,
    Kindle,
    Djvu,
    Xps,
    Word,
    OpenDocument,
    Rtf,
    Chm,
    Image,
    Tiff,
}

impl Format {
    fn info(self) -> &'static formats::FormatInfo {
        formats::FORMATS.iter().find(|f| f.format == self).expect("every format is listed")
    }

    /// The name people know the format by, such as "EPUB".
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// The stable key stored in library.json, such as "epub".
    pub fn key(self) -> &'static str {
        self.info().key
    }

    pub fn layout(self) -> Layout {
        self.info().layout
    }

    pub fn from_key(key: &str) -> Option<Self> {
        formats::FORMATS.iter().find(|f| f.key == key).map(|f| f.format)
    }
}

/// Where the reader is in a book.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    /// PDF: the page index. EPUB: the spine index.
    pub index: u32,
    /// How far into that page or spine item the view starts, 0 to 1.
    pub fraction: f64,
    /// How far through the whole book, 0 to 1.
    pub progress: f64,
    /// Paged books: 0 fits the width, -1 fits the page, -2 actual size
    /// (100%, or smaller to fit the view), otherwise a scale.
    #[serde(default)]
    pub zoom: f64,
}

impl Position {
    /// Clamps every field into its valid range; non-finite values become 0.
    pub fn sanitized(self) -> Self {
        let unit = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let zoom = if !self.zoom.is_finite() {
            0.0
        } else if self.zoom == -2.0 {
            -2.0
        } else if self.zoom < 0.0 {
            -1.0
        } else {
            self.zoom.min(16.0)
        };
        Self { index: self.index, fraction: unit(self.fraction), progress: unit(self.progress), zoom }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub title: String,
    pub depth: u32,
    /// PDF: (page index, ""). EPUB: (spine index, element ID). None for a
    /// heading that only groups the entries below it.
    pub target: Option<(u32, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpineItem {
    pub path: String,
    pub size: u64,
}

/// What the shell needs to show an open book.
#[derive(Debug, Clone)]
pub struct BookInfo {
    pub id: u64,
    pub format: Format,
    pub layout: Layout,
    /// Whether text can be searched and selected.
    pub searchable: bool,
    pub path: PathBuf,
    pub title: String,
    pub authors: String,
    /// Paged books: each page's size in points, rotation applied.
    pub pages: Vec<(f32, f32)>,
    /// Reflowable books: the reading order.
    pub spine: Vec<SpineItem>,
    pub toc: Vec<TocEntry>,
    pub position: Option<Position>,
    pub language: String,
    /// Pages progress right to left: the book's own direction (an EPUB's
    /// spine, a comic's ComicInfo.xml), unless the reader chose otherwise.
    pub right_to_left: bool,
    /// Paged books: two pages side by side, as the reader last chose for this book.
    pub two_pages: bool,
    /// Paged books: pages without text of their own can be read by OCR.
    pub ocr_available: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentBook {
    pub path: String,
    pub title: String,
    pub authors: String,
    /// None for a format this version of Folio does not know (written by a newer one).
    pub format: Option<Format>,
    /// "EPUB", "PDF" and so on.
    pub format_name: String,
    pub progress: f64,
    pub last_opened: i64,
    pub exists: bool,
}

/// `%LOCALAPPDATA%\Titania\Folio`, where the library, OCR readings and the log
/// live: Qt's `AppLocalDataLocation` for the app.
pub fn default_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Titania").join("Folio"))
}

/// `%LOCALAPPDATA%\folio`, where Jupiter Folio kept its library and settings.
pub fn jupiter_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("folio"))
}

/// The bundled Tesseract: a `tesseract` folder beside the program.
pub fn default_tesseract_path() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|dir| dir.join("tesseract"))
}

/// `pdfium.dll` beside the running program.
pub fn default_pdfium_path() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|dir| dir.join("pdfium.dll"))
}

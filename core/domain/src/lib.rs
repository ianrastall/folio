//! Folio's domain core.
//!
//! [`Core`] owns the open books, the library of recently opened books with
//! their saved positions ([`library`]), EPUB reading ([`epub`]) and PDF
//! rendering through PDFium ([`pdf`]). It has no dependency on any shell: the
//! C ABI facade in `core/ffi` and the CLI in `cli/` both use it directly.

pub mod epub;
pub mod fixtures;
pub mod library;
mod paths;
pub mod pdf;
mod reader;
mod text;

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use reader::{Bitmap, Core};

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Pdf,
    Epub,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Pdf => "PDF",
            Format::Epub => "EPUB",
        }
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
    /// PDF only: 0 fits the width, -1 fits the page, otherwise a scale.
    #[serde(default)]
    pub zoom: f64,
}

impl Position {
    /// Clamps every field into its valid range; non-finite values become 0.
    pub fn sanitized(self) -> Self {
        let unit = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let zoom = if !self.zoom.is_finite() {
            0.0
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
    pub path: PathBuf,
    pub title: String,
    pub authors: String,
    /// PDF: each page's size in points, rotation applied.
    pub pages: Vec<(f32, f32)>,
    /// EPUB: the reading order.
    pub spine: Vec<SpineItem>,
    pub toc: Vec<TocEntry>,
    pub position: Option<Position>,
    pub language: String,
    pub right_to_left: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentBook {
    pub path: String,
    pub title: String,
    pub authors: String,
    pub format: Format,
    pub progress: f64,
    pub last_opened: i64,
    pub exists: bool,
}

/// `%LOCALAPPDATA%\folio`, where the library and the shell's settings live.
pub fn default_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("folio"))
}

/// `pdfium.dll` beside the running program.
pub fn default_pdfium_path() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|dir| dir.join("pdfium.dll"))
}

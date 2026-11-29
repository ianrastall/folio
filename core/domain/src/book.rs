//! The two kinds of book Folio shows, whatever their file format.
//!
//! - A **reflowable** book is a reading order (spine) of XHTML documents and
//!   the files they refer to, as in EPUB. Other reflowable formats are turned
//!   into the same shape, so the shell's one reflowable view shows them all.
//! - A **paged** book has fixed pages of known sizes, drawn to bitmaps, as in
//!   PDF. Other page formats supply their own [`Pages`].

use std::sync::Arc;

use crate::{Result, SpineItem, TocEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Reflowable,
    Paged,
}

/// The files of a reflowable book, by path within the book.
pub trait Resources: Send + Sync {
    /// The file's media type and bytes.
    fn read(&self, path: &str) -> Result<(String, Vec<u8>)>;
}

/// The pages of a paged book.
pub trait Pages: Send + Sync {
    /// Draws a page to `width` × `height` BGRA pixels (premultiplied, opaque),
    /// rows top to bottom with no padding.
    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>>;
}

pub enum Content {
    Reflowable(Arc<dyn Resources>),
    Paged(Arc<dyn Pages>),
}

impl Content {
    pub fn layout(&self) -> Layout {
        match self {
            Content::Reflowable(_) => Layout::Reflowable,
            Content::Paged(_) => Layout::Paged,
        }
    }
}

/// What a format adapter produces from a file.
pub struct Loaded {
    pub title: String,
    pub authors: String,
    pub language: String,
    pub right_to_left: bool,
    /// Paged: each page's size in points, rotation applied.
    pub pages: Vec<(f32, f32)>,
    /// Reflowable: the reading order.
    pub spine: Vec<SpineItem>,
    pub toc: Vec<TocEntry>,
    pub content: Content,
}

//! The two kinds of book Folio shows, whatever their file format.
//!
//! - A **reflowable** book is a reading order (spine) of XHTML documents and
//!   the files they refer to, as in EPUB. Other reflowable formats are turned
//!   into the same shape, so the shell's one reflowable view shows them all.
//! - A **paged** book has fixed pages of known sizes, drawn to bitmaps, as in
//!   PDF. Other page formats supply their own [`Pages`].

use std::sync::Arc;

use crate::browse::{Fact, Inspection, Region};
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

    fn facts(&self) -> Vec<Fact> {
        Vec::new()
    }
}

/// A rectangle on a page as fractions of the page's width and height,
/// measured from its top-left corner as displayed (rotation applied), so it
/// holds at any zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// A point on a page, as fractions of its width and height from the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PagePoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
}

/// A line of a page's text and the size of its type in points (0 when not known).
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub size: f32,
    /// The size is estimated (from OCR word heights) rather than known.
    pub estimated: bool,
}

/// One match on a page: where it is, and the text around it.
#[derive(Debug, Clone, PartialEq)]
pub struct PageHit {
    /// One rectangle per line the match covers.
    pub rects: Vec<TextRect>,
    pub context: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub text: String,
    pub rects: Vec<TextRect>,
}

/// The pages of a paged book.
pub trait Pages: Send + Sync {
    /// Draws a page to `width` × `height` BGRA pixels (premultiplied, opaque),
    /// rows top to bottom with no padding.
    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>>;

    fn inspect(&self, page: u32, _file_size: Option<u64>) -> Result<Inspection> {
        Ok(Inspection {
            native_size: self.pixel_size(page).map(|(w, h)| (w as f32, h as f32)),
            ..Inspection::default()
        })
    }

    fn inspect_sample(&self, page: u32, file_size: Option<u64>) -> Result<Inspection> {
        self.inspect(page, file_size)
    }

    fn render_region(&self, page: u32, region: Region) -> Result<Vec<u8>> {
        // Fallback for a renderer that takes the whole page, within its bitmap budget.
        let (w, h) = region.full_size();
        let scale = (8192.0 / w).min(8192.0 / h).min((24_000_000.0 / (w * h)).sqrt()).min(1.0);
        let (w, h) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
        region.crop(&self.render(page, w, h)?, (w, h), true)
    }

    /// Whether the pages have text to search and select.
    fn searchable(&self) -> bool {
        false
    }

    /// A page's text in reading order, lines separated by line breaks.
    /// Formats without a text layer have none.
    fn text(&self, _page: u32) -> Result<String> {
        Ok(String::new())
    }

    /// A page's own size in pixels, for formats whose pages are pictures
    /// (comics, pictures, TIFF, DjVu); None when pages are drawn from
    /// outlines at any size (PDF, XPS).
    fn pixel_size(&self, _page: u32) -> Option<(u32, u32)> {
        None
    }

    /// Whether a page has text of its own (a scanned PDF page has none).
    fn page_has_text(&self, page: u32) -> Result<bool> {
        Ok(self.searchable() && !self.text(page)?.trim().is_empty())
    }

    /// A page's text as lines with their type size in points (0 when not
    /// known), for exporting. By default the lines of [`Pages::text`].
    fn lines(&self, page: u32) -> Result<Vec<TextLine>> {
        Ok(self
            .text(page)?
            .lines()
            .map(|text| TextLine { text: text.to_owned(), size: 0.0, estimated: false })
            .collect())
    }

    /// The matches for `query` on one page. Formats without a text layer find nothing.
    fn search(&self, _page: u32, _query: &str, _options: SearchOptions) -> Result<Vec<PageHit>> {
        Ok(Vec::new())
    }

    /// The text between two points on a page, in reading order, widened to
    /// whole words when `by_word` is set. Formats without a text layer select nothing.
    fn select(&self, _page: u32, _from: PagePoint, _to: PagePoint, _by_word: bool) -> Result<Selection> {
        Ok(Selection::default())
    }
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

impl Loaded {
    /// Whether the book's text can be searched and selected.
    pub fn searchable(&self) -> bool {
        match &self.content {
            Content::Paged(pages) => pages.searchable(),
            Content::Reflowable(_) => true,
        }
    }
}

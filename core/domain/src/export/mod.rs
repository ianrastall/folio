//! Exporting a book's text to Markdown, plain text or Word.
//!
//! Every book is first read into one [`Document`]: headings, paragraphs,
//! lists, quotes, tables, preformatted text and pictures, with bold, italic
//! and the other kinds of emphasis kept on runs of text. Reflowable books are
//! read from their (X)HTML documents in reading order ([`html`]); paged books
//! from the text of each page, with the Contents giving headings
//! ([`paged`]). A writer then turns the document into a file.
//!
//! Pictures go beside a Markdown file in a folder named after it
//! (`Book_files/`), inside a Word file, and are left out of plain text.

mod docx;
mod html;
mod markdown;
mod paged;
mod plain;

use std::path::Path;

use crate::book::{Pages, Resources, TextLine};
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Text,
    Word,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Markdown => "md",
            ExportFormat::Text => "txt",
            ExportFormat::Word => "docx",
        }
    }
}

/// How a run of text is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub underline: bool,
    pub superscript: bool,
    pub subscript: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text {
        text: String,
        style: Style,
        link: Option<String>,
    },
    Break,
    /// A picture: its index in [`Document::images`].
    Image(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Inline>),
    Paragraph(Vec<Inline>),
    /// A list item at a nesting depth (0 for the outermost list); `number`
    /// is set for numbered lists.
    ListItem {
        depth: u8,
        number: Option<u32>,
        content: Vec<Inline>,
    },
    Quote(Vec<Inline>),
    Preformatted(String),
    /// Rows of cells; the first row is the header when `header` is set.
    Table {
        rows: Vec<Vec<Vec<Inline>>>,
        header: bool,
    },
    Rule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// A file name for the picture, unique in the document.
    pub name: String,
    pub media_type: String,
    pub data: Vec<u8>,
    pub alt: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub title: String,
    pub authors: String,
    pub language: String,
    pub blocks: Vec<Block>,
    pub images: Vec<Image>,
}

impl Document {
    /// Whether the document has any text at all.
    pub fn has_text(&self) -> bool {
        self.blocks.iter().any(|b| match b {
            Block::Heading(_, c) | Block::Paragraph(c) | Block::Quote(c) | Block::ListItem { content: c, .. } => {
                c.iter().any(|i| matches!(i, Inline::Text { text, .. } if !text.trim().is_empty()))
            }
            Block::Preformatted(t) => !t.trim().is_empty(),
            Block::Table { rows, .. } => !rows.is_empty(),
            Block::Rule => false,
        })
    }
}

/// What is known about the book being exported.
pub struct Source<'a> {
    pub title: &'a str,
    pub authors: &'a str,
    pub language: &'a str,
    pub toc: &'a [TocEntry],
}

/// Reads a reflowable book's documents, in reading order, into one document.
pub fn read_reflowable(source: &Source, resources: &dyn Resources, spine: &[SpineItem]) -> Result<Document> {
    let mut document = metadata(source);
    let mut reader = html::Reader::new(&mut document);
    for item in spine {
        let (media_type, bytes) = resources.read(&item.path)?;
        if !(media_type.contains("html") || media_type.contains("xml")) {
            continue;
        }
        let declared = media_type
            .split(';')
            .find_map(|p| p.trim().strip_prefix("charset=").map(|c| c.trim_matches('"').to_owned()))
            .or_else(|| crate::formats::declared_encoding(&bytes));
        let markup = crate::formats::decode_markup(&bytes, declared.as_deref());
        reader.read(&markup, &item.path, resources);
    }
    Ok(document)
}

/// Reads a paged book's text into one document, page by page. `page_lines`
/// gives a page's lines with their type sizes.
pub fn read_paged(
    source: &Source,
    page_count: u32,
    mut page_lines: impl FnMut(u32) -> Result<Vec<TextLine>>,
) -> Result<Document> {
    let mut document = metadata(source);
    let mut pages = Vec::with_capacity(page_count as usize);
    for page in 0..page_count {
        pages.push(page_lines(page)?);
    }
    paged::read(&mut document, source.toc, pages);
    Ok(document)
}

/// A paged book's pages as the lines `read_paged` needs.
pub fn pages_lines(pages: &dyn Pages) -> impl FnMut(u32) -> Result<Vec<TextLine>> + '_ {
    move |page| pages.lines(page)
}

fn metadata(source: &Source) -> Document {
    Document {
        title: source.title.to_owned(),
        authors: source.authors.to_owned(),
        language: source.language.to_owned(),
        ..Document::default()
    }
}

/// Writes a document to `path` in `format`. A Markdown file's pictures go in
/// a folder beside it, named after it with `_files`.
pub fn write(document: &Document, format: ExportFormat, path: &Path) -> Result<()> {
    if !document.has_text() && document.images.is_empty() {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "This book has no text to export. Its pages are pictures without a text layer.",
        ));
    }
    let failed = |e: std::io::Error| Error::io("The export could not be written", &e);
    match format {
        ExportFormat::Markdown => {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "book".into());
            let folder_name = format!("{stem}_files");
            let text = markdown::write(document, &folder_name);
            if !document.images.is_empty() {
                let folder = path.with_file_name(&folder_name);
                std::fs::create_dir_all(&folder).map_err(failed)?;
                for image in &document.images {
                    std::fs::write(folder.join(&image.name), &image.data).map_err(failed)?;
                }
            }
            write_atomically(path, text.as_bytes()).map_err(failed)
        }
        ExportFormat::Text => write_atomically(path, plain::write(document).as_bytes()).map_err(failed),
        ExportFormat::Word => {
            let bytes = docx::write(document)?;
            write_atomically(path, &bytes).map_err(failed)
        }
    }
}

/// Writes through a temporary file beside the target, so a failed export
/// never leaves half a file in place of an earlier one.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".folio-tmp");
    let temporary = std::path::PathBuf::from(temporary);
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// The text of inline content, without emphasis, links shown as their text.
pub(crate) fn plain_text(content: &[Inline], images: &[Image]) -> String {
    let mut out = String::new();
    for inline in content {
        match inline {
            Inline::Text { text, .. } => out.push_str(text),
            Inline::Break => out.push('\n'),
            Inline::Image(i) => {
                if let Some(alt) = images.get(*i).map(|i| i.alt.trim()).filter(|a| !a.is_empty()) {
                    out.push_str(&format!("[{alt}]"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;

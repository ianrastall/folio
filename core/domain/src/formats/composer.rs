//! Assembles a converted document (DOCX, ODT, RTF) into a reflowable book.
//!
//! Adapters hand over blocks of XHTML in reading order, headings among
//! them, with footnotes, pictures and named anchors. The composer splits the
//! text into documents at the top heading level used (and between blocks
//! when a document grows long without headings), lists the headings in
//! Contents, puts each document's notes at its end, and points links to an
//! anchor at the document that holds it.

use std::collections::HashMap;
use std::sync::Arc;

use super::memory::{MemoryBook, escape, xhtml};
use crate::book::{Content, Loaded};
use crate::text::collapse_whitespace;
use crate::{SpineItem, TocEntry};

/// A document without headings is split between blocks past this size.
const MAX_DOCUMENT: usize = 256 * 1024;

struct Block {
    /// Level 1–6, title and id.
    heading: Option<(u32, String, String)>,
    html: String,
    notes: Vec<String>,
    ids: Vec<String>,
}

pub struct Composer {
    blocks: Vec<Block>,
    book: MemoryBook,
    images: usize,
    notes: usize,
    headings: usize,
    pending_notes: Vec<String>,
    pending_ids: Vec<String>,
    /// The CSS class on every document's body.
    class: &'static str,
}

impl Composer {
    pub fn new(class: &'static str) -> Self {
        Self {
            blocks: Vec::new(),
            book: MemoryBook::new(None),
            images: 0,
            notes: 0,
            headings: 0,
            pending_notes: Vec::new(),
            pending_ids: Vec::new(),
            class,
        }
    }

    /// Adds a picture and returns its path in the book, or `None` for a
    /// kind a browser cannot show (such as EMF or WMF).
    pub fn image(&mut self, name: &str, bytes: Vec<u8>) -> Option<String> {
        let media_type = image_type(name, &bytes)?;
        self.images += 1;
        let extension = media_type.rsplit('/').next().unwrap_or("bin").replace("svg+xml", "svg");
        let path = format!("images/{:04}.{extension}", self.images);
        self.book.add(&path, media_type, bytes);
        Some(path)
    }

    /// Registers a named anchor in the text that follows, and returns the id to put on it.
    pub fn anchor(&mut self, name: &str) -> String {
        let id = anchor_id(name);
        self.pending_ids.push(id.clone());
        id
    }

    /// Adds a footnote, given as XHTML blocks, and returns the reference to put in the text.
    pub fn note(&mut self, body: &str) -> String {
        self.notes += 1;
        let n = self.notes;
        self.pending_notes.push(format!(
            "<div class=\"note\" id=\"note-{n}\"><a class=\"noteback\" href=\"#ref-{n}\">{n}</a> {body}</div>"
        ));
        format!("<a class=\"noteref\" id=\"ref-{n}\" href=\"#note-{n}\"><sup>{n}</sup></a>")
    }

    /// A heading of level 1–6, given as inline XHTML.
    pub fn heading(&mut self, level: u32, inner: &str) {
        let level = level.clamp(1, 6);
        let title = collapse_whitespace(&strip_tags(inner));
        if title.is_empty() {
            return;
        }
        self.headings += 1;
        let id = format!("h{}", self.headings);
        let html = format!("<h{level} id=\"{id}\">{inner}</h{level}>\n");
        self.push(Some((level, title, id)), html);
    }

    /// Any other block of XHTML.
    pub fn block(&mut self, html: String) {
        self.push(None, html);
    }

    fn push(&mut self, heading: Option<(u32, String, String)>, html: String) {
        let mut ids = std::mem::take(&mut self.pending_ids);
        if let Some((_, _, id)) = &heading {
            ids.push(id.clone());
        }
        self.blocks.push(Block { heading, html, notes: std::mem::take(&mut self.pending_notes), ids });
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn finish(mut self, title: &str, authors: &str, language: &str) -> Loaded {
        // Anchors and notes after the last block still need a home.
        if !self.pending_ids.is_empty() || !self.pending_notes.is_empty() || self.blocks.is_empty() {
            self.push(None, String::new());
        }
        let levels: Vec<u32> = self.blocks.iter().filter_map(|b| b.heading.as_ref().map(|h| h.0)).collect();
        let top = levels.iter().copied().min();
        // Split at the highest level that occurs more than once: a lone
        // title heading above the chapters does not make one long document.
        let split = (1..=6).find(|l| levels.iter().filter(|h| *h == l).count() > 1).or(top);

        // Documents: start a new one at each heading of the split level, and between
        // blocks when one grows past the limit.
        let mut documents: Vec<Vec<Block>> = vec![Vec::new()];
        let mut size = 0;
        for block in self.blocks {
            let current = documents.last().expect("never empty");
            let at_top = block.heading.as_ref().is_some_and(|h| Some(h.0) == split);
            // Headings alone (a title above the first chapter) stay with what follows.
            let has_text = current.iter().any(|b| b.heading.is_none() && !b.html.trim().is_empty());
            if has_text && (at_top || size > MAX_DOCUMENT) {
                documents.push(Vec::new());
                size = 0;
            }
            size += block.html.len();
            documents.last_mut().expect("never empty").push(block);
        }

        let mut homes = HashMap::new();
        for (index, blocks) in documents.iter().enumerate() {
            for block in blocks {
                for id in &block.ids {
                    homes.entry(id.clone()).or_insert(index);
                }
            }
        }

        let mut toc = Vec::new();
        let mut spine = Vec::new();
        for (index, blocks) in documents.iter().enumerate() {
            let mut body = String::new();
            let mut notes = Vec::new();
            for block in blocks {
                if let Some((level, title, id)) = &block.heading {
                    toc.push(TocEntry {
                        title: title.clone(),
                        depth: level - top.unwrap_or(1),
                        target: Some((index as u32, id.clone())),
                    });
                }
                body.push_str(&block.html);
                notes.extend(block.notes.iter().cloned());
            }
            if !notes.is_empty() {
                body.push_str("<section class=\"notes\"><hr/>\n");
                for note in notes {
                    body.push_str(&note);
                    body.push('\n');
                }
                body.push_str("</section>\n");
            }
            let body = relink(&body, index, &homes);
            let path = document_path(index);
            let document = xhtml(title, language, self.class, &body);
            let size = document.len() as u64;
            self.book.add(&path, "application/xhtml+xml", document.into_bytes());
            spine.push(SpineItem { path, size });
        }

        Loaded {
            title: title.to_owned(),
            authors: authors.to_owned(),
            language: language.to_owned(),
            right_to_left: false,
            pages: Vec::new(),
            spine,
            toc,
            content: Content::Reflowable(Arc::new(self.book)),
        }
    }
}

fn document_path(index: usize) -> String {
    format!("{:04}.xhtml", index + 1)
}

/// Points `href="#id"` at the document that holds the anchor when that is another one.
fn relink(body: &str, index: usize, homes: &HashMap<String, usize>) -> String {
    const MARK: &str = "href=\"#";
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find(MARK) {
        out.push_str(&rest[..at + MARK.len() - 1]);
        rest = &rest[at + MARK.len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        let id = &rest[..end];
        match homes.get(id) {
            Some(&home) if home != index => out.push_str(&document_path(home)),
            _ => {}
        }
        out.push('#');
    }
    out.push_str(rest);
    out
}

/// An id usable in XHTML for a bookmark or anchor name.
pub fn anchor_id(name: &str) -> String {
    let id: String =
        name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    if id.starts_with(|c: char| c.is_alphabetic() || c == '_') { id } else { format!("_{id}") }
}

/// A link to a named anchor of the document.
pub fn internal_link(name: &str) -> String {
    format!("#{}", anchor_id(name))
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// The media type of a picture a browser can show, by its bytes and then its name.
pub fn image_type(name: &str, bytes: &[u8]) -> Option<&'static str> {
    let by_bytes = if bytes.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    };
    by_bytes.or_else(|| match name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "svg" => Some("image/svg+xml"),
        _ => None,
    })
}

/// Inline formatting of a run of text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Format {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub small_caps: bool,
}

impl Format {
    fn open(&self, out: &mut String) {
        if self.bold {
            out.push_str("<b>");
        }
        if self.italic {
            out.push_str("<i>");
        }
        if self.underline {
            out.push_str("<u>");
        }
        if self.strike {
            out.push_str("<s>");
        }
        if self.superscript {
            out.push_str("<sup>");
        } else if self.subscript {
            out.push_str("<sub>");
        }
        if self.small_caps {
            out.push_str("<span style=\"font-variant: small-caps\">");
        }
    }

    fn close(&self, out: &mut String) {
        if self.small_caps {
            out.push_str("</span>");
        }
        if self.superscript {
            out.push_str("</sup>");
        } else if self.subscript {
            out.push_str("</sub>");
        }
        if self.strike {
            out.push_str("</s>");
        }
        if self.underline {
            out.push_str("</u>");
        }
        if self.italic {
            out.push_str("</i>");
        }
        if self.bold {
            out.push_str("</b>");
        }
    }
}

/// Inline content built piece by piece, with runs of the same formatting
/// joined so the markup stays small.
#[derive(Default)]
pub struct Inline {
    html: String,
    current: Format,
    /// Text other than whitespace, or a picture, has been added.
    content: bool,
}

impl Inline {
    pub fn text(&mut self, format: Format, text: &str) {
        if text.is_empty() {
            return;
        }
        self.content |= !text.trim().is_empty();
        self.set(format);
        self.html.push_str(&escape(text));
    }

    /// Markup that is already XHTML (a link, picture or note reference), at `format`.
    pub fn markup(&mut self, format: Format, html: &str, is_content: bool) {
        self.content |= is_content;
        self.set(format);
        self.html.push_str(html);
    }

    fn set(&mut self, format: Format) {
        if format != self.current {
            self.current.close(&mut self.html);
            format.open(&mut self.html);
            self.current = format;
        }
    }

    pub fn has_content(&self) -> bool {
        self.content
    }

    pub fn finish(mut self) -> String {
        self.current.close(&mut self.html);
        self.html
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(loaded: &Loaded, path: &str) -> String {
        let Content::Reflowable(book) = &loaded.content else { panic!("reflowable") };
        String::from_utf8(book.read(path).unwrap().1).unwrap()
    }

    #[test]
    fn splits_at_top_headings_and_links_across_documents() {
        let mut c = Composer::new("doc");
        c.block("<p>Front matter <a href=\"#target\">see</a></p>".into());
        c.heading(2, "One");
        let reference = c.note("<p>A note.</p>");
        c.block(format!("<p>Text{reference}</p>"));
        c.heading(3, "One <i>point</i> one");
        c.heading(2, "Two");
        let id = c.anchor("target");
        c.block(format!("<p id=\"{id}\">Here</p>"));
        let loaded = c.finish("T", "A", "en");
        assert_eq!(loaded.spine.len(), 3);

        // A lone title heading does not hold the chapters in one document.
        let mut c = Composer::new("doc");
        c.heading(1, "Title");
        for chapter in ["One", "Two", "Three"] {
            c.heading(2, chapter);
            c.block(format!("<p>{chapter}</p>"));
        }
        let titled = c.finish("T", "", "");
        assert_eq!(titled.spine.len(), 3);
        assert_eq!(titled.toc.iter().map(|e| e.depth).collect::<Vec<_>>(), vec![0, 1, 1, 1]);
        let toc: Vec<_> = loaded.toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.clone().unwrap().0)).collect();
        assert_eq!(toc, vec![("One", 0, 1), ("One point one", 1, 1), ("Two", 0, 2)]);
        assert!(read(&loaded, "0001.xhtml").contains("href=\"0003.xhtml#target\""));
        let second = read(&loaded, "0002.xhtml");
        assert!(second.contains("href=\"#note-1\"") && second.contains("id=\"note-1\""), "{second}");
        assert!(second.contains("<h3 id=\"h2\">One <i>point</i> one</h3>"));
    }

    #[test]
    fn joins_runs_of_the_same_format() {
        let mut inline = Inline::default();
        let bold = Format { bold: true, ..Format::default() };
        inline.text(bold, "a");
        inline.text(bold, "b");
        inline.text(Format::default(), " & c");
        assert_eq!(inline.finish(), "<b>ab</b> &amp; c");
        assert_eq!(anchor_id("_Toc 12"), "_Toc_12");
        assert_eq!(anchor_id("3rd"), "_3rd");
    }
}

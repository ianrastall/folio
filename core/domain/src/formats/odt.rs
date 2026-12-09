//! OpenDocument text (ODT, OTT, and flat FODT) as reflowable books.
//!
//! `text:h` gives headings at their outline level; paragraphs, lists,
//! tables, pictures, links, bookmarks and notes are kept, with bold, italic,
//! underline, strike-through and raised or lowered text from the styles a
//! span or paragraph uses (and the styles those inherit from). A package
//! whose manifest marks content as encrypted is refused as
//! password-protected.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use base64::Engine;
use roxmltree::{Document, Node};
use zip::ZipArchive;

use super::composer::{Composer, Format, Inline, internal_link};
use super::docx::is_safe_url;
use super::memory::{decode, escape, xml_declared_encoding};
use crate::book::Loaded;
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result};

const MAX_PART: u64 = 256 * 1024 * 1024;

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

fn named(node: Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| named(*n, name))
}

#[derive(Default, Clone)]
struct Style {
    parent: Option<String>,
    /// Some(on) where the style sets the property.
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    position: Option<i8>,
    align: Option<&'static str>,
    /// Paragraph styles named Title or Subtitle.
    display_name: String,
}

#[derive(Default)]
struct Styles {
    styles: HashMap<String, Style>,
    /// List style name → per level, numbered.
    lists: HashMap<String, Vec<bool>>,
}

impl Styles {
    fn read(&mut self, document: &Document) {
        for style in document.descendants().filter(|n| named(*n, "style")) {
            let Some(name) = attr(style, "name") else { continue };
            let text = child(style, "text-properties");
            let paragraph = child(style, "paragraph-properties");
            let get = |key: &str| text.and_then(|t| attr(t, key));
            let entry = Style {
                parent: attr(style, "parent-style-name").map(str::to_owned),
                bold: get("font-weight").map(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600)),
                italic: get("font-style").map(|s| s == "italic" || s == "oblique"),
                underline: get("text-underline-style").map(|s| s != "none"),
                strike: get("text-line-through-style").map(|s| s != "none"),
                position: get("text-position").map(|p| {
                    let first = p.split_whitespace().next().unwrap_or("0");
                    if first == "super" || first.trim_end_matches('%').parse::<f32>().is_ok_and(|v| v > 0.0) {
                        1
                    } else if first == "sub" || first.trim_end_matches('%').parse::<f32>().is_ok_and(|v| v < 0.0) {
                        -1
                    } else {
                        0
                    }
                }),
                align: paragraph.and_then(|p| attr(p, "text-align")).and_then(|a| match a {
                    "center" => Some("center"),
                    "end" | "right" => Some("right"),
                    "justify" => Some("justify"),
                    _ => None,
                }),
                display_name: attr(style, "display-name").unwrap_or(name).to_ascii_lowercase(),
            };
            self.styles.insert(name.to_owned(), entry);
        }
        for list in document.descendants().filter(|n| named(*n, "list-style")) {
            let Some(name) = attr(list, "name") else { continue };
            let mut levels = vec![false; 10];
            for level in list.children().filter(Node::is_element) {
                let Some(n) = attr(level, "level").and_then(|l| l.parse::<usize>().ok()) else { continue };
                if (1..=10).contains(&n) {
                    levels[n - 1] = level.tag_name().name() == "list-level-style-number";
                }
            }
            self.lists.insert(name.to_owned(), levels);
        }
    }

    fn chain(&self, name: Option<&str>) -> Vec<&Style> {
        let mut chain = Vec::new();
        let mut next = name.map(str::to_owned);
        while let Some(name) = next.take() {
            let Some(style) = self.styles.get(&name) else { break };
            chain.push(style);
            if chain.len() > 16 {
                break;
            }
            next = style.parent.clone();
        }
        chain
    }

    /// `base` with what the style (and its parents) set.
    fn format(&self, name: Option<&str>, base: Format) -> Format {
        let mut format = base;
        for style in self.chain(name).into_iter().rev() {
            format.bold = style.bold.unwrap_or(format.bold);
            format.italic = style.italic.unwrap_or(format.italic);
            format.underline = style.underline.unwrap_or(format.underline);
            format.strike = style.strike.unwrap_or(format.strike);
            if let Some(position) = style.position {
                format.superscript = position > 0;
                format.subscript = position < 0;
            }
        }
        format
    }

    fn align(&self, name: Option<&str>) -> &'static str {
        match self.chain(name).iter().find_map(|s| s.align) {
            Some("center") => " style=\"text-align: center\"",
            Some("right") => " style=\"text-align: right\"",
            Some("justify") => " style=\"text-align: justify\"",
            _ => "",
        }
    }

    fn is(&self, name: Option<&str>, display: &str) -> bool {
        self.chain(name).iter().any(|s| s.display_name == display)
    }
}

/// Where pictures come from: the package, or (flat XML) inline data.
struct Source {
    zip: Option<ZipArchive<BufReader<File>>>,
}

impl Source {
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let zip = self.zip.as_mut()?;
        let name = name.trim_start_matches("./").trim_start_matches('/');
        let entry = zip.by_name(name).ok()?;
        let mut bytes = Vec::new();
        entry.take(MAX_PART).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    fn text(&mut self, name: &str) -> Option<String> {
        let bytes = self.read(name)?;
        let declared = xml_declared_encoding(&bytes);
        Some(decode(&bytes, declared.as_deref()))
    }
}

pub fn load(path: &Path) -> Result<Loaded> {
    let mut head = [0u8; 4];
    let file = File::open(path).map_err(|e| Error::io("The document could not be opened", &e))?;
    let _ = (&file).read(&mut head);
    let mut source = Source { zip: None };
    let (content, styles_text, meta) = if head == *b"PK\x03\x04" {
        let file = File::open(path).map_err(|e| Error::io("The document could not be opened", &e))?;
        let zip = ZipArchive::new(BufReader::new(file))
            .map_err(|e| damaged(format!("The document is not a valid OpenDocument package: {e}")))?;
        source.zip = Some(zip);
        if source.text("META-INF/manifest.xml").is_some_and(|m| m.contains("encryption-data")) {
            return Err(Error::new(
                ErrorKind::Password,
                "This document is protected with a password, which Folio cannot open. Open it in LibreOffice or Word.",
            ));
        }
        let content = source.text("content.xml").ok_or_else(|| damaged("The document has no content.xml."))?;
        (content, source.text("styles.xml"), source.text("meta.xml"))
    } else {
        // Flat XML (FODT): everything in one document.
        let bytes = std::fs::read(path).map_err(|e| Error::io("The document could not be opened", &e))?;
        if bytes.len() as u64 > MAX_PART {
            return Err(Error::new(ErrorKind::Unsupported, "Files larger than 256 MB cannot be opened."));
        }
        let declared = xml_declared_encoding(&bytes);
        (decode(&bytes, declared.as_deref()), None, None)
    };

    let document = Document::parse(&content).map_err(|e| damaged(format!("The document is not valid XML: {e}")))?;
    let mut styles = Styles::default();
    if let Some(text) = &styles_text
        && let Ok(styles_document) = Document::parse(text)
    {
        styles.read(&styles_document);
    }
    styles.read(&document);

    let meta_document = meta.as_deref().and_then(|m| Document::parse(m).ok());
    let meta_root = meta_document.as_ref().map(|d| d.root()).unwrap_or(document.root());
    let field = |name: &str| {
        meta_root
            .descendants()
            .find(|n| named(*n, "meta"))
            .and_then(|m| m.children().find(|n| named(*n, name)))
            .and_then(|n| n.text())
            .map(collapse_whitespace)
            .unwrap_or_default()
    };
    let mut title = field("title");
    let authors = Some(field("creator")).filter(|c| !c.is_empty()).unwrap_or_else(|| field("initial-creator"));
    let mut language = field("language");
    if language.is_empty() {
        language = styles_text.as_deref().and_then(default_language).unwrap_or_default();
    }

    let text = document
        .descendants()
        .find(|n| named(*n, "body"))
        .and_then(|b| child(b, "text"))
        .ok_or_else(|| damaged("The document has no text body (it may be a spreadsheet or presentation)."))?;
    let mut writer = Writer { source: &mut source, styles: &styles, composer: Composer::new("doc"), first_title: None };
    writer.blocks(text, None);
    if title.is_empty() {
        title = writer
            .first_title
            .take()
            .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    }
    if writer.composer.is_empty() {
        return Err(damaged("The document has no text."));
    }
    let composer = writer.composer;
    Ok(composer.finish(&title, &authors, &language))
}

struct Writer<'s> {
    source: &'s mut Source,
    styles: &'s Styles,
    composer: Composer,
    first_title: Option<String>,
}

impl Writer<'_> {
    fn blocks(&mut self, container: Node, list_style: Option<&str>) {
        for node in container.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "h" => {
                    let level = attr(node, "outline-level").and_then(|l| l.parse::<u32>().ok()).unwrap_or(1);
                    let (inner, has) = self.paragraph_inline(node);
                    if has {
                        self.composer.heading(level, &inner);
                    }
                }
                "p" => {
                    let style = attr(node, "style-name");
                    let (inner, has) = self.paragraph_inline(node);
                    if !has {
                        continue;
                    }
                    if self.styles.is(style, "title") {
                        if self.first_title.is_none() {
                            self.first_title = Some(collapse_whitespace(&plain(node)));
                        }
                        self.composer.block(format!("<h1 class=\"title\">{inner}</h1>\n"));
                    } else if self.styles.is(style, "subtitle") {
                        self.composer.block(format!("<p class=\"subtitle\">{inner}</p>\n"));
                    } else {
                        self.composer.block(format!("<p{}>{inner}</p>\n", self.styles.align(style)));
                    }
                }
                "list" => {
                    let style = attr(node, "style-name").or(list_style);
                    let html = self.list(node, style, 0);
                    self.composer.block(html);
                }
                "table" => {
                    let html = self.table(node);
                    self.composer.block(html);
                }
                "section" | "index-body" | "table-of-content" | "alphabetical-index" | "illustration-index"
                | "bibliography" | "user-index" | "object-index" | "table-index" | "index-title" => {
                    self.blocks(node, list_style)
                }
                "bookmark" | "bookmark-start" => {
                    if let Some(name) = attr(node, "name") {
                        self.composer.anchor(name);
                    }
                }
                _ => {}
            }
        }
    }

    /// Blocks inside a list item, table cell or note, as XHTML.
    fn nested(&mut self, container: Node, list_style: Option<&str>, depth: usize) -> String {
        let mut out = String::new();
        for node in container.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "p" | "h" => {
                    let style = attr(node, "style-name");
                    let (inner, has) = self.paragraph_inline(node);
                    if has {
                        out.push_str(&format!("<p{}>{inner}</p>", self.styles.align(style)));
                    }
                }
                "list" => {
                    let style = attr(node, "style-name").or(list_style);
                    out.push_str(&self.list(node, style, depth));
                }
                "table" => out.push_str(&self.table(node)),
                "section" => out.push_str(&self.nested(node, list_style, depth)),
                _ => {}
            }
        }
        out
    }

    fn list(&mut self, list: Node, style: Option<&str>, depth: usize) -> String {
        let ordered = style.and_then(|s| self.styles.lists.get(s)).and_then(|l| l.get(depth)).copied().unwrap_or(false);
        let tag = if ordered { "ol" } else { "ul" };
        let mut html = format!("<{tag}>");
        for item in list.children().filter(|n| named(*n, "list-item") || named(*n, "list-header")) {
            let inner = self.nested(item, style, depth + 1);
            // A paragraph alone in an item needs no paragraph margins.
            let inner = match inner.strip_prefix("<p>").and_then(|i| i.strip_suffix("</p>")) {
                Some(single) if !single.contains("<p") => single.to_owned(),
                _ => inner,
            };
            // An item holding only a nested list shows no marker of its own.
            let class = if inner.starts_with("<ul") || inner.starts_with("<ol") { " class=\"nested\"" } else { "" };
            html.push_str(&format!("<li{class}>{inner}</li>"));
        }
        html.push_str(&format!("</{tag}>\n"));
        html
    }

    fn table(&mut self, table: Node) -> String {
        let mut html = String::from("<table>\n");
        let mut rows = Vec::new();
        collect_rows(table, &mut rows);
        for row in rows {
            html.push_str("<tr>");
            for cell in row.children().filter(|n| named(*n, "table-cell")) {
                let span = attr(cell, "number-columns-spanned")
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&s| s > 1)
                    .map(|s| format!(" colspan=\"{s}\""))
                    .unwrap_or_default();
                let content = self.nested(cell, None, 0);
                html.push_str(&format!("<td{span}>{content}</td>"));
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</table>\n");
        html
    }

    fn paragraph_inline(&mut self, paragraph: Node) -> (String, bool) {
        let base = self.styles.format(attr(paragraph, "style-name"), Format::default());
        let mut inline = Inline::default();
        self.inline(paragraph, base, &mut inline);
        let has = inline.has_content();
        (inline.finish(), has)
    }

    fn inline(&mut self, container: Node, format: Format, inline: &mut Inline) {
        for node in container.children() {
            if node.is_text() {
                // Runs of spaces are written as text:s; plain whitespace collapses to one space.
                let raw = node.text().unwrap_or_default();
                let words = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                let text = if words.is_empty() {
                    if raw.is_empty() { String::new() } else { " ".to_owned() }
                } else {
                    let lead = if raw.starts_with(char::is_whitespace) { " " } else { "" };
                    let trail = if raw.ends_with(char::is_whitespace) { " " } else { "" };
                    format!("{lead}{words}{trail}")
                };
                inline.text(format, &text);
                continue;
            }
            if !node.is_element() {
                continue;
            }
            match node.tag_name().name() {
                "span" => {
                    let format = self.styles.format(attr(node, "style-name"), format);
                    self.inline(node, format, inline);
                }
                "a" => {
                    let href = attr(node, "href").and_then(|h| {
                        if let Some(name) = h.strip_prefix('#') {
                            Some(internal_link(name))
                        } else {
                            is_safe_url(h).then(|| h.to_owned())
                        }
                    });
                    let mut inner = Inline::default();
                    self.inline(node, format, &mut inner);
                    let has = inner.has_content();
                    let inner = inner.finish();
                    match href {
                        Some(href) => {
                            inline.markup(Format::default(), &format!("<a href=\"{}\">{inner}</a>", escape(&href)), has)
                        }
                        None => inline.markup(Format::default(), &inner, has),
                    }
                }
                "s" => {
                    let count = attr(node, "c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(100);
                    inline.text(format, &"\u{a0}".repeat(count));
                }
                "tab" => inline.text(format, "\u{2003}"),
                "line-break" => inline.markup(format, "<br/>", false),
                "bookmark" | "bookmark-start" => {
                    if let Some(name) = attr(node, "name") {
                        let id = self.composer.anchor(name);
                        inline.markup(format, &format!("<span id=\"{id}\"></span>"), false);
                    }
                }
                "note" => {
                    if let Some(body) = child(node, "note-body") {
                        let html = self.nested(body, None, 0);
                        let reference = self.composer.note(&html);
                        inline.markup(Format::default(), &reference, true);
                    }
                }
                "frame" => self.frame(node, format, inline),
                // Annotations, tracked changes and change marks are not text.
                "annotation" | "annotation-end" | "change" | "change-start" | "change-end" | "soft-page-break" => {}
                // Fields, ruby, metadata spans and the like: their text.
                _ => self.inline(node, format, inline),
            }
        }
    }

    fn frame(&mut self, frame: Node, format: Format, inline: &mut Inline) {
        if let Some(image) = frame.children().find(|n| named(*n, "image")) {
            let bytes = match attr(image, "href") {
                Some(href) if !href.contains(':') => self.source.read(href),
                _ => child(image, "binary-data").and_then(|b| {
                    let data: String = b.text().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).collect();
                    base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).ok()
                }),
            };
            let name = attr(image, "href").unwrap_or("image");
            if let Some(path) = bytes.and_then(|b| self.composer.image(name, b)) {
                let width = attr(frame, "width")
                    .and_then(css_px)
                    .map(|w| format!(" style=\"width: {w}px\""))
                    .unwrap_or_default();
                let alt = child(frame, "desc").or_else(|| child(frame, "title")).map(plain).unwrap_or_default();
                inline.markup(
                    format,
                    &format!("<img src=\"{}\" alt=\"{}\"{width}/>", escape(&path), escape(&alt)),
                    true,
                );
                return;
            }
        }
        if let Some(text_box) = child(frame, "text-box") {
            let html = self.nested(text_box, None, 0);
            if !html.is_empty() {
                inline.markup(Format::default(), &format!("<span class=\"textbox\">{html}</span>"), true);
            }
        }
    }
}

/// The language of the default paragraph style, such as "en-US".
fn default_language(styles: &str) -> Option<String> {
    let document = Document::parse(styles).ok()?;
    let properties = document
        .descendants()
        .filter(|n| named(*n, "default-style") && attr(*n, "family") == Some("paragraph"))
        .find_map(|n| child(n, "text-properties"))?;
    let language = attr(properties, "language").filter(|l| *l != "zxx" && *l != "none")?;
    Some(match attr(properties, "country").filter(|c| *c != "none") {
        Some(country) => format!("{language}-{country}"),
        None => language.to_owned(),
    })
}

fn collect_rows<'a, 'i>(node: Node<'a, 'i>, rows: &mut Vec<Node<'a, 'i>>) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "table-row" => rows.push(child),
            "table-header-rows" | "table-rows" | "table-row-group" => collect_rows(child, rows),
            _ => {}
        }
    }
}

/// A length such as "6.5in", "16.51cm", "120mm" or "300pt" in CSS pixels.
fn css_px(length: &str) -> Option<u32> {
    let length = length.trim();
    let split = length.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = length.split_at(split);
    let number: f32 = number.parse().ok()?;
    let px = match unit {
        "in" => number * 96.0,
        "cm" => number * 96.0 / 2.54,
        "mm" => number * 96.0 / 25.4,
        "pt" => number * 96.0 / 72.0,
        "pc" => number * 16.0,
        "px" => number,
        _ => return None,
    };
    (px >= 1.0).then_some(px.round() as u32)
}

fn plain(node: Node) -> String {
    node.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Content;

    #[test]
    fn reads_an_opendocument_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.odt");
        crate::fixtures::write_odt(&path).unwrap();
        let book = load(&path).unwrap();
        assert_eq!((book.title.as_str(), book.authors.as_str()), ("A Folio OpenDocument Sample", "Folio"));
        let toc: Vec<_> = book.toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.as_ref().unwrap().0)).collect();
        assert_eq!(toc, vec![("Opening", 0, 0), ("A detail", 1, 0), ("Closing", 0, 1)]);
        let Content::Reflowable(files) = &book.content else { panic!("reflowable") };
        let read = |p: &str| String::from_utf8(files.read(p).unwrap().1).unwrap();
        let first = read("0001.xhtml");
        assert!(first.contains("Some <b>bold</b> and <i>italic</i> text,\u{a0}\u{a0}spaced"), "{first}");
        assert!(first.contains("<ul><li>First point</li><li>Second point</li></ul>"), "{first}");
        assert!(first.contains("<ol><li>Step</li></ol>"), "{first}");
        assert!(first.contains("<td colspan=\"2\"><p>Wide</p></td>"), "{first}");
        assert!(first.contains("<img src=\"images/0001.png\" alt=\"A dot\" style=\"width: 96px\"/>"), "{first}");
        assert!(first.contains("<a href=\"https://example.com/\">a link</a>"), "{first}");
        assert!(first.contains("href=\"0002.xhtml#End\""), "{first}");
        assert!(first.contains("id=\"note-1\"") && first.contains("A footnote."), "{first}");
        assert!(first.contains("<p style=\"text-align: center\">Centred</p>"), "{first}");
        assert!(read("0002.xhtml").contains("<span id=\"End\"></span>"));
    }

    #[test]
    fn refuses_a_password_protected_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.odt");
        crate::fixtures::write_locked_odt(&path).unwrap();
        assert_eq!(load(&path).err().map(|e| e.kind), Some(ErrorKind::Password));
    }

    #[test]
    fn converts_lengths() {
        assert_eq!(css_px("1in"), Some(96));
        assert_eq!(css_px("2.54cm"), Some(96));
        assert_eq!(css_px("72pt"), Some(96));
        assert_eq!(css_px("auto"), None);
    }
}

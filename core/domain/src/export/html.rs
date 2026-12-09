//! (X)HTML documents to [`Block`]s. The reader is forgiving, as browsers
//! are: tags need not be closed or nested properly, unknown elements are
//! read for their text, and a block element anywhere ends the paragraph
//! before it. Scripts, styles, templates and the head are left out.

use std::collections::HashMap;

use base64::Engine as _;

use super::{Block, Document, Image, Inline, Style};
use crate::book::Resources;
use crate::textsearch::decode_entities;

/// The most pictures one export takes; past it pictures are left out.
const MAX_IMAGES: usize = 5000;
/// The largest picture taken.
const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Paragraph,
    Heading(u8),
    ListItem,
}

struct List {
    ordered: bool,
    next: u32,
}

struct Table {
    rows: Vec<Vec<Vec<Inline>>>,
    header: bool,
    in_row: bool,
}

pub(super) struct Reader<'d> {
    document: &'d mut Document,
    /// Pictures already taken, by their path in the book.
    seen: HashMap<String, usize>,
}

impl<'d> Reader<'d> {
    pub(super) fn new(document: &'d mut Document) -> Self {
        Self { document, seen: HashMap::new() }
    }

    /// Reads one document of the book. `base` is its path in the book, for
    /// resolving the pictures it refers to.
    pub(super) fn read(&mut self, markup: &str, base: &str, resources: &dyn Resources) {
        let mut state = State {
            buffer: Vec::new(),
            kind: Kind::Paragraph,
            quote: 0,
            bold: 0,
            italic: 0,
            code: 0,
            strike: 0,
            underline: 0,
            superscript: 0,
            subscript: 0,
            pre: 0,
            pre_text: String::new(),
            links: Vec::new(),
            lists: Vec::new(),
            item_number: None,
            item_depth: 0,
            tables: Vec::new(),
            space: true,
        };
        let has_body = markup.contains("<body") || markup.contains("<BODY");
        let mut in_body = !has_body;
        let mut rest = markup;
        while let Some(lt) = rest.find('<') {
            if in_body {
                state.text(&decode_entities(&rest[..lt]));
            }
            rest = &rest[lt..];
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.find("-->").map_or("", |end| &after[end + 3..]);
                continue;
            }
            if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after.find("]]>").unwrap_or(after.len());
                if in_body {
                    state.text(&after[..end]);
                }
                rest = after.get(end + 3..).unwrap_or("");
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
                continue;
            }
            let Some(tag) = Tag::parse(rest) else {
                if in_body {
                    state.text("<");
                }
                rest = &rest[1..];
                continue;
            };
            let source = &rest[..tag.length];
            rest = &rest[tag.length..];
            match (tag.name.as_str(), tag.closing) {
                ("body", false) => {
                    in_body = true;
                    continue;
                }
                ("body", true) => {
                    in_body = false;
                    continue;
                }
                ("script" | "style" | "template" | "head" | "title", false) if !tag.self_closing => {
                    rest = skip_element(rest, &tag.name);
                    continue;
                }
                _ => {}
            }
            if !in_body {
                continue;
            }
            if tag.closing {
                state.close(&tag.name, self.document);
            } else {
                let attributes = attributes(source);
                if tag.name == "img" || tag.name == "image" {
                    let src = attributes
                        .get("src")
                        .or_else(|| attributes.get("href"))
                        .or_else(|| attributes.get("xlink:href"))
                        .cloned()
                        .unwrap_or_default();
                    let alt = attributes.get("alt").cloned().unwrap_or_default();
                    if let Some(index) = self.image(&src, &alt, base, resources) {
                        state.buffer.push(Inline::Image(index));
                        state.space = false;
                    }
                    continue;
                }
                state.open(&tag.name, &attributes, tag.self_closing, self.document);
            }
        }
        if in_body {
            state.text(&decode_entities(rest));
        }
        while !state.tables.is_empty() {
            state.close("table", self.document);
        }
        state.flush(self.document);
    }

    /// Takes a picture into the document once, by its resolved path.
    fn image(&mut self, src: &str, alt: &str, base: &str, resources: &dyn Resources) -> Option<usize> {
        let src = src.trim();
        if src.is_empty() || self.document.images.len() >= MAX_IMAGES {
            return None;
        }
        let (key, media_type, data) = if let Some(data) = src.strip_prefix("data:") {
            let (header, payload) = data.split_once(',')?;
            if !header.ends_with(";base64") {
                return None;
            }
            let bytes = base64::engine::general_purpose::STANDARD.decode(payload.trim()).ok()?;
            (src.to_owned(), header.trim_end_matches(";base64").to_owned(), bytes)
        } else {
            if src.contains("://") {
                return None;
            }
            let path = resolve(base, src)?;
            if let Some(&index) = self.seen.get(&path) {
                return Some(index);
            }
            let (media_type, bytes) = resources.read(&path).ok()?;
            (path, media_type, bytes)
        };
        if data.len() > MAX_IMAGE_BYTES || !media_type.starts_with("image/") {
            return None;
        }
        let extension = match media_type.split(';').next().unwrap_or_default().trim() {
            "image/jpeg" => "jpg",
            "image/png" => "png",
            "image/gif" => "gif",
            "image/webp" => "webp",
            "image/bmp" => "bmp",
            "image/svg+xml" => "svg",
            "image/tiff" => "tif",
            _ => "bin",
        };
        let index = self.document.images.len();
        self.document.images.push(Image {
            name: format!("image{:04}.{extension}", index + 1),
            media_type,
            data,
            alt: crate::text::collapse_whitespace(alt),
        });
        self.seen.insert(key, index);
        Some(index)
    }
}

struct State {
    buffer: Vec<Inline>,
    kind: Kind,
    quote: u32,
    bold: u32,
    italic: u32,
    code: u32,
    strike: u32,
    underline: u32,
    superscript: u32,
    subscript: u32,
    pre: u32,
    pre_text: String,
    links: Vec<Option<String>>,
    lists: Vec<List>,
    item_number: Option<u32>,
    item_depth: u8,
    tables: Vec<Table>,
    /// The last character added was white space (or nothing has been added).
    space: bool,
}

impl State {
    fn style(&self) -> Style {
        Style {
            bold: self.bold > 0,
            italic: self.italic > 0,
            code: self.code > 0,
            strike: self.strike > 0,
            underline: self.underline > 0,
            superscript: self.superscript > 0,
            subscript: self.subscript > 0,
        }
    }

    fn text(&mut self, text: &str) {
        if self.pre > 0 {
            self.pre_text.push_str(text);
            return;
        }
        let mut collapsed = String::with_capacity(text.len());
        for c in text.chars() {
            if c == '\u{ad}' {
                continue;
            }
            if c.is_whitespace() && c != '\u{a0}' {
                if !self.space {
                    collapsed.push(' ');
                    self.space = true;
                }
            } else {
                collapsed.push(c);
                self.space = false;
            }
        }
        if collapsed.is_empty() {
            return;
        }
        let style = self.style();
        let link = self.links.iter().rev().find_map(Clone::clone);
        if let Some(Inline::Text { text, style: s, link: l }) = self.buffer.last_mut()
            && *s == style
            && *l == link
        {
            text.push_str(&collapsed);
            return;
        }
        self.buffer.push(Inline::Text { text: collapsed, style, link });
    }

    /// Ends the block being gathered and starts one of `kind`.
    fn flush(&mut self, document: &mut Document) {
        let content = trim(std::mem::take(&mut self.buffer));
        self.space = true;
        if content.is_empty() {
            return;
        }
        if let Some(table) = self.tables.last_mut() {
            // Inside a table, text belongs to the open cell.
            if table.in_row
                && let Some(cell) = table.rows.last_mut().and_then(|r| r.last_mut())
            {
                if !cell.is_empty() {
                    cell.push(Inline::Break);
                }
                cell.extend(content);
            }
            return;
        }
        let block = match self.kind {
            Kind::Heading(level) => Block::Heading(level, content),
            Kind::ListItem => Block::ListItem { depth: self.item_depth, number: self.item_number, content },
            Kind::Paragraph if self.quote > 0 => Block::Quote(content),
            Kind::Paragraph => Block::Paragraph(content),
        };
        document.blocks.push(block);
        // Text after the first block of an item continues it as a paragraph.
        if self.kind == Kind::ListItem {
            self.kind = Kind::Paragraph;
        }
    }

    fn open(&mut self, name: &str, attributes: &HashMap<String, String>, self_closing: bool, document: &mut Document) {
        match name {
            "b" | "strong" => self.bold += 1,
            "i" | "em" | "cite" | "var" | "dfn" => self.italic += 1,
            "code" | "kbd" | "samp" | "tt" => self.code += 1,
            "s" | "strike" | "del" => self.strike += 1,
            "u" | "ins" => self.underline += 1,
            "sup" => self.superscript += 1,
            "sub" => self.subscript += 1,
            "a" if !self_closing => {
                let href = attributes.get("href").map(|h| h.trim().to_owned());
                let external = href.filter(|h| {
                    let lower = h.to_ascii_lowercase();
                    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
                });
                self.links.push(external);
            }
            "br" => {
                if self.pre > 0 {
                    self.pre_text.push('\n');
                } else if !self.buffer.is_empty() {
                    self.buffer.push(Inline::Break);
                    self.space = true;
                }
            }
            "hr" => {
                self.flush(document);
                if self.tables.is_empty() {
                    document.blocks.push(Block::Rule);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(document);
                self.kind = Kind::Heading(name.as_bytes()[1] - b'0');
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "aside" | "nav" | "figure" | "figcaption"
            | "dt" | "dd" | "dl" | "address" | "center" | "main" | "caption" | "poem" | "stanza" | "epigraph" => {
                self.flush(document);
                if !matches!(self.kind, Kind::ListItem) {
                    self.kind = Kind::Paragraph;
                }
            }
            "blockquote" => {
                self.flush(document);
                self.quote += 1;
                self.kind = Kind::Paragraph;
            }
            "pre" => {
                self.flush(document);
                self.pre += 1;
            }
            "ul" | "ol" if !self_closing => {
                self.flush(document);
                let start = attributes.get("start").and_then(|s| s.trim().parse().ok()).unwrap_or(1);
                self.lists.push(List { ordered: name == "ol", next: start });
            }
            "li" => {
                self.flush(document);
                self.kind = Kind::ListItem;
                self.item_depth = u8::try_from(self.lists.len().saturating_sub(1)).unwrap_or(u8::MAX);
                self.item_number = match self.lists.last_mut() {
                    Some(list) if list.ordered => {
                        let value = attributes.get("value").and_then(|v| v.trim().parse().ok()).unwrap_or(list.next);
                        list.next = value + 1;
                        Some(value)
                    }
                    _ => None,
                };
            }
            "table" if !self_closing => {
                self.flush(document);
                self.tables.push(Table { rows: Vec::new(), header: false, in_row: false });
            }
            "tr" => {
                self.flush(document);
                if let Some(table) = self.tables.last_mut() {
                    table.rows.push(Vec::new());
                    table.in_row = true;
                }
            }
            "td" | "th" => {
                self.flush(document);
                if let Some(table) = self.tables.last_mut() {
                    if !table.in_row {
                        table.rows.push(Vec::new());
                        table.in_row = true;
                    }
                    if name == "th" && table.rows.len() == 1 {
                        table.header = true;
                    }
                    if let Some(row) = table.rows.last_mut() {
                        row.push(Vec::new());
                    }
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, name: &str, document: &mut Document) {
        let less = |n: &mut u32| *n = n.saturating_sub(1);
        match name {
            "b" | "strong" => less(&mut self.bold),
            "i" | "em" | "cite" | "var" | "dfn" => less(&mut self.italic),
            "code" | "kbd" | "samp" | "tt" => less(&mut self.code),
            "s" | "strike" | "del" => less(&mut self.strike),
            "u" | "ins" => less(&mut self.underline),
            "sup" => less(&mut self.superscript),
            "sub" => less(&mut self.subscript),
            "a" => {
                self.links.pop();
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(document);
                self.kind = Kind::Paragraph;
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "aside" | "nav" | "figure" | "figcaption"
            | "dt" | "dd" | "dl" | "address" | "center" | "main" | "caption" | "poem" | "stanza" | "epigraph" => {
                self.flush(document);
            }
            "blockquote" => {
                self.flush(document);
                less(&mut self.quote);
            }
            "pre" => {
                if self.pre > 0 {
                    self.pre -= 1;
                    if self.pre == 0 {
                        let text = std::mem::take(&mut self.pre_text);
                        let text = text.trim_matches('\n').trim_end().to_owned();
                        if !text.is_empty() {
                            if let Some(table) = self.tables.last_mut() {
                                if let Some(cell) = table.rows.last_mut().and_then(|r| r.last_mut()) {
                                    cell.push(Inline::Text { text, style: Style::default(), link: None });
                                }
                            } else {
                                document.blocks.push(Block::Preformatted(text));
                            }
                        }
                    }
                }
            }
            "li" => {
                self.flush(document);
                self.kind = Kind::Paragraph;
            }
            "ul" | "ol" => {
                self.flush(document);
                self.lists.pop();
                self.kind = Kind::Paragraph;
            }
            "td" | "th" => self.flush(document),
            "tr" => {
                self.flush(document);
                if let Some(table) = self.tables.last_mut() {
                    table.in_row = false;
                }
            }
            "table" => {
                self.flush(document);
                if let Some(table) = self.tables.pop() {
                    let rows: Vec<Vec<Vec<Inline>>> = table.rows.into_iter().filter(|r| !r.is_empty()).collect();
                    if rows.is_empty() {
                        return;
                    }
                    if let Some(outer) = self.tables.last_mut() {
                        // A table inside a cell: its text joins the cell.
                        if let Some(cell) = outer.rows.last_mut().and_then(|r| r.last_mut()) {
                            for row in rows {
                                for c in row {
                                    if !cell.is_empty() {
                                        cell.push(Inline::Break);
                                    }
                                    cell.extend(c);
                                }
                            }
                        }
                    } else {
                        document.blocks.push(Block::Table { rows, header: table.header });
                    }
                }
            }
            _ => {}
        }
    }
}

/// Content without white space at its ends, or line breaks at its ends.
fn trim(mut content: Vec<Inline>) -> Vec<Inline> {
    while matches!(content.last(), Some(Inline::Break)) {
        content.pop();
    }
    while matches!(content.first(), Some(Inline::Break)) {
        content.remove(0);
    }
    if let Some(Inline::Text { text, .. }) = content.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Inline::Text { text, .. }) = content.last_mut() {
        *text = text.trim_end().to_owned();
    }
    content.retain(|i| !matches!(i, Inline::Text { text, .. } if text.is_empty()));
    let has_content = content.iter().any(|i| match i {
        Inline::Text { text, .. } => !text.trim().is_empty(),
        Inline::Image(_) => true,
        Inline::Break => false,
    });
    if has_content { content } else { Vec::new() }
}

struct Tag {
    name: String,
    closing: bool,
    self_closing: bool,
    length: usize,
}

impl Tag {
    /// A tag at the start of `text`, or None when the "<" starts no tag.
    fn parse(text: &str) -> Option<Tag> {
        let bytes = text.as_bytes();
        let mut i = 1;
        let closing = bytes.get(1) == Some(&b'/');
        if closing {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b':' | b'_' | b'.')) {
            i += 1;
        }
        if i == start || !bytes[start].is_ascii_alphabetic() {
            return None;
        }
        let qualified = text[start..i].to_ascii_lowercase();
        let name = qualified.rsplit(':').next().unwrap_or_default().to_owned();
        let mut quote = None;
        while i < bytes.len() {
            match (quote, bytes[i]) {
                (None, b'"' | b'\'') => quote = Some(bytes[i]),
                (Some(q), b) if b == q => quote = None,
                (None, b'>') => {
                    let self_closing = bytes[i - 1] == b'/';
                    return Some(Tag { name, closing, self_closing, length: i + 1 });
                }
                _ => {}
            }
            i += 1;
        }
        Some(Tag { name, closing, self_closing: false, length: bytes.len() })
    }
}

/// A tag's attributes, names in lower case, values decoded.
fn attributes(tag: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let inner = tag.trim_start_matches('<').trim_end_matches('>').trim_end_matches('/');
    let mut chars = inner.char_indices().peekable();
    // Past the tag name.
    while let Some(&(_, c)) = chars.peek() {
        if c.is_whitespace() {
            break;
        }
        chars.next();
    }
    loop {
        while chars.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
            chars.next();
        }
        let Some(&(start, _)) = chars.peek() else { break };
        let mut end = start;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_whitespace() || c == '=' {
                break;
            }
            end = i + c.len_utf8();
            chars.next();
        }
        let name = inner[start..end].to_ascii_lowercase();
        while chars.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
            chars.next();
        }
        let mut value = String::new();
        if chars.peek().is_some_and(|&(_, c)| c == '=') {
            chars.next();
            while chars.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
                chars.next();
            }
            match chars.peek().copied() {
                Some((_, q @ ('"' | '\''))) => {
                    chars.next();
                    for (_, c) in chars.by_ref() {
                        if c == q {
                            break;
                        }
                        value.push(c);
                    }
                }
                _ => {
                    while let Some(&(_, c)) = chars.peek() {
                        if c.is_whitespace() {
                            break;
                        }
                        value.push(c);
                        chars.next();
                    }
                }
            }
        }
        if name.is_empty() {
            chars.next();
            continue;
        }
        out.entry(name).or_insert_with(|| decode_entities(&value).into_owned());
    }
    out
}

/// After an opening tag: the markup after its closing tag.
fn skip_element<'a>(rest: &'a str, name: &str) -> &'a str {
    let mut search = rest;
    loop {
        let Some(at) = search.find("</") else { return "" };
        let candidate = &search[at + 2..];
        let local = candidate.get(..name.len()).map(str::to_ascii_lowercase);
        let after_name = candidate.as_bytes().get(name.len()).copied();
        if local.as_deref() == Some(name) && after_name.is_none_or(|b| !b.is_ascii_alphanumeric()) {
            return candidate.find('>').map_or("", |end| &candidate[end + 1..]);
        }
        search = candidate;
    }
}

/// A reference from the document at `base` resolved to a path in the book:
/// query and fragment dropped, percent escapes decoded, `.` and `..` applied.
/// None when it would leave the book.
fn resolve(base: &str, reference: &str) -> Option<String> {
    let reference = reference.split(['#', '?']).next().unwrap_or_default();
    if reference.is_empty() {
        return None;
    }
    let reference = percent_decode(reference);
    let mut parts: Vec<&str> = if reference.starts_with('/') {
        Vec::new()
    } else {
        let mut parts: Vec<&str> = base.split('/').collect();
        parts.pop();
        parts
    };
    for part in reference.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(value) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_resolve_within_the_book() {
        assert_eq!(resolve("OEBPS/text/ch1.xhtml", "../images/a%20b.png#x").as_deref(), Some("OEBPS/images/a b.png"));
        assert_eq!(resolve("ch1.xhtml", "pic.jpg").as_deref(), Some("pic.jpg"));
        assert_eq!(resolve("ch1.xhtml", "../../etc/passwd"), None);
    }

    #[test]
    fn attributes_are_read_with_any_quoting() {
        let found = attributes(r#"<img src="a.png" alt='A &amp; B' width=30 hidden/>"#);
        assert_eq!(found["src"], "a.png");
        assert_eq!(found["alt"], "A & B");
        assert_eq!(found["width"], "30");
        assert!(found.contains_key("hidden"));
    }
}

//! Rich Text Format as a reflowable book.
//!
//! A small reader for what books and letters written in RTF use: text in
//! the document's code page or a font's character set and as `\u`
//! characters, bold, italic, underline, strike-through, raised and lowered
//! text, alignment, headings (from a style named "heading N" or an outline
//! level), tables, PNG and JPEG pictures, hyperlink fields, bookmarks and
//! footnotes. Destinations it has no use for (headers, footers, list
//! definitions, document properties other than title and author) are skipped.

use std::collections::HashMap;
use std::path::Path;

use encoding_rs::Encoding;

use super::composer::{Composer, Format, Inline, internal_link};
use super::docx::is_safe_url;
use super::memory::escape;
use crate::book::Loaded;
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result};

const MAX_FILE: u64 = 256 * 1024 * 1024;

pub fn load(path: &Path) -> Result<Loaded> {
    let length = std::fs::metadata(path).map_err(|e| Error::io("The document could not be opened", &e))?.len();
    if length > MAX_FILE {
        return Err(Error::new(ErrorKind::Unsupported, "Files larger than 256 MB cannot be opened."));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io("The document could not be opened", &e))?;
    if !bytes.trim_ascii_start().starts_with(b"{\\rtf") {
        return Err(Error::new(ErrorKind::Damaged, "The file is not a Rich Text Format document."));
    }
    let mut parser = Parser::new();
    parser.run(&bytes);
    parser.end();
    let title = Some(collapse_whitespace(&parser.title))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let authors = collapse_whitespace(&parser.author);
    if parser.composer.is_empty() {
        return Err(Error::new(ErrorKind::Damaged, "The document has no text."));
    }
    Ok(parser.composer.finish(&title, &authors, ""))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Dest {
    Body,
    Skip,
    FontTable,
    StyleSheet,
    Info,
    Title,
    Author,
    Picture,
    FieldInstruction,
    Bookmark,
}

/// What a group started, finished when the group closes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Opened {
    Footnote,
    Picture,
    Field,
    FieldResult,
    Bookmark,
    FontEntry,
    StyleEntry,
}

#[derive(Clone)]
struct State {
    dest: Dest,
    opened: Option<Opened>,
    format: Format,
    hidden: bool,
    font: Option<i32>,
    uc: usize,
    align: &'static str,
    style: Option<i32>,
    outline: Option<u32>,
    in_table: bool,
    /// `\*` was just seen: an unknown destination is skipped.
    ignorable: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            dest: Dest::Body,
            opened: None,
            format: Format::default(),
            hidden: false,
            font: None,
            uc: 1,
            align: "",
            style: None,
            outline: None,
            in_table: false,
            ignorable: false,
        }
    }
}

#[derive(Default)]
struct Picture {
    kind: Option<&'static str>,
    hex: Vec<u8>,
    binary: Vec<u8>,
    width_goal: Option<i32>,
    scale_x: Option<i32>,
}

#[derive(Default)]
struct Field {
    instruction: String,
    linked: bool,
}

/// Text being laid out: the main text, or a footnote's.
#[derive(Default)]
struct Flow {
    inline: Inline,
    /// Finished blocks, for a footnote.
    html: String,
    table: String,
    row: String,
    cell: String,
}

struct Parser {
    stack: Vec<State>,
    state: State,
    flows: Vec<Flow>,
    composer: Composer,
    pending: Vec<u8>,
    skip: usize,
    high_surrogate: Option<u16>,
    code_page: u32,
    fonts: HashMap<i32, u32>,
    default_font: Option<i32>,
    font_entry: (Option<i32>, Option<u32>, String),
    /// Style number → (name, outline level).
    styles: HashMap<i32, (String, Option<u32>)>,
    style_entry: (Option<i32>, Option<u32>, String),
    title: String,
    author: String,
    picture: Picture,
    fields: Vec<Field>,
    bookmark: String,
}

impl Parser {
    fn new() -> Self {
        Self {
            stack: Vec::new(),
            state: State::default(),
            flows: vec![Flow::default()],
            composer: Composer::new("doc"),
            pending: Vec::new(),
            skip: 0,
            high_surrogate: None,
            code_page: 1252,
            fonts: HashMap::new(),
            default_font: None,
            font_entry: (None, None, String::new()),
            styles: HashMap::new(),
            style_entry: (None, None, String::new()),
            title: String::new(),
            author: String::new(),
            picture: Picture::default(),
            fields: Vec::new(),
            bookmark: String::new(),
        }
    }

    fn run(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            match b {
                b'{' => {
                    self.flush();
                    self.stack.push(self.state.clone());
                    self.state.opened = None;
                    self.state.ignorable = false;
                    i += 1;
                }
                b'}' => {
                    self.flush();
                    self.close_group();
                    i += 1;
                }
                b'\\' => {
                    i += 1;
                    let Some(&next) = bytes.get(i) else { break };
                    if next.is_ascii_alphabetic() {
                        let start = i;
                        while i < bytes.len() && bytes[i].is_ascii_alphabetic() && i - start < 32 {
                            i += 1;
                        }
                        let word = std::str::from_utf8(&bytes[start..i]).unwrap_or_default().to_owned();
                        let mut param = None;
                        let number_start = i;
                        if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                            i += 1;
                            while i < bytes.len() && bytes[i].is_ascii_digit() && i - number_start < 11 {
                                i += 1;
                            }
                            param =
                                std::str::from_utf8(&bytes[number_start..i]).ok().and_then(|n| n.parse::<i32>().ok());
                        }
                        if i < bytes.len() && bytes[i] == b' ' {
                            i += 1;
                        }
                        if word == "bin" {
                            // Raw bytes follow; they are never text.
                            let n = param.unwrap_or(0).max(0) as usize;
                            let end = (i + n).min(bytes.len());
                            if self.state.dest == Dest::Picture {
                                self.picture.binary.extend_from_slice(&bytes[i..end]);
                            }
                            i = end;
                            continue;
                        }
                        self.control(&word, param);
                    } else {
                        i += 1;
                        match next {
                            b'\'' => {
                                let hex = bytes.get(i..i + 2).and_then(|h| std::str::from_utf8(h).ok());
                                if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                                    self.byte(value);
                                    i += 2;
                                }
                            }
                            b'*' => self.state.ignorable = true,
                            b'~' => self.symbol("\u{a0}"),
                            b'-' => self.symbol("\u{ad}"),
                            b'_' => self.symbol("\u{2011}"),
                            b'\\' | b'{' | b'}' => self.byte(next),
                            b'\n' | b'\r' => self.control("par", None),
                            b'\t' => self.symbol("\u{2003}"),
                            _ => {}
                        }
                    }
                }
                b'\r' | b'\n' => i += 1,
                _ => {
                    self.byte(b);
                    i += 1;
                }
            }
        }
    }

    /// One byte of text in the current destination.
    fn byte(&mut self, b: u8) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        match self.state.dest {
            Dest::Body => {
                if !self.state.hidden {
                    self.pending.push(b);
                }
            }
            Dest::Picture => {
                if b.is_ascii_hexdigit() {
                    self.picture.hex.push(b);
                }
            }
            Dest::FontTable
            | Dest::StyleSheet
            | Dest::Title
            | Dest::Author
            | Dest::FieldInstruction
            | Dest::Bookmark => self.pending.push(b),
            Dest::Info | Dest::Skip => {}
        }
    }

    fn symbol(&mut self, text: &str) {
        if self.state.dest == Dest::Body && !self.state.hidden {
            self.flush();
            let format = self.state.format;
            self.flow().inline.text(format, text);
        }
    }

    fn flow(&mut self) -> &mut Flow {
        self.flows.last_mut().expect("the main flow is never removed")
    }

    fn encoding(&self) -> Option<&'static Encoding> {
        let page =
            self.state.font.or(self.default_font).and_then(|f| self.fonts.get(&f).copied()).unwrap_or(self.code_page);
        if page == 2 {
            return None;
        }
        Some(encoding_for(page))
    }

    /// Decodes the bytes gathered so far into the current destination.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.pending);
        let text = match self.encoding() {
            Some(encoding) => encoding.decode_without_bom_handling(&bytes).0.into_owned(),
            // A symbol font: the few characters books use.
            None => bytes
                .iter()
                .map(|&b| match b {
                    0xB7 => '•',
                    0xA7 => '▪',
                    0x2D => '–',
                    b => b as char,
                })
                .collect(),
        };
        self.text(&text);
    }

    fn text(&mut self, text: &str) {
        match self.state.dest {
            Dest::Body => {
                let text = text.replace('\t', "\u{2003}");
                let format = self.state.format;
                self.flow().inline.text(format, &text);
            }
            Dest::FontTable => {
                // Entries end with ";", whether or not each is in its own group.
                for c in text.chars() {
                    if c == ';' {
                        self.register_font();
                    } else {
                        self.font_entry.2.push(c);
                    }
                }
            }
            Dest::StyleSheet => self.style_entry.2.push_str(text),
            Dest::Title => self.title.push_str(text),
            Dest::Author => self.author.push_str(text),
            Dest::FieldInstruction => {
                if let Some(field) = self.fields.last_mut() {
                    field.instruction.push_str(text);
                }
            }
            Dest::Bookmark => self.bookmark.push_str(text),
            _ => {}
        }
    }

    fn enter(&mut self, dest: Dest, opened: Option<Opened>) {
        self.state.dest = dest;
        if opened.is_some() {
            self.state.opened = opened;
        }
    }

    fn control(&mut self, word: &str, param: Option<i32>) {
        if word != "u" {
            self.skip = 0;
        }
        self.flush();
        let ignorable = std::mem::take(&mut self.state.ignorable);
        let on = param != Some(0);
        let body = self.state.dest == Dest::Body;
        match word {
            // Document.
            "ansicpg" => self.code_page = param.unwrap_or(1252).max(0) as u32,
            "mac" => self.code_page = 10000,
            "pc" => self.code_page = 437,
            "pca" => self.code_page = 850,
            "deff" => self.default_font = param,
            "uc" => self.state.uc = param.unwrap_or(1).clamp(0, 8) as usize,
            "u" => {
                let mut value = param.unwrap_or(0);
                if value < 0 {
                    value += 65536;
                }
                self.unicode(value as u32);
                self.skip = self.state.uc;
            }
            // Destinations.
            "fonttbl" => self.enter(Dest::FontTable, None),
            "stylesheet" => self.enter(Dest::StyleSheet, None),
            "info" => self.enter(Dest::Info, None),
            "title" if self.state.dest == Dest::Info => self.enter(Dest::Title, None),
            "author" if self.state.dest == Dest::Info => self.enter(Dest::Author, None),
            "pict" => {
                self.picture = Picture::default();
                self.enter(Dest::Picture, Some(Opened::Picture));
            }
            "footnote" => {
                self.flows.push(Flow::default());
                let format = State::default();
                self.state.format = format.format;
                self.state.align = "";
                self.state.style = None;
                self.state.outline = None;
                self.state.in_table = false;
                self.enter(Dest::Body, Some(Opened::Footnote));
            }
            "field" => {
                self.fields.push(Field::default());
                self.state.opened = Some(Opened::Field);
            }
            "fldinst" => self.enter(Dest::FieldInstruction, None),
            "fldrslt" => {
                self.enter(Dest::Body, Some(Opened::FieldResult));
                if let Some(href) = self.fields.last().and_then(|f| link_target(&f.instruction)) {
                    self.flow().inline.markup(Format::default(), &format!("<a href=\"{}\">", escape(&href)), false);
                    if let Some(field) = self.fields.last_mut() {
                        field.linked = true;
                    }
                }
            }
            "bkmkstart" => {
                self.bookmark.clear();
                self.enter(Dest::Bookmark, Some(Opened::Bookmark));
            }
            "shppict" | "listtext" | "pntext" | "shptxt" | "result" => {}
            "nonshppict" | "colortbl" | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl"
            | "footerr" | "footerf" | "listtable" | "listoverridetable" | "rsidtbl" | "generator" | "themedata"
            | "colorschememapping" | "latentstyles" | "datastore" | "xmlnstbl" | "pgdsctbl" | "revtbl" | "filetbl"
            | "annotation" | "atnid" | "atnauthor" | "object" | "pn" | "xe" | "tc" | "sp" | "shpinst" | "do"
            | "template" | "docvar" | "ftnsep" | "ftnsepc" | "aftnsep" | "aftnsepc" | "ftncn" | "aftncn"
            | "private" | "userprops" | "bkmkend" | "fldtype" | "subject" | "keywords" | "comment" | "doccomm"
            | "operator" | "company" | "manager" | "category" | "hlinkbase" | "creatim" | "revtim" | "printim"
            | "buptim" | "mmathPr" | "wgrffmtfilter" | "passwordhash" | "protusertbl" | "fchars" | "lchars"
            | "objdata" | "blipuid" | "picprop" | "listpicture" => self.enter(Dest::Skip, None),
            // Font table and stylesheet entries.
            "f" if self.state.dest == Dest::FontTable => {
                self.state.opened = Some(Opened::FontEntry);
                self.font_entry = (param, None, String::new());
            }
            "fcharset" if self.state.dest == Dest::FontTable => {
                self.font_entry.1 = param.map(|c| charset_page(c, self.code_page))
            }
            "s" | "cs" | "ds" | "ts" if self.state.dest == Dest::StyleSheet => {
                self.state.opened = Some(Opened::StyleEntry);
                self.style_entry = (if word == "s" { param } else { None }, None, String::new());
            }
            "outlinelevel" if self.state.dest == Dest::StyleSheet => {
                self.style_entry.1 = param.and_then(|p| u32::try_from(p).ok())
            }
            // Pictures.
            "pngblip" if self.state.dest == Dest::Picture => self.picture.kind = Some("png"),
            "jpegblip" if self.state.dest == Dest::Picture => self.picture.kind = Some("jpeg"),
            "picwgoal" if self.state.dest == Dest::Picture => self.picture.width_goal = param,
            "picscalex" if self.state.dest == Dest::Picture => self.picture.scale_x = param,
            // Character formatting.
            "plain" => {
                self.state.format = Format::default();
                self.state.hidden = false;
                self.state.font = None;
            }
            "b" => self.state.format.bold = on,
            "i" => self.state.format.italic = on,
            "ul" | "uld" | "uldb" | "ulw" | "uldash" | "ulth" | "ulwave" => self.state.format.underline = on,
            "ulnone" => self.state.format.underline = false,
            "strike" | "striked" => self.state.format.strike = on,
            "super" | "up" => {
                self.state.format.superscript = on;
                self.state.format.subscript = false;
            }
            "sub" | "dn" => {
                self.state.format.subscript = on;
                self.state.format.superscript = false;
            }
            "nosupersub" => {
                self.state.format.superscript = false;
                self.state.format.subscript = false;
            }
            "scaps" => self.state.format.small_caps = on,
            "v" => self.state.hidden = on,
            "f" => self.state.font = param,
            // Paragraphs.
            "pard" => {
                self.state.align = "";
                self.state.style = None;
                self.state.outline = None;
                self.state.in_table = false;
            }
            "s" => self.state.style = param,
            "outlinelevel" => self.state.outline = param.and_then(|p| u32::try_from(p).ok()).filter(|&l| l < 9),
            "ql" => self.state.align = "",
            "qc" => self.state.align = " style=\"text-align: center\"",
            "qr" => self.state.align = " style=\"text-align: right\"",
            "qj" | "qd" => self.state.align = " style=\"text-align: justify\"",
            "intbl" => self.state.in_table = true,
            "par" | "sect" if body => self.paragraph(),
            "line" if body => self.flow().inline.markup(Format::default(), "<br/>", false),
            "cell" | "nestcell" if body => self.cell(),
            "row" | "nestrow" if body => self.row(),
            // Special characters.
            "tab" => self.symbol("\u{2003}"),
            "emdash" => self.symbol("—"),
            "endash" => self.symbol("–"),
            "bullet" => self.symbol("•"),
            "lquote" => self.symbol("‘"),
            "rquote" => self.symbol("’"),
            "ldblquote" => self.symbol("“"),
            "rdblquote" => self.symbol("”"),
            "emspace" => self.symbol("\u{2003}"),
            "enspace" => self.symbol("\u{2002}"),
            "qmspace" => self.symbol("\u{2005}"),
            "zwj" => self.symbol("\u{200d}"),
            "zwnj" => self.symbol("\u{200c}"),
            _ => {
                // An unknown destination marked with \* is skipped whole.
                if ignorable {
                    self.enter(Dest::Skip, None);
                }
            }
        }
    }

    fn unicode(&mut self, value: u32) {
        let text = if (0xD800..0xDC00).contains(&value) {
            self.high_surrogate = Some(value as u16);
            return;
        } else if (0xDC00..0xE000).contains(&value) {
            match self.high_surrogate.take() {
                Some(high) => char::decode_utf16([high, value as u16]).next().and_then(|c| c.ok()),
                None => None,
            }
        } else {
            char::from_u32(value)
        };
        if let Some(c) = text {
            match self.state.dest {
                Dest::Body if self.state.hidden => {}
                _ => self.text(&c.to_string()),
            }
        }
    }

    fn close_group(&mut self) {
        let closing = std::mem::replace(&mut self.state, self.stack.pop().unwrap_or_default());
        match closing.opened {
            Some(Opened::FontEntry) => self.register_font(),
            Some(Opened::StyleEntry) => {
                let (number, outline, name) = std::mem::take(&mut self.style_entry);
                if let Some(number) = number {
                    let name = name.trim_end_matches(';').trim().to_ascii_lowercase();
                    self.styles.insert(number, (name, outline));
                }
            }
            Some(Opened::Picture) => self.picture_done(),
            Some(Opened::Bookmark) => {
                let name = std::mem::take(&mut self.bookmark);
                let name = name.trim();
                if !name.is_empty() && self.state.dest == Dest::Body {
                    let id = self.composer.anchor(name);
                    self.flow().inline.markup(Format::default(), &format!("<span id=\"{id}\"></span>"), false);
                }
            }
            Some(Opened::FieldResult) => {
                if self.fields.last().is_some_and(|f| f.linked) {
                    self.flow().inline.markup(Format::default(), "</a>", false);
                    if let Some(field) = self.fields.last_mut() {
                        field.linked = false;
                    }
                }
            }
            Some(Opened::Field) => {
                self.fields.pop();
            }
            Some(Opened::Footnote) if self.flows.len() > 1 => {
                self.paragraph_in_flow();
                let mut note = self.flows.pop().expect("more than one");
                let body = std::mem::take(&mut note.html) + &close_table(&mut note);
                if !body.trim().is_empty() {
                    let reference = self.composer.note(&body);
                    self.flow().inline.markup(Format::default(), &reference, true);
                }
            }
            Some(Opened::Footnote) | None => {}
        }
    }

    fn register_font(&mut self) {
        let (number, page, name) = std::mem::take(&mut self.font_entry);
        if let Some(number) = number {
            let symbol = ["symbol", "wingdings", "webdings"].iter().any(|s| name.to_ascii_lowercase().contains(s));
            let page = if symbol { 2 } else { page.unwrap_or(self.code_page) };
            self.fonts.insert(number, page);
        }
    }

    fn picture_done(&mut self) {
        let picture = std::mem::take(&mut self.picture);
        let Some(kind) = picture.kind else { return };
        let bytes = if picture.binary.is_empty() {
            picture
                .hex
                .as_chunks::<2>()
                .0
                .iter()
                .filter_map(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())
                .collect()
        } else {
            picture.binary
        };
        let Some(path) = self.composer.image(&format!("picture.{kind}"), bytes) else { return };
        // Twips (1440 per inch) to CSS pixels (96 per inch), scaled.
        let width = picture
            .width_goal
            .filter(|&w| w > 0)
            .map(|w| (w as i64 * i64::from(picture.scale_x.filter(|&s| s > 0).unwrap_or(100)) / 100 / 15) as u32)
            .filter(|&w| w > 0)
            .map(|w| format!(" style=\"width: {w}px\""))
            .unwrap_or_default();
        if self.state.dest == Dest::Body {
            self.flow().inline.markup(
                Format::default(),
                &format!("<img src=\"{}\" alt=\"\"{width}/>", escape(&path)),
                true,
            );
        }
    }

    fn heading_level(&self) -> Option<u32> {
        if let Some(level) = self.state.outline {
            return Some(level + 1);
        }
        let (name, outline) = self.styles.get(&self.state.style?)?;
        if let Some(n) = name.strip_prefix("heading ").and_then(|n| n.trim().parse::<u32>().ok()) {
            return Some(n.max(1));
        }
        outline.filter(|&l| l < 9).map(|l| l + 1)
    }

    /// Ends a paragraph of the current flow.
    fn paragraph(&mut self) {
        if self.state.in_table {
            // Inside a cell, a paragraph break separates paragraphs of the cell.
            let inline = std::mem::take(&mut self.flow().inline);
            if inline.has_content() {
                let html = format!("<p{}>{}</p>", self.state.align, inline.finish());
                self.flow().cell.push_str(&html);
            }
            return;
        }
        self.paragraph_in_flow();
    }

    fn paragraph_in_flow(&mut self) {
        let level = self.heading_level();
        let align = self.state.align;
        let main = self.flows.len() == 1;
        let flow = self.flow();
        let table = close_table(flow);
        let inline = std::mem::take(&mut flow.inline);
        let has = inline.has_content();
        let inner = inline.finish();
        if main {
            if !table.is_empty() {
                self.composer.block(table);
            }
            if has {
                match level {
                    Some(level) => self.composer.heading(level, &inner),
                    None => self.composer.block(format!("<p{align}>{inner}</p>\n")),
                }
            }
        } else {
            flow.html.push_str(&table);
            if has {
                flow.html.push_str(&format!("<p{align}>{inner}</p>"));
            }
        }
    }

    fn cell(&mut self) {
        let align = self.state.align;
        let flow = self.flow();
        let inline = std::mem::take(&mut flow.inline);
        if inline.has_content() {
            flow.cell.push_str(&format!("<p{align}>{}</p>", inline.finish()));
        }
        let cell = std::mem::take(&mut flow.cell);
        flow.row.push_str(&format!("<td>{cell}</td>"));
    }

    fn row(&mut self) {
        let flow = self.flow();
        if !flow.cell.is_empty() || flow.inline.has_content() {
            let inline = std::mem::take(&mut flow.inline);
            let cell = std::mem::take(&mut flow.cell) + &inline.finish();
            flow.row.push_str(&format!("<td>{cell}</td>"));
        }
        let row = std::mem::take(&mut flow.row);
        if flow.table.is_empty() {
            flow.table.push_str("<table>\n");
        }
        flow.table.push_str(&format!("<tr>{row}</tr>\n"));
    }

    fn end(&mut self) {
        self.flush();
        while self.flows.len() > 1 {
            self.close_group();
        }
        self.state.in_table = false;
        self.paragraph_in_flow();
    }
}

/// The finished table of a flow, if one is open.
fn close_table(flow: &mut Flow) -> String {
    if flow.table.is_empty() {
        return String::new();
    }
    let mut table = std::mem::take(&mut flow.table);
    table.push_str("</table>\n");
    table
}

/// Where a HYPERLINK field points: a web or mail address, or (`\l`) a bookmark.
fn link_target(instruction: &str) -> Option<String> {
    let instruction = instruction.trim();
    let rest = instruction.strip_prefix("HYPERLINK").or_else(|| instruction.strip_prefix("hyperlink"))?.trim();
    let mut parts = Vec::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let value: String = chars.by_ref().take_while(|&c| c != '"').collect();
            parts.push(value);
        } else if !c.is_whitespace() {
            let mut value = c.to_string();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                value.push(c);
                chars.next();
            }
            parts.push(value);
        }
    }
    let mut url = None;
    let mut bookmark = None;
    let mut i = 0;
    while i < parts.len() {
        match parts[i].as_str() {
            "\\l" => {
                bookmark = parts.get(i + 1).cloned();
                i += 1;
            }
            p if p.starts_with('\\') => {
                // Switches with a value: \o tooltip, \t target frame.
                if matches!(p, "\\o" | "\\t") {
                    i += 1;
                }
            }
            p if url.is_none() => url = Some(p.to_owned()),
            _ => {}
        }
        i += 1;
    }
    if let Some(url) = url.filter(|u| is_safe_url(u)) {
        return Some(url);
    }
    bookmark.map(|b| internal_link(&b))
}

/// The code page of a font character set.
fn charset_page(charset: i32, ansi: u32) -> u32 {
    match charset {
        2 => 2,
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => ansi,
    }
}

fn encoding_for(page: u32) -> &'static Encoding {
    let label = match page {
        65001 => "utf-8",
        10000 => "macintosh",
        866 | 437 | 850 => "ibm866",
        874 => "windows-874",
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        1250..=1258 => {
            return Encoding::for_label(format!("windows-{page}").as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
        }
        _ => "windows-1252",
    };
    Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Content;

    fn convert(rtf: &str) -> (Loaded, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.rtf");
        std::fs::write(&path, rtf).unwrap();
        let book = load(&path).unwrap();
        let Content::Reflowable(files) = &book.content else { panic!("reflowable") };
        let documents = book.spine.iter().map(|s| String::from_utf8(files.read(&s.path).unwrap().1).unwrap()).collect();
        (book, documents)
    }

    #[test]
    fn reads_rich_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.rtf");
        crate::fixtures::write_rtf(&path).unwrap();
        let book = load(&path).unwrap();
        assert_eq!((book.title.as_str(), book.authors.as_str()), ("A Folio RTF Sample", "Folio"));
        let toc: Vec<_> = book.toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.as_ref().unwrap().0)).collect();
        assert_eq!(toc, vec![("Opening", 0, 0), ("A detail", 1, 0), ("Closing", 0, 1)]);
        let Content::Reflowable(files) = &book.content else { panic!("reflowable") };
        let read = |p: &str| String::from_utf8(files.read(p).unwrap().1).unwrap();
        let first = read("0001.xhtml");
        for expected in [
            "<p>Some <b>bold</b> and <i>italic</i> text \u{2014} caf\u{e9} \u{201c}quoted\u{201d} \u{43f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{1f600}</p>",
            "<p style=\"text-align: center\">Centred</p>",
            "<table>\n<tr><td><p>Left</p></td><td><p>Right</p></td></tr>\n</table>",
            "<img src=\"images/0001.png\" alt=\"\" style=\"width: 96px\"/>",
            "<a href=\"https://example.com/\">a link</a>",
            "href=\"0002.xhtml#End\"",
            "A footnote.",
            "E = mc<sup>2</sup>",
        ] {
            assert!(first.contains(expected), "{expected}\n{first}");
        }
        assert!(!first.contains("Hidden") && !first.contains("Header text"), "{first}");
        assert!(read("0002.xhtml").contains("<span id=\"End\"></span>"));
    }

    #[test]
    fn decodes_by_font_character_set() {
        let (_, documents) = convert(
            "{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0 Times;}{\\f1\\fcharset204 Arial Cyr;}}\
             {\\f1 \\'cf\\'f0\\'e8\\'e2\\'e5\\'f2}, {\\f0 caf\\'e9}\\par}",
        );
        assert!(documents[0].contains("<p>Привет, café</p>"), "{}", documents[0]);
    }

    #[test]
    fn reads_link_targets() {
        assert_eq!(link_target(" HYPERLINK \"https://a.b/c\" \\o \"tip\"").as_deref(), Some("https://a.b/c"));
        assert_eq!(link_target("HYPERLINK \\l \"_Toc1\"").as_deref(), Some("#_Toc1"));
        assert_eq!(link_target("HYPERLINK \"javascript:x\""), None);
        assert_eq!(link_target("PAGEREF _Toc1"), None);
    }
}

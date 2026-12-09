//! Word documents (DOCX, DOCM, DOTX; Office Open XML, transitional or
//! strict) as reflowable books.
//!
//! The main document's paragraphs become headings (by their style's name or
//! outline level), paragraphs and lists; tables, pictures, links, bookmarks,
//! footnotes and endnotes are kept. Elements are matched by local name, so
//! both the transitional and strict namespaces are read. Headers, footers,
//! comments and tracked deletions are left out.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use roxmltree::{Document, Node};
use zip::ZipArchive;

use super::composer::{Composer, Format, Inline, internal_link};
use super::memory::{decode, escape, xml_declared_encoding};
use crate::book::Loaded;
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result};

/// Largest part read from the package.
const MAX_PART: u64 = 256 * 1024 * 1024;

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn children<'a, 'i>(node: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// An attribute by local name, whatever its namespace.
fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

fn val<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    attr(node, "val")
}

/// A toggle property such as `<w:b/>` or `<w:b w:val="false"/>`.
fn on(properties: Option<Node>, name: &str) -> Option<bool> {
    let node = child(properties?, name)?;
    Some(!matches!(val(node), Some("0" | "false" | "off" | "none")))
}

struct Package {
    zip: ZipArchive<BufReader<File>>,
    /// Lower-cased part name → index in the archive.
    names: HashMap<String, usize>,
}

impl Package {
    fn new(zip: ZipArchive<BufReader<File>>) -> Self {
        let names = (0..zip.len()).filter_map(|i| Some((zip.name_for_index(i)?.to_ascii_lowercase(), i))).collect();
        Self { zip, names }
    }

    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let index = *self.names.get(&name.trim_start_matches('/').to_ascii_lowercase())?;
        let entry = self.zip.by_index(index).ok()?;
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

/// Relationship id to (target part or URL, external).
type Relationships = HashMap<String, (String, bool)>;

fn relationships(package: &mut Package, part: &str) -> Relationships {
    let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
    let rels = if folder.is_empty() { format!("_rels/{file}.rels") } else { format!("{folder}/_rels/{file}.rels") };
    let mut map = HashMap::new();
    let Some(text) = package.text(&rels) else { return map };
    let Ok(document) = Document::parse(&text) else { return map };
    for rel in document.descendants().filter(|n| n.tag_name().name() == "Relationship") {
        let (Some(id), Some(target)) = (attr(rel, "Id"), attr(rel, "Target")) else { continue };
        let external = attr(rel, "TargetMode") == Some("External");
        let target = if external { target.to_owned() } else { resolve(folder, target) };
        map.insert(id.to_owned(), (target, external));
    }
    map
}

/// A part name from a target relative to `folder`.
fn resolve(folder: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if target.starts_with('/') { Vec::new() } else { folder.split('/').collect() };
    for piece in target.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.retain(|p| !p.is_empty());
    parts.join("/")
}

fn rel_type<'a>(document: &'a Document, suffix: &str) -> Option<&'a str> {
    document
        .descendants()
        .filter(|n| n.tag_name().name() == "Relationship")
        .find(|n| attr(*n, "Type").is_some_and(|t| t.ends_with(suffix)))
        .and_then(|n| attr(n, "Target"))
}

#[derive(Default, Clone)]
struct Style {
    name: String,
    based_on: Option<String>,
    outline: Option<u32>,
    format: Format,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Body,
    Title,
    Subtitle,
    Heading(u32),
}

struct Styles(HashMap<String, Style>);

impl Styles {
    fn parse(text: Option<&str>) -> Self {
        let mut map = HashMap::new();
        let Some(document) = text.and_then(|t| Document::parse(t).ok()) else { return Self(map) };
        for style in document.descendants().filter(|n| n.tag_name().name() == "style") {
            let Some(id) = attr(style, "styleId") else { continue };
            let paragraph = child(style, "pPr");
            let run = child(style, "rPr");
            map.insert(
                id.to_owned(),
                Style {
                    name: child(style, "name").and_then(val).unwrap_or_default().to_ascii_lowercase(),
                    based_on: child(style, "basedOn").and_then(val).map(str::to_owned),
                    outline: paragraph.and_then(|p| child(p, "outlineLvl")).and_then(val).and_then(|v| v.parse().ok()),
                    format: run_format(run, Format::default()),
                },
            );
        }
        Self(map)
    }

    /// The style and those it is based on, nearest first.
    fn chain(&self, id: &str) -> Vec<&Style> {
        let mut chain = Vec::new();
        let mut next = Some(id.to_owned());
        while let Some(id) = next.take() {
            let Some(style) = self.0.get(&id) else { break };
            chain.push(style);
            if chain.len() > 16 {
                break;
            }
            next = style.based_on.clone();
        }
        chain
    }

    fn role(&self, id: Option<&str>, direct_outline: Option<u32>) -> Role {
        if let Some(level) = direct_outline.filter(|&l| l < 9) {
            return Role::Heading(level + 1);
        }
        let Some(id) = id else { return Role::Body };
        for style in self.chain(id) {
            if style.name == "title" {
                return Role::Title;
            }
            if style.name == "subtitle" {
                return Role::Subtitle;
            }
            if let Some(n) = style.name.strip_prefix("heading ").and_then(|n| n.trim().parse::<u32>().ok()) {
                return Role::Heading(n.max(1));
            }
            if let Some(level) = style.outline.filter(|&l| l < 9) {
                return Role::Heading(level + 1);
            }
        }
        Role::Body
    }

    /// Formatting a paragraph or character style gives, before direct formatting.
    fn format(&self, id: Option<&str>) -> Format {
        let Some(id) = id else { return Format::default() };
        let mut format = Format::default();
        for style in self.chain(id).into_iter().rev() {
            let f = style.format;
            format.bold |= f.bold;
            format.italic |= f.italic;
            format.underline |= f.underline;
            format.small_caps |= f.small_caps;
        }
        // Character styles named for emphasis.
        match self.0.get(id).map(|s| s.name.as_str()) {
            Some("strong") => format.bold = true,
            Some("emphasis") => format.italic = true,
            _ => {}
        }
        format
    }
}

fn run_format(properties: Option<Node>, mut format: Format) -> Format {
    if let Some(b) = on(properties, "b") {
        format.bold = b;
    }
    if let Some(i) = on(properties, "i") {
        format.italic = i;
    }
    if let Some(u) = on(properties, "u") {
        format.underline = u;
    }
    if let Some(s) = on(properties, "strike").or(on(properties, "dstrike")) {
        format.strike = s;
    }
    if let Some(s) = on(properties, "smallCaps") {
        format.small_caps = s;
    }
    if let Some(position) = properties.and_then(|p| child(p, "vertAlign")).and_then(val) {
        format.superscript = position == "superscript";
        format.subscript = position == "subscript";
    }
    format
}

/// (numId, level) → numbered rather than bulleted.
fn numbering(text: Option<&str>) -> HashMap<(String, u32), bool> {
    let mut map = HashMap::new();
    let Some(document) = text.and_then(|t| Document::parse(t).ok()) else { return map };
    let mut abstracts: HashMap<String, HashMap<u32, bool>> = HashMap::new();
    for abstract_num in document.descendants().filter(|n| n.tag_name().name() == "abstractNum") {
        let Some(id) = attr(abstract_num, "abstractNumId") else { continue };
        let levels = children(abstract_num, "lvl")
            .filter_map(|l| {
                let level = attr(l, "ilvl")?.parse().ok()?;
                let format = child(l, "numFmt").and_then(val).unwrap_or("decimal");
                Some((level, !matches!(format, "bullet" | "none")))
            })
            .collect();
        abstracts.insert(id.to_owned(), levels);
    }
    for num in document.descendants().filter(|n| n.tag_name().name() == "num") {
        let (Some(id), Some(abstract_id)) = (attr(num, "numId"), child(num, "abstractNumId").and_then(val)) else {
            continue;
        };
        if let Some(levels) = abstracts.get(abstract_id) {
            for (&level, &ordered) in levels {
                map.insert((id.to_owned(), level), ordered);
            }
        }
    }
    map
}

pub fn load(path: &Path) -> Result<Loaded> {
    let file = File::open(path).map_err(|e| Error::io("The document could not be opened", &e))?;
    let zip = ZipArchive::new(BufReader::new(file))
        .map_err(|e| damaged(format!("The document is not a valid DOCX package: {e}")))?;
    let mut package = Package::new(zip);

    let root_rels = package.text("_rels/.rels").unwrap_or_default();
    let root_rels = Document::parse(&root_rels).ok();
    let main = root_rels
        .as_ref()
        .and_then(|d| rel_type(d, "/officeDocument"))
        .map(|t| resolve("", t))
        .unwrap_or_else(|| "word/document.xml".to_owned());
    let core = root_rels
        .as_ref()
        .and_then(|d| rel_type(d, "/core-properties"))
        .map(|t| resolve("", t))
        .unwrap_or_else(|| "docProps/core.xml".to_owned());

    let text = package.text(&main).ok_or_else(|| damaged("The document has no main text part."))?;
    let document = Document::parse(&text).map_err(|e| damaged(format!("The document's text is not valid XML: {e}")))?;
    let rels = relationships(&mut package, &main);
    // Parts by their usual names, wherever the package keeps them.
    let part_of = |kind: &str, fallback: &str| {
        let name = format!("/{kind}.xml");
        rels.values()
            .find(|(target, external)| !external && format!("/{}", target.to_ascii_lowercase()).ends_with(&name))
            .map(|(t, _)| t.clone())
            .unwrap_or_else(|| fallback.to_owned())
    };
    let styles_text = package.text(&part_of("styles", "word/styles.xml"));
    let numbering_text = package.text(&part_of("numbering", "word/numbering.xml"));
    let footnotes_part = part_of("footnotes", "word/footnotes.xml");
    let endnotes_part = part_of("endnotes", "word/endnotes.xml");
    let footnotes_text = package.text(&footnotes_part);
    let endnotes_text = package.text(&endnotes_part);
    let footnotes_doc = footnotes_text.as_deref().and_then(|t| Document::parse(t).ok());
    let endnotes_doc = endnotes_text.as_deref().and_then(|t| Document::parse(t).ok());
    let footnotes = notes(footnotes_doc.as_ref(), "footnote");
    let endnotes = notes(endnotes_doc.as_ref(), "endnote");
    let footnote_rels = relationships(&mut package, &footnotes_part);
    let endnote_rels = relationships(&mut package, &endnotes_part);

    let default_language = styles_text.as_deref().and_then(default_language);
    let mut writer = Writer {
        package: &mut package,
        styles: Styles::parse(styles_text.as_deref()),
        numbering: numbering(numbering_text.as_deref()),
        composer: Composer::new("doc"),
        rels: &rels,
        footnotes: &footnotes,
        endnotes: &endnotes,
        footnote_rels: &footnote_rels,
        endnote_rels: &endnote_rels,
        first_title: None,
    };
    let body = document
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "body")
        .ok_or_else(|| damaged("The document has no body."))?;
    writer.blocks(body);
    let first_title = writer.first_title.take();
    let composer = writer.composer;

    let (mut title, mut authors, mut language) = (String::new(), String::new(), String::new());
    if let Some(core) = package.text(&core)
        && let Ok(core) = Document::parse(&core)
    {
        let field = |name: &str| {
            core.descendants()
                .find(|n| n.tag_name().name() == name)
                .and_then(|n| n.text())
                .map(collapse_whitespace)
                .unwrap_or_default()
        };
        title = field("title");
        authors = field("creator");
        language = field("language");
    }
    if language.is_empty() {
        language = default_language.unwrap_or_default();
    }
    if title.is_empty() {
        title = first_title
            .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    }
    if composer.is_empty() {
        return Err(damaged("The document has no text."));
    }
    Ok(composer.finish(&title, &authors, &language))
}

/// The language of the document's default run properties.
fn default_language(styles: &str) -> Option<String> {
    let document = Document::parse(styles).ok()?;
    let defaults = document.descendants().find(|n| n.tag_name().name() == "docDefaults")?;
    let language = defaults.descendants().find(|n| n.tag_name().name() == "lang").and_then(val)?;
    Some(language.to_owned()).filter(|l| !l.is_empty())
}

/// Footnotes or endnotes by id, without the separators Word adds.
fn notes<'a, 'i>(document: Option<&'a Document<'i>>, name: &str) -> HashMap<String, Node<'a, 'i>> {
    let mut map = HashMap::new();
    for note in document.into_iter().flat_map(|d| d.descendants()).filter(|n| n.tag_name().name() == name) {
        if let Some(id) = attr(note, "id")
            && !matches!(attr(note, "type"), Some("separator" | "continuationSeparator" | "continuationNotice"))
        {
            map.insert(id.to_owned(), note);
        }
    }
    map
}

struct Writer<'p, 'd, 'i> {
    package: &'p mut Package,
    styles: Styles,
    numbering: HashMap<(String, u32), bool>,
    composer: Composer,
    rels: &'p Relationships,
    footnotes: &'p HashMap<String, Node<'d, 'i>>,
    endnotes: &'p HashMap<String, Node<'d, 'i>>,
    footnote_rels: &'p Relationships,
    endnote_rels: &'p Relationships,
    first_title: Option<String>,
}

/// A list being built: its HTML and the kind of each open level.
#[derive(Default)]
struct List {
    html: String,
    open: Vec<bool>,
}

impl List {
    fn item(&mut self, level: usize, ordered: bool, content: &str) {
        while self.open.len() > level + 1 {
            let ordered = self.open.pop().expect("open");
            self.html.push_str(if ordered { "</li></ol>" } else { "</li></ul>" });
        }
        // A list of the other kind at this level starts afresh.
        if self.open.len() == level + 1 && self.open[level] != ordered {
            let was = self.open.pop().expect("open");
            self.html.push_str(if was { "</li></ol>" } else { "</li></ul>" });
        }
        if self.open.len() == level + 1 {
            self.html.push_str("</li>");
        }
        while self.open.len() < level + 1 {
            self.html.push_str(if ordered { "<ol>" } else { "<ul>" });
            self.open.push(ordered);
            if self.open.len() < level + 1 {
                self.html.push_str("<li class=\"nested\">");
            }
        }
        self.html.push_str("<li>");
        self.html.push_str(content);
    }

    fn close(&mut self) -> Option<String> {
        if self.open.is_empty() {
            return None;
        }
        while let Some(ordered) = self.open.pop() {
            self.html.push_str(if ordered { "</li></ol>" } else { "</li></ul>" });
        }
        self.html.push('\n');
        Some(std::mem::take(&mut self.html))
    }
}

/// Where inline content's relationships and notes come from.
#[derive(Clone, Copy)]
enum Part {
    Main,
    Footnotes,
    Endnotes,
}

impl Writer<'_, '_, '_> {
    fn rels_for(&self, part: Part) -> &Relationships {
        match part {
            Part::Main => self.rels,
            Part::Footnotes => self.footnote_rels,
            Part::Endnotes => self.endnote_rels,
        }
    }

    /// The body's block content, to the composer.
    fn blocks(&mut self, container: Node) {
        let mut list = List::default();
        for node in container.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "p" => {
                    let properties = child(node, "pPr");
                    let style = properties.and_then(|p| child(p, "pStyle")).and_then(val);
                    let outline =
                        properties.and_then(|p| child(p, "outlineLvl")).and_then(val).and_then(|v| v.parse().ok());
                    let role = self.styles.role(style, outline);
                    let numbered = properties.and_then(|p| child(p, "numPr")).and_then(|n| {
                        let id = child(n, "numId").and_then(val)?;
                        let level = child(n, "ilvl").and_then(val).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                        (id != "0").then(|| (id.to_owned(), level))
                    });
                    let (inner, has_content) = self.paragraph_inline(node, Part::Main);
                    match (role, numbered) {
                        (Role::Body, Some((id, level))) => {
                            let ordered = self.numbering.get(&(id, level)).copied().unwrap_or(false);
                            list.item(level.min(8) as usize, ordered, &inner);
                        }
                        _ => {
                            if let Some(html) = list.close() {
                                self.composer.block(html);
                            }
                            if !has_content {
                                continue;
                            }
                            match role {
                                Role::Heading(level) => self.composer.heading(level, &inner),
                                Role::Title => {
                                    if self.first_title.is_none() {
                                        self.first_title = Some(collapse_whitespace(&node_text(node)));
                                    }
                                    self.composer.block(format!("<h1 class=\"title\">{inner}</h1>\n"));
                                }
                                Role::Subtitle => self.composer.block(format!("<p class=\"subtitle\">{inner}</p>\n")),
                                Role::Body => {
                                    let align = alignment(properties);
                                    self.composer.block(format!("<p{align}>{inner}</p>\n"));
                                }
                            }
                        }
                    }
                }
                "tbl" => {
                    if let Some(html) = list.close() {
                        self.composer.block(html);
                    }
                    let table = self.table(node, Part::Main);
                    self.composer.block(table);
                }
                "sdt" => {
                    if let Some(html) = list.close() {
                        self.composer.block(html);
                    }
                    if let Some(content) = child(node, "sdtContent") {
                        self.blocks(content);
                    }
                }
                "customXml" | "ins" | "moveTo" => {
                    if let Some(html) = list.close() {
                        self.composer.block(html);
                    }
                    self.blocks(node);
                }
                "AlternateContent" => {
                    if let Some(choice) = child(node, "Choice") {
                        self.blocks(choice);
                    }
                }
                "bookmarkStart" => {
                    // An anchor between blocks lands on the next one.
                    if let Some(name) = attr(node, "name").filter(|n| *n != "_GoBack") {
                        self.composer.anchor(name);
                    }
                }
                _ => {}
            }
        }
        if let Some(html) = list.close() {
            self.composer.block(html);
        }
    }

    /// Blocks inside a table cell or note, as XHTML.
    fn nested_blocks(&mut self, container: Node, part: Part) -> String {
        let mut out = String::new();
        for node in container.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "p" => {
                    let properties = child(node, "pPr");
                    let (inner, has_content) = self.paragraph_inline(node, part);
                    if !has_content {
                        continue;
                    }
                    let bullet = if properties.and_then(|p| child(p, "numPr")).is_some() { "• " } else { "" };
                    out.push_str(&format!("<p{}>{bullet}{inner}</p>", alignment(properties)));
                }
                "tbl" => out.push_str(&self.table(node, part)),
                "sdt" => {
                    if let Some(content) = child(node, "sdtContent") {
                        out.push_str(&self.nested_blocks(content, part));
                    }
                }
                "customXml" | "ins" => out.push_str(&self.nested_blocks(node, part)),
                _ => {}
            }
        }
        out
    }

    fn table(&mut self, table: Node, part: Part) -> String {
        let mut html = String::from("<table>\n");
        for row in children(table, "tr") {
            html.push_str("<tr>");
            for cell in children(row, "tc") {
                let properties = child(cell, "tcPr");
                if properties.and_then(|p| child(p, "vMerge")).is_some_and(|m| val(m) != Some("restart")) {
                    continue;
                }
                let span =
                    properties.and_then(|p| child(p, "gridSpan")).and_then(val).and_then(|v| v.parse::<u32>().ok());
                let span = span.filter(|&s| s > 1).map(|s| format!(" colspan=\"{s}\"")).unwrap_or_default();
                let content = self.nested_blocks(cell, part);
                html.push_str(&format!("<td{span}>{content}</td>"));
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</table>\n");
        html
    }

    /// A paragraph's inline content, and whether it has any text or picture.
    fn paragraph_inline(&mut self, paragraph: Node, part: Part) -> (String, bool) {
        let properties = child(paragraph, "pPr");
        let style = properties.and_then(|p| child(p, "pStyle")).and_then(val);
        let base = self.styles.format(style);
        let mut inline = Inline::default();
        self.inline(paragraph, part, base, &mut inline);
        let has = inline.has_content();
        (inline.finish(), has)
    }

    fn inline(&mut self, container: Node, part: Part, base: Format, inline: &mut Inline) {
        for node in container.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "r" => self.run(node, part, base, inline),
                "hyperlink" => {
                    let href = attr(node, "id")
                        .and_then(|id| self.rels_for(part).get(id))
                        .filter(|(_, external)| *external)
                        .map(|(target, _)| target.clone())
                        .filter(|t| is_safe_url(t))
                        .or_else(|| attr(node, "anchor").map(internal_link));
                    let mut inner = Inline::default();
                    self.inline(node, part, base, &mut inner);
                    let has = inner.has_content();
                    let inner = inner.finish();
                    match href {
                        Some(href) => {
                            inline.markup(Format::default(), &format!("<a href=\"{}\">{inner}</a>", escape(&href)), has)
                        }
                        None => inline.markup(Format::default(), &inner, has),
                    }
                }
                "bookmarkStart" => {
                    if let Some(name) = attr(node, "name").filter(|n| *n != "_GoBack") {
                        let id = self.composer.anchor(name);
                        inline.markup(base, &format!("<span id=\"{id}\"></span>"), false);
                    }
                }
                "ins" | "moveTo" | "smartTag" | "customXml" | "fldSimple" | "bdo" | "dir" => {
                    self.inline(node, part, base, inline)
                }
                "sdt" => {
                    if let Some(content) = child(node, "sdtContent") {
                        self.inline(content, part, base, inline);
                    }
                }
                "AlternateContent" => {
                    if let Some(choice) = child(node, "Choice") {
                        self.inline(choice, part, base, inline);
                    }
                }
                "oMath" | "oMathPara" => {
                    let text: String =
                        node.descendants().filter(|n| n.tag_name().name() == "t").filter_map(|n| n.text()).collect();
                    inline.text(Format { italic: true, ..base }, &text);
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, run: Node, part: Part, base: Format, inline: &mut Inline) {
        let properties = child(run, "rPr");
        let character = properties.and_then(|p| child(p, "rStyle")).and_then(val);
        let mut format = base;
        let styled = self.styles.format(character);
        format.bold |= styled.bold;
        format.italic |= styled.italic;
        format.underline |= styled.underline;
        format.small_caps |= styled.small_caps;
        let format = run_format(properties, format);
        for node in run.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "t" => inline.text(format, node.text().unwrap_or_default()),
                "tab" | "ptab" => inline.text(format, "\u{2003}"),
                "br" | "cr" => {
                    if attr(node, "type") != Some("page") && attr(node, "type") != Some("column") {
                        inline.markup(format, "<br/>", false);
                    }
                }
                "noBreakHyphen" => inline.text(format, "\u{2011}"),
                "softHyphen" => inline.text(format, "\u{ad}"),
                "sym" => {
                    let c = attr(node, "char")
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .and_then(char::from_u32)
                        .filter(|c| !('\u{f000}'..='\u{f0ff}').contains(c));
                    if let Some(c) = c {
                        inline.text(format, &c.to_string());
                    }
                }
                "drawing" | "pict" | "object" => self.picture(node, part, format, inline),
                "AlternateContent" => {
                    if let Some(choice) = child(node, "Choice") {
                        // A Choice holds run content directly.
                        let wrapper = choice;
                        for inner in wrapper.children().filter(Node::is_element) {
                            if matches!(inner.tag_name().name(), "drawing" | "pict") {
                                self.picture(inner, part, format, inline);
                            }
                        }
                    }
                }
                "footnoteReference" | "endnoteReference" => {
                    let (notes, part) = if node.tag_name().name() == "footnoteReference" {
                        (self.footnotes, Part::Footnotes)
                    } else {
                        (self.endnotes, Part::Endnotes)
                    };
                    if let Some(note) = attr(node, "id").and_then(|id| notes.get(id)).copied() {
                        let body = self.nested_blocks(note, part);
                        let reference = self.composer.note(&body);
                        inline.markup(Format::default(), &reference, true);
                    }
                }
                _ => {}
            }
        }
    }

    /// Pictures in a drawing, VML picture or embedded object.
    fn picture(&mut self, node: Node, part: Part, format: Format, inline: &mut Inline) {
        let mut seen = false;
        for blip in node.descendants().filter(|n| matches!(n.tag_name().name(), "blip" | "imagedata")) {
            let Some(id) = attr(blip, "embed").or_else(|| attr(blip, "id")) else { continue };
            let Some((target, false)) = self.rels_for(part).get(id).cloned() else { continue };
            let Some(bytes) = self.package.read(&target) else { continue };
            let Some(path) = self.composer.image(&target, bytes) else { continue };
            // Size from the drawing's extent, in EMU (914400 per inch, 96 px per inch).
            let width = node
                .descendants()
                .find(|n| n.tag_name().name() == "extent")
                .and_then(|e| attr(e, "cx"))
                .and_then(|cx| cx.parse::<u64>().ok())
                .map(|cx| cx / 9525)
                .filter(|&w| w > 0);
            let alt = node
                .descendants()
                .find(|n| n.tag_name().name() == "docPr")
                .and_then(|d| attr(d, "descr"))
                .unwrap_or_default();
            let style = width.map(|w| format!(" style=\"width: {w}px\"")).unwrap_or_default();
            inline.markup(format, &format!("<img src=\"{}\" alt=\"{}\"{style}/>", escape(&path), escape(alt)), true);
            seen = true;
            break;
        }
        // Text boxes: their paragraphs, inline.
        if !seen && let Some(text_box) = node.descendants().find(|n| n.tag_name().name() == "txbxContent") {
            let html = self.nested_blocks(text_box, part);
            if !html.is_empty() {
                inline.markup(Format::default(), &format!("<span class=\"textbox\">{html}</span>"), true);
            }
        }
    }
}

fn alignment(properties: Option<Node>) -> &'static str {
    match properties.and_then(|p| child(p, "jc")).and_then(val) {
        Some("center") => " style=\"text-align: center\"",
        Some("right" | "end") => " style=\"text-align: right\"",
        Some("both" | "distribute") => " style=\"text-align: justify\"",
        _ => "",
    }
}

fn node_text(node: Node) -> String {
    node.descendants().filter(|n| n.tag_name().name() == "t").filter_map(|n| n.text()).collect()
}

/// Links that leave the book open outside it; anything else (scripts, files) is dropped.
pub fn is_safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Content;

    #[test]
    fn reads_a_word_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.docx");
        crate::fixtures::write_docx(&path).unwrap();
        let book = load(&path).unwrap();
        assert_eq!((book.title.as_str(), book.authors.as_str()), ("A Folio Word Sample", "Folio"));
        let toc: Vec<_> = book.toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.as_ref().unwrap().0)).collect();
        assert_eq!(toc, vec![("Opening", 0, 1), ("A detail", 1, 1), ("Closing", 0, 2)]);
        let Content::Reflowable(files) = &book.content else { panic!("reflowable") };
        let read = |p: &str| String::from_utf8(files.read(p).unwrap().1).unwrap();
        let front = read("0001.xhtml");
        assert!(front.contains("<h1 class=\"title\">A Folio Word Sample</h1>"), "{front}");
        let first = read("0002.xhtml");
        assert!(first.contains("Some <b>bold</b> and <i>italic</i> text"), "{first}");
        assert!(first.contains("<ul><li>First point</li><li>Second point</li></ul>"), "{first}");
        assert!(first.contains("<ol><li>Step</li></ol>"), "{first}");
        assert!(first.contains("<td colspan=\"2\"><p>Wide</p></td>"), "{first}");
        assert!(first.contains("<img src=\"images/0001.png\" alt=\"A dot\" style=\"width: 96px\"/>"), "{first}");
        assert!(first.contains("<a href=\"https://example.com/\">a link</a>"), "{first}");
        assert!(first.contains("href=\"0003.xhtml#End\""), "{first}");
        assert!(first.contains("id=\"note-1\"") && first.contains("A footnote."), "{first}");
        assert!(!first.contains("deleted"), "{first}");
        assert!(read("0003.xhtml").contains("<span id=\"End\"></span>"));
        assert_eq!(files.read("images/0001.png").unwrap().0, "image/png");
    }

    #[test]
    fn resolves_relative_part_names() {
        assert_eq!(resolve("word", "media/a.png"), "word/media/a.png");
        assert_eq!(resolve("word", "../customXml/item.xml"), "customXml/item.xml");
        assert_eq!(resolve("word", "/word/media/b.png"), "word/media/b.png");
        assert!(is_safe_url("https://a.b") && !is_safe_url("javascript:alert(1)") && !is_safe_url("file:///c:/x"));
    }
}

//! FictionBook 2 (.fb2, and .fb2.zip or .fbz holding one) as a reflowable
//! book. The XML is turned into XHTML: each top-level section of the main
//! body becomes a document, nested sections become headings with Contents
//! entries, notes bodies form a last document, and the base64 images become
//! files of the book. Links to notes are rewritten to the document that
//! holds them.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

use super::memory::{MemoryBook, decode, escape, xhtml, xml_declared_encoding};
use crate::book::{Content, Loaded};
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

const MAX_FB2: u64 = 256 * 1024 * 1024;

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

/// The FB2 bytes of a file: the file itself, or the .fb2 inside a ZIP.
fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|e| Error::io("The book could not be opened", &e))?;
    let length = file.metadata().map_err(|e| Error::io("The book could not be opened", &e))?.len();
    if length > MAX_FB2 {
        return Err(Error::new(ErrorKind::Unsupported, "FB2 books larger than 256 MB cannot be opened."));
    }
    let mut reader = BufReader::new(file);
    let mut magic = [0u8; 4];
    let read = reader.read(&mut magic).map_err(|e| Error::io("The book could not be opened", &e))?;
    if read == 4 && &magic == b"PK\x03\x04" {
        let file = File::open(path).map_err(|e| Error::io("The book could not be opened", &e))?;
        let mut archive =
            ZipArchive::new(BufReader::new(file)).map_err(|e| damaged(format!("The FB2 archive is damaged: {e}")))?;
        let name = archive
            .file_names()
            .find(|n| n.to_ascii_lowercase().ends_with(".fb2"))
            .map(str::to_owned)
            .ok_or_else(|| damaged("The archive holds no .fb2 book."))?;
        let entry = archive.by_name(&name).map_err(|e| damaged(format!("The FB2 archive is damaged: {e}")))?;
        let mut bytes = Vec::new();
        entry
            .take(MAX_FB2 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| damaged(format!("The FB2 archive is damaged: {e}")))?;
        return Ok(bytes);
    }
    std::fs::read(path).map_err(|e| Error::io("The book could not be opened", &e))
}

fn element<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn elements<'a, 'i>(node: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

fn text_of(node: Node<'_, '_>) -> String {
    let text: Vec<&str> = node.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
    collapse_whitespace(&text.join(" "))
}

struct Writer<'a> {
    /// Element id to the document that holds it.
    homes: HashMap<String, usize>,
    /// Binary id to the file it was saved as.
    images: &'a HashMap<String, String>,
    toc: Vec<TocEntry>,
}

pub fn load(path: &Path) -> Result<Loaded> {
    let bytes = read_bytes(path)?;
    let declared = xml_declared_encoding(&bytes);
    let text = decode(&bytes, declared.as_deref());
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let document = Document::parse_with_options(&text, options)
        .map_err(|e| damaged(format!("The FB2 book is not valid XML: {e}")))?;
    let root = document.root_element();
    if root.tag_name().name() != "FictionBook" {
        return Err(damaged("The file is not a FictionBook (FB2) book."));
    }

    let info = element(root, "description").and_then(|d| element(d, "title-info"));
    let title =
        info.and_then(|i| element(i, "book-title")).map(text_of).filter(|t| !t.is_empty()).unwrap_or_else(|| {
            path.file_stem().map(|s| s.to_string_lossy().trim_end_matches(".fb2").to_owned()).unwrap_or_default()
        });
    let authors: Vec<String> = info
        .map(|i| {
            elements(i, "author")
                .map(|a| {
                    ["first-name", "middle-name", "last-name"]
                        .iter()
                        .filter_map(|n| element(a, n).map(text_of))
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|a| !a.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let language = info.and_then(|i| element(i, "lang")).map(text_of).unwrap_or_default();

    let mut book = MemoryBook::new(None);
    let mut images = HashMap::new();
    for binary in elements(root, "binary") {
        let Some(id) = attribute(binary, "id") else { continue };
        let data: String = binary.text().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).collect();
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()) else { continue };
        let media_type = attribute(binary, "content-type").unwrap_or("image/jpeg");
        let file = format!("images/{}", sanitize(id));
        book.add(&file, media_type, bytes);
        images.insert(id.to_owned(), file);
    }

    // Documents: the main body's title and loose content, each top-level
    // section, then all notes bodies together.
    let bodies: Vec<Node> = elements(root, "body").collect();
    let main = bodies.iter().find(|b| attribute(**b, "name").is_none()).or(bodies.first()).copied();
    let notes: Vec<Node> = bodies.iter().filter(|b| Some(**b) != main).copied().collect();
    let mut documents: Vec<Vec<Node>> = Vec::new();
    if let Some(main) = main {
        let mut front = Vec::new();
        for child in main.children().filter(Node::is_element) {
            if child.tag_name().name() == "section" {
                documents.push(vec![child]);
            } else if documents.is_empty() {
                front.push(child);
            } else {
                documents.last_mut().expect("not empty").push(child);
            }
        }
        if !front.is_empty() {
            documents.insert(0, front);
        }
    }
    let notes_document = (!notes.is_empty()).then(|| {
        documents.push(notes.clone());
        documents.len() - 1
    });
    if documents.is_empty() {
        return Err(damaged("The FB2 book has no text."));
    }

    let mut writer = Writer { homes: HashMap::new(), images: &images, toc: Vec::new() };
    for (index, nodes) in documents.iter().enumerate() {
        for node in nodes {
            for n in node.descendants().filter(Node::is_element) {
                if let Some(id) = attribute(n, "id") {
                    writer.homes.entry(id.to_owned()).or_insert(index);
                }
            }
        }
    }

    // The cover, at the start of the first document.
    let cover = info
        .and_then(|i| element(i, "coverpage"))
        .and_then(|c| element(c, "image"))
        .and_then(|i| attribute(i, "href"))
        .and_then(|h| images.get(h.trim_start_matches('#')));

    let mut spine = Vec::new();
    for (index, nodes) in documents.iter().enumerate() {
        let mut body = String::new();
        if index == 0
            && let Some(cover) = cover
        {
            body.push_str(&format!("<div class=\"image\"><img src=\"{}\" alt=\"\"/></div>\n", escape(cover)));
        }
        if Some(index) == notes_document {
            body.push_str("<div class=\"notes\">\n");
            for notes_body in nodes {
                writer.block_children(*notes_body, index, 1, &mut body, false);
            }
            body.push_str("</div>\n");
        } else {
            for node in nodes {
                writer.block(*node, index, 0, &mut body, true);
            }
        }
        let path = format!("{:04}.xhtml", index + 1);
        let document = xhtml(&title, &language, "fb2", &body);
        let size = document.len() as u64;
        book.add(&path, "application/xhtml+xml", document.into_bytes());
        spine.push(SpineItem { path, size });
    }
    if let Some(index) = notes_document
        && !writer.toc.iter().any(|e| e.target.as_ref().is_some_and(|t| t.0 == index as u32))
    {
        writer.toc.push(TocEntry { title: "Notes".into(), depth: 0, target: Some((index as u32, String::new())) });
    }
    Ok(Loaded {
        title,
        authors: authors.join(", "),
        language,
        right_to_left: false,
        pages: Vec::new(),
        spine,
        toc: writer.toc,
        content: Content::Reflowable(Arc::new(book)),
    })
}

/// A file name made from a binary id.
fn sanitize(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect()
}

impl Writer<'_> {
    fn id_attribute(node: Node<'_, '_>) -> String {
        attribute(node, "id").map(|id| format!(" id=\"{}\"", escape(id))).unwrap_or_default()
    }

    fn block_children(&mut self, node: Node<'_, '_>, doc: usize, depth: u32, out: &mut String, toc: bool) {
        for child in node.children().filter(Node::is_element) {
            self.block(child, doc, depth, out, toc);
        }
    }

    /// A block element. `depth` is the section nesting; `toc` whether its
    /// section titles go in Contents (not for notes).
    fn block(&mut self, node: Node<'_, '_>, doc: usize, depth: u32, out: &mut String, toc: bool) {
        let id = Self::id_attribute(node);
        match node.tag_name().name() {
            "section" => {
                let anchor = attribute(node, "id")
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("folio-section-{}", node.id().get()));
                if let Some(title) = element(node, "title") {
                    let text = text_of(title);
                    if toc && !text.is_empty() {
                        let fragment = if depth == 0 { String::new() } else { anchor.clone() };
                        self.toc.push(TocEntry { title: text, depth, target: Some((doc as u32, fragment)) });
                    }
                }
                out.push_str(&format!("<section id=\"{}\">\n", escape(&anchor)));
                for child in node.children().filter(Node::is_element) {
                    if child.tag_name().name() == "title" {
                        let level = (depth + 1).min(6);
                        out.push_str(&format!("<h{level} class=\"title\">"));
                        let lines: Vec<String> = elements(child, "p").map(|p| self.inline_children(p)).collect();
                        out.push_str(&lines.join("<br/>"));
                        out.push_str(&format!("</h{level}>\n"));
                    } else {
                        self.block(child, doc, depth + 1, out, toc);
                    }
                }
                out.push_str("</section>\n");
            }
            "title" => {
                out.push_str("<div class=\"title\">");
                self.block_children(node, doc, depth, out, toc);
                out.push_str("</div>\n");
            }
            "p" => out.push_str(&format!("<p{id}>{}</p>\n", self.inline_children(node))),
            "subtitle" => out.push_str(&format!("<p class=\"subtitle\"{id}>{}</p>\n", self.inline_children(node))),
            "text-author" => {
                out.push_str(&format!("<p class=\"text-author\"{id}>{}</p>\n", self.inline_children(node)))
            }
            "empty-line" => out.push_str("<p class=\"empty\">&#160;</p>\n"),
            "epigraph" => self.wrap("blockquote", "epigraph", node, doc, depth, out, toc),
            "cite" => self.wrap("blockquote", "cite", node, doc, depth, out, toc),
            "annotation" => self.wrap("div", "annotation", node, doc, depth, out, toc),
            "poem" => self.wrap("div", "poem", node, doc, depth, out, toc),
            "stanza" => self.wrap("div", "stanza", node, doc, depth, out, toc),
            "v" => out.push_str(&format!("<p class=\"verse\"{id}>{}</p>\n", self.inline_children(node))),
            "image" => out.push_str(&format!("<div class=\"image\"{id}>{}</div>\n", self.image(node))),
            "table" => {
                out.push_str("<table>\n");
                for row in elements(node, "tr") {
                    out.push_str("<tr>");
                    for cell in row.children().filter(Node::is_element) {
                        let tag = if cell.tag_name().name() == "th" { "th" } else { "td" };
                        out.push_str(&format!("<{tag}>{}</{tag}>", self.inline_children(cell)));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
            _ => self.block_children(node, doc, depth, out, toc),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn wrap(
        &mut self,
        tag: &str,
        class: &str,
        node: Node<'_, '_>,
        doc: usize,
        depth: u32,
        out: &mut String,
        toc: bool,
    ) {
        out.push_str(&format!("<{tag} class=\"{class}\"{}>\n", Self::id_attribute(node)));
        self.block_children(node, doc, depth, out, toc);
        out.push_str(&format!("</{tag}>\n"));
    }

    fn image(&self, node: Node<'_, '_>) -> String {
        attribute(node, "href")
            .and_then(|h| self.images.get(h.trim_start_matches('#')))
            .map(|file| {
                format!("<img src=\"{}\" alt=\"{}\"/>", escape(file), escape(attribute(node, "alt").unwrap_or("")))
            })
            .unwrap_or_default()
    }

    fn inline_children(&self, node: Node<'_, '_>) -> String {
        node.children().map(|c| self.inline(c)).collect()
    }

    fn inline(&self, node: Node<'_, '_>) -> String {
        if node.is_text() {
            return escape(node.text().unwrap_or_default());
        }
        if !node.is_element() {
            return String::new();
        }
        let inner = || self.inline_children(node);
        match node.tag_name().name() {
            "strong" => format!("<strong>{}</strong>", inner()),
            "emphasis" => format!("<em>{}</em>", inner()),
            "strikethrough" => format!("<s>{}</s>", inner()),
            "sub" => format!("<sub>{}</sub>", inner()),
            "sup" => format!("<sup>{}</sup>", inner()),
            "code" => format!("<code>{}</code>", inner()),
            "image" => self.image(node),
            "a" => {
                let href = attribute(node, "href").unwrap_or_default();
                let target = match href.strip_prefix('#') {
                    Some(id) => match self.homes.get(id) {
                        Some(doc) => format!("{:04}.xhtml#{}", doc + 1, id),
                        None => String::new(),
                    },
                    None => href.to_owned(),
                };
                let text = inner();
                let text = if attribute(node, "type") == Some("note") { format!("<sup>{text}</sup>") } else { text };
                if target.is_empty() { text } else { format!("<a href=\"{}\">{text}</a>", escape(&target)) }
            }
            _ => inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = r##"<?xml version="1.0" encoding="windows-1251"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
 <description><title-info>
  <author><first-name>Ада</first-name><last-name>Writer</last-name></author>
  <book-title>Sample FB2</book-title><lang>ru</lang>
  <coverpage><image l:href="#cover.png"/></coverpage>
 </title-info></description>
 <body>
  <title><p>Sample FB2</p></title>
  <section id="ch1"><title><p>Chapter One</p></title>
   <epigraph><p>An epigraph.</p><text-author>Someone</text-author></epigraph>
   <p>First <emphasis>paragraph</emphasis> with a note<a l:href="#n1" type="note">1</a>.</p>
   <section><title><p>A section</p></title><p>Nested.</p>
    <poem><stanza><v>Line one</v><v>Line two</v></stanza></poem></section>
  </section>
  <section><title><p>Chapter Two</p></title><p>Second.</p></section>
 </body>
 <body name="notes"><section id="n1"><title><p>1</p></title><p>The note.</p></section></body>
 <binary id="cover.png" content-type="image/png">iVBORw0KGgo=</binary>
</FictionBook>"##;

    fn write_book(dir: &Path) -> std::path::PathBuf {
        // Encode the Cyrillic name in Windows-1251, as declared.
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(BOOK);
        let path = dir.join("sample.fb2");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_an_fb2_book() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load(&write_book(dir.path())).unwrap();
        assert_eq!(
            (loaded.title.as_str(), loaded.authors.as_str(), loaded.language.as_str()),
            ("Sample FB2", "Ада Writer", "ru")
        );
        // Front matter, two chapters, notes.
        assert_eq!(loaded.spine.len(), 4);
        let toc: Vec<(&str, u32)> = loaded.toc.iter().map(|e| (e.title.as_str(), e.depth)).collect();
        assert_eq!(toc, [("Chapter One", 0), ("A section", 1), ("Chapter Two", 0), ("Notes", 0)]);
        let Content::Reflowable(book) = &loaded.content else { panic!() };
        let first = String::from_utf8(book.read(&loaded.spine[0].path).unwrap().1).unwrap();
        assert!(first.contains("<img src=\"images/cover.png\""), "{first}");
        let chapter = String::from_utf8(book.read(&loaded.spine[1].path).unwrap().1).unwrap();
        assert!(chapter.contains("<em>paragraph</em>"), "{chapter}");
        assert!(chapter.contains("<a href=\"0004.xhtml#n1\"><sup>1</sup></a>"), "{chapter}");
        assert!(chapter.contains("<p class=\"verse\">Line one</p>"), "{chapter}");
        assert!(chapter.contains("class=\"epigraph\""), "{chapter}");
        assert!(roxmltree::Document::parse(&chapter.replace("<!DOCTYPE html>", "")).is_ok(), "well-formed XHTML");
        assert_eq!(book.read("images/cover.png").unwrap().0, "image/png");
    }

    #[test]
    fn reads_a_zipped_fb2() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.fbz");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("sample.fb2", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&std::fs::read(write_book(dir.path())).unwrap()).unwrap();
        zip.finish().unwrap();
        assert_eq!(load(&path).unwrap().title, "Sample FB2");
    }
}

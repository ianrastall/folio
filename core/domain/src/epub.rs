//! EPUB 2 and 3: the package (metadata, manifest, spine), the table of
//! contents (EPUB 3 navigation document or EPUB 2 NCX) and access to every
//! file in the archive. Rendering is the shell's: it shows the spine items in
//! a browser view and asks for their resources through [`Epub::read`].

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Mutex;

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

use crate::browse::Fact;
use crate::paths::{is_external, parent, percent_decode, resolve, split_fragment};
use crate::text::{collapse_whitespace, decode_xml};
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

/// Largest single file read from a book.
const MAX_RESOURCE: u64 = 256 * 1024 * 1024;
/// Largest package, navigation or container document parsed.
const MAX_DOCUMENT: u64 = 32 * 1024 * 1024;
/// Deepest table of contents followed; deeper levels are flattened into this one.
const MAX_DEPTH: u32 = 16;
const MAX_TOC: usize = 20_000;

pub struct Epub {
    archive: Mutex<ZipArchive<BufReader<File>>>,
    /// Lower-cased archive path to the path as stored, for references whose case differs.
    names: HashMap<String, String>,
    media_types: HashMap<String, String>,
    pub title: String,
    pub authors: String,
    pub language: String,
    pub right_to_left: bool,
    pub spine: Vec<SpineItem>,
    pub toc: Vec<TocEntry>,
    pub(crate) facts: Vec<Fact>,
}

struct ManifestItem {
    path: String,
    media_type: String,
    properties: String,
}

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

fn parse(text: &str) -> Result<Document<'_>> {
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    Document::parse_with_options(text, options)
        .map_err(|e| damaged(format!("A file in the book is not valid XML: {e}")))
}

fn elements<'a, 'input>(node: Node<'a, 'input>, name: &'a str) -> impl Iterator<Item = Node<'a, 'input>> + 'a {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn descendant<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.descendants().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn text_of(node: Node<'_, '_>) -> String {
    let mut text = String::new();
    for n in node.descendants().filter(|n| n.is_text()) {
        text.push_str(n.text().unwrap_or_default());
        text.push(' ');
    }
    collapse_whitespace(&text)
}

/// The value of an attribute by local name, in any namespace.
fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

impl Epub {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(|e| Error::io("The book could not be opened", &e))?;
        let archive = ZipArchive::new(BufReader::new(file))
            .map_err(|e| damaged(format!("The file is not a valid EPUB: it is not a readable ZIP archive ({e}).")))?;
        let names = archive.file_names().map(|n| (n.to_lowercase(), n.to_owned())).collect();
        let mut book = Self {
            archive: Mutex::new(archive),
            names,
            media_types: HashMap::new(),
            title: String::new(),
            authors: String::new(),
            language: String::new(),
            right_to_left: false,
            spine: Vec::new(),
            toc: Vec::new(),
            facts: Vec::new(),
        };
        book.refuse_drm()?;
        let package_path = book.package_path()?;
        book.read_package(&package_path)?;
        if book.title.is_empty() {
            book.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        Ok(book)
    }

    /// One file from the archive, with its media type.
    pub fn read(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let bytes = self.read_bytes(path, MAX_RESOURCE)?;
        let media_type =
            self.media_types.get(&path.to_lowercase()).cloned().unwrap_or_else(|| guess_media_type(path).to_owned());
        Ok((media_type, bytes))
    }

    fn stored_name(&self, path: &str) -> Option<&str> {
        self.names.get(&path.to_lowercase()).map(String::as_str)
    }

    fn read_bytes(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let path = path.trim_start_matches('/');
        let Some(name) = self.stored_name(path) else {
            return Err(Error::new(ErrorKind::NotFound, format!("The book has no file named {path}.")));
        };
        let mut archive = self.archive.lock().unwrap_or_else(|e| e.into_inner());
        let entry =
            archive.by_name(name).map_err(|e| damaged(format!("{path} could not be read from the book: {e}")))?;
        if entry.size() > limit {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("{path} is too large to read ({} bytes).", entry.size()),
            ));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
        entry
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| damaged(format!("{path} could not be read from the book: {e}")))?;
        if bytes.len() as u64 > limit {
            return Err(Error::new(ErrorKind::Unsupported, format!("{path} is too large to read.")));
        }
        Ok(bytes)
    }

    fn read_text(&self, path: &str) -> Result<String> {
        Ok(decode_xml(&self.read_bytes(path, MAX_DOCUMENT)?))
    }

    fn entry_size(&self, path: &str) -> u64 {
        let Some(name) = self.stored_name(path) else { return 0 };
        let mut archive = self.archive.lock().unwrap_or_else(|e| e.into_inner());
        archive.by_name(name).map_or(0, |e| e.size())
    }

    /// Books with publisher DRM cannot be read; font obfuscation alone is fine.
    /// Books with DRM are refused with the scheme named; font obfuscation alone is fine.
    fn refuse_drm(&self) -> Result<()> {
        let optional = |path: &str| self.stored_name(path).and_then(|_| self.read_text(path).ok());
        let names: Vec<&str> = self.names.values().map(String::as_str).collect();
        let encryption = optional("META-INF/encryption.xml");
        let rights = optional("META-INF/rights.xml");
        match crate::drm::in_package(&names, encryption.as_deref(), rights.as_deref()) {
            Some(drm) => Err(drm.error()),
            None => Ok(()),
        }
    }

    /// The package document named by META-INF/container.xml, or the first .opf in the archive.
    fn package_path(&self) -> Result<String> {
        if self.stored_name("META-INF/container.xml").is_some() {
            let text = self.read_text("META-INF/container.xml")?;
            let document = parse(&text)?;
            let rootfiles: Vec<Node> =
                document.descendants().filter(|n| n.is_element() && n.tag_name().name() == "rootfile").collect();
            let chosen = rootfiles
                .iter()
                .find(|n| attribute(**n, "media-type") == Some("application/oebps-package+xml"))
                .or(rootfiles.first());
            if let Some(path) = chosen.and_then(|n| attribute(*n, "full-path")) {
                let path = resolve("", &percent_decode(path));
                if self.stored_name(&path).is_some() {
                    return Ok(path);
                }
            }
        }
        let mut packages: Vec<&String> = self.names.values().filter(|n| n.to_lowercase().ends_with(".opf")).collect();
        packages.sort();
        packages
            .first()
            .map(|p| (*p).clone())
            .ok_or_else(|| damaged("The file is not a valid EPUB: it has no package document."))
    }

    fn read_package(&mut self, package_path: &str) -> Result<()> {
        let text = self.read_text(package_path)?;
        let document = parse(&text)?;
        let package = document.root_element();
        let base = parent(package_path).to_owned();

        if let Some(version) = attribute(package, "version").filter(|s| !s.is_empty()) {
            self.facts.push(Fact::new("EPUB version", version));
        }
        if let Some(metadata) = child(package, "metadata") {
            self.title = elements(metadata, "title").map(text_of).find(|t| !t.is_empty()).unwrap_or_default();
            let authors: Vec<String> = elements(metadata, "creator").map(text_of).filter(|t| !t.is_empty()).collect();
            self.authors = authors.join(", ");
            self.language = elements(metadata, "language").map(text_of).next().unwrap_or_default();
            for (tag, label) in [("publisher", "Publisher"), ("date", "Date")] {
                if let Some(value) = elements(metadata, tag).map(text_of).find(|value| !value.is_empty()) {
                    self.facts.push(Fact::new(label, value));
                }
            }
            let identifier = attribute(package, "unique-identifier")
                .and_then(|id| elements(metadata, "identifier").find(|n| attribute(*n, "id") == Some(id)))
                .or_else(|| child(metadata, "identifier"));
            if let Some(value) = identifier.map(text_of).filter(|value| !value.is_empty()) {
                self.facts.push(Fact::new("Identifier", value));
            }
        }

        let mut manifest: HashMap<String, ManifestItem> = HashMap::new();
        if let Some(node) = child(package, "manifest") {
            for item in elements(node, "item") {
                let (Some(id), Some(href)) = (attribute(item, "id"), attribute(item, "href")) else { continue };
                let path = resolve(&base, &percent_decode(split_fragment(href).0));
                let media_type = attribute(item, "media-type").unwrap_or_else(|| guess_media_type(&path)).to_owned();
                self.media_types.insert(path.to_lowercase(), media_type.clone());
                let properties = attribute(item, "properties").unwrap_or_default().to_owned();
                manifest.insert(id.to_owned(), ManifestItem { path, media_type, properties });
            }
        }

        let media = manifest.values().map(|item| item.media_type.as_str());
        self.facts.push(Fact::new("Pictures", media.clone().filter(|m| m.starts_with("image/")).count()));
        self.facts.push(Fact::new(
            "Embedded fonts",
            media
                .filter(|m| {
                    m.starts_with("font/")
                        || matches!(
                            *m,
                            "application/vnd.ms-opentype"
                                | "application/font-sfnt"
                                | "application/font-woff"
                                | "application/x-font-ttf"
                        )
                })
                .count(),
        ));

        let spine_node = child(package, "spine");
        let mut linear = Vec::new();
        let mut auxiliary = Vec::new();
        if let Some(spine) = spine_node {
            self.right_to_left = attribute(spine, "page-progression-direction") == Some("rtl");
            for itemref in elements(spine, "itemref") {
                let Some(item) = attribute(itemref, "idref").and_then(|id| manifest.get(id)) else { continue };
                if self.stored_name(&item.path).is_none() {
                    continue;
                }
                // Non-linear items (notes, answers) are reachable by links; they
                // are read after the linear ones so paging never lands on them first.
                if attribute(itemref, "linear") == Some("no") { &mut auxiliary } else { &mut linear }
                    .push(item.path.clone());
            }
        }
        linear.extend(auxiliary);
        if linear.is_empty() {
            return Err(damaged("The book has nothing to read: its spine lists no content documents."));
        }
        self.spine = linear.into_iter().map(|path| SpineItem { size: self.entry_size(&path).max(1), path }).collect();

        // EPUB 3 navigation document first; the EPUB 2 NCX otherwise.
        let nav = manifest.values().find(|i| i.properties.split_whitespace().any(|p| p == "nav"));
        if let Some(nav) = nav {
            self.toc = self.read_nav(&nav.path).unwrap_or_default();
        }
        if self.toc.is_empty() {
            let ncx = spine_node
                .and_then(|s| attribute(s, "toc"))
                .and_then(|id| manifest.get(id))
                .or_else(|| manifest.values().find(|i| i.media_type == "application/x-dtbncx+xml"));
            if let Some(ncx) = ncx {
                self.toc = self.read_ncx(&ncx.path).unwrap_or_default();
            }
        }
        Ok(())
    }

    /// The spine index and fragment that a reference in `document` points to.
    fn target(&self, document: &str, href: &str) -> Option<(u32, String)> {
        if is_external(href) {
            return None;
        }
        let (path, fragment) = split_fragment(href);
        let resolved =
            if path.is_empty() { document.to_owned() } else { resolve(parent(document), &percent_decode(path)) };
        let index = self.spine.iter().position(|s| s.path.eq_ignore_ascii_case(&resolved))?;
        Some((u32::try_from(index).ok()?, percent_decode(fragment)))
    }

    fn read_nav(&self, path: &str) -> Result<Vec<TocEntry>> {
        let text = self.read_text(path)?;
        let document = parse(&text)?;
        let navs: Vec<Node> =
            document.descendants().filter(|n| n.is_element() && n.tag_name().name() == "nav").collect();
        let toc_nav = navs
            .iter()
            .find(|n| attribute(**n, "type").is_some_and(|t| t.split_whitespace().any(|w| w == "toc")))
            .or(navs.first());
        let mut entries = Vec::new();
        if let Some(list) = toc_nav.and_then(|n| descendant(*n, "ol")) {
            self.walk_nav_list(path, list, 0, &mut entries);
        }
        Ok(entries)
    }

    fn walk_nav_list(&self, document: &str, list: Node<'_, '_>, depth: u32, entries: &mut Vec<TocEntry>) {
        for item in elements(list, "li") {
            if entries.len() >= MAX_TOC {
                return;
            }
            let label = item.children().find(|n| n.is_element() && matches!(n.tag_name().name(), "a" | "span"));
            if let Some(label) = label {
                let title = text_of(label);
                let target = attribute(label, "href").and_then(|href| self.target(document, href));
                if !title.is_empty() || target.is_some() {
                    entries.push(TocEntry { title, depth, target });
                }
            }
            for sublist in elements(item, "ol") {
                self.walk_nav_list(document, sublist, (depth + 1).min(MAX_DEPTH), entries);
            }
        }
    }

    fn read_ncx(&self, path: &str) -> Result<Vec<TocEntry>> {
        let text = self.read_text(path)?;
        let document = parse(&text)?;
        let mut entries = Vec::new();
        if let Some(map) = descendant(document.root_element(), "navMap") {
            self.walk_nav_points(path, map, 0, &mut entries);
        }
        Ok(entries)
    }

    fn walk_nav_points(&self, document: &str, parent_node: Node<'_, '_>, depth: u32, entries: &mut Vec<TocEntry>) {
        for point in elements(parent_node, "navPoint") {
            if entries.len() >= MAX_TOC {
                return;
            }
            let title = child(point, "navLabel").map(text_of).unwrap_or_default();
            let target =
                child(point, "content").and_then(|c| attribute(c, "src")).and_then(|src| self.target(document, src));
            if !title.is_empty() || target.is_some() {
                entries.push(TocEntry { title, depth, target });
            }
            self.walk_nav_points(document, point, (depth + 1).min(MAX_DEPTH), entries);
        }
    }
}

/// The media type for a file the manifest does not describe.
pub fn guess_media_type(path: &str) -> &'static str {
    let extension = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match extension.as_str() {
        "xhtml" | "xht" => "application/xhtml+xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "js" => "text/javascript",
        "xml" | "opf" | "ncx" => "application/xml",
        "mp3" => "audio/mpeg",
        "mp4" | "m4v" => "video/mp4",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn reads_an_epub3_book() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Epub3).unwrap();
        let book = Epub::open(&path).unwrap();
        assert_eq!(book.title, "A Sample Book");
        assert_eq!(book.authors, "Ada Writer, Ben Writer");
        assert_eq!(book.language, "en");
        assert_eq!(book.spine.len(), 3);
        assert_eq!(book.spine[0].path, "OEBPS/text/chapter 1.xhtml");
        // The non-linear notes come after the linear chapters.
        assert_eq!(book.spine[2].path, "OEBPS/text/notes.xhtml");
        let titles: Vec<(&str, u32)> = book.toc.iter().map(|e| (e.title.as_str(), e.depth)).collect();
        assert_eq!(titles, [("Chapter One", 0), ("A section", 1), ("Chapter Two", 0)]);
        assert_eq!(book.toc[1].target, Some((0, "section".into())));
        assert_eq!(book.toc[2].target, Some((1, String::new())));

        let (media_type, bytes) = book.read("OEBPS/styles/book.css").unwrap();
        assert_eq!(media_type, "text/css");
        assert!(!bytes.is_empty());
        // References may differ in case from the stored name.
        assert!(book.read("oebps/STYLES/book.css").is_ok());
        assert_eq!(book.read("OEBPS/missing.png").unwrap_err().kind, ErrorKind::NotFound);
    }

    #[test]
    fn reads_an_epub2_book_with_an_ncx() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Epub2).unwrap();
        let book = Epub::open(&path).unwrap();
        let titles: Vec<&str> = book.toc.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Chapter One", "A section", "Chapter Two"]);
        assert_eq!(book.toc[1].depth, 1);
    }

    #[test]
    fn refuses_drm_but_not_font_obfuscation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drm.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::Drm).unwrap();
        let error = Epub::open(&path).err().unwrap();
        assert_eq!((error.kind, error.drm), (ErrorKind::Drm, Some(crate::Drm::Adobe)));

        let path = dir.path().join("fonts.epub");
        fixtures::write_epub(&path, fixtures::EpubStyle::ObfuscatedFonts).unwrap();
        assert!(Epub::open(&path).is_ok());
    }

    #[test]
    fn rejects_what_is_not_an_epub() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.epub");
        std::fs::write(&path, b"plain text").unwrap();
        assert_eq!(Epub::open(&path).err().unwrap().kind, ErrorKind::Damaged);
        assert_eq!(Epub::open(&dir.path().join("absent.epub")).err().unwrap().kind, ErrorKind::NotFound);
    }
}

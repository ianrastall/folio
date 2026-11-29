//! A reflowable book built in memory: the XHTML documents, stylesheet and
//! images an adapter makes from a non-EPUB file, served like the files of an
//! EPUB. A book may also read files from its own folder (the images of an
//! HTML or Markdown file), but never from outside that folder.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use encoding_rs::Encoding;

use crate::book::Resources;
use crate::epub::guess_media_type;
use crate::{Error, ErrorKind, Result};

/// Largest file read from a book's folder.
const MAX_FOLDER_FILE: u64 = 256 * 1024 * 1024;

pub struct MemoryBook {
    /// Lower-cased path to (media type, bytes).
    files: HashMap<String, (String, Arc<Vec<u8>>)>,
    folder: Option<PathBuf>,
}

impl MemoryBook {
    /// `folder`: where files not added in memory are read from, if anywhere.
    pub fn new(folder: Option<PathBuf>) -> Self {
        let mut book = Self { files: HashMap::new(), folder };
        book.add(STYLESHEET_PATH, "text/css", STYLESHEET.as_bytes().to_vec());
        book
    }

    pub fn add(&mut self, path: &str, media_type: &str, bytes: Vec<u8>) {
        self.files.insert(path.to_lowercase(), (media_type.to_owned(), Arc::new(bytes)));
    }

    pub fn size(&self, path: &str) -> u64 {
        self.files.get(&path.to_lowercase()).map_or(0, |(_, b)| b.len() as u64)
    }
}

impl Resources for MemoryBook {
    fn read(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let path = path.trim_start_matches('/');
        if let Some((media_type, bytes)) = self.files.get(&path.to_lowercase()) {
            return Ok((media_type.clone(), bytes.as_ref().clone()));
        }
        let missing = || Error::new(ErrorKind::NotFound, format!("The book has no file named {path}."));
        let folder = self.folder.as_ref().ok_or_else(missing)?;
        // Only plain names below the folder: no drive, root, "." or "..".
        let relative = Path::new(path);
        if relative.as_os_str().is_empty() || !relative.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(missing());
        }
        let full = folder.join(relative);
        let metadata = std::fs::metadata(&full).map_err(|_| missing())?;
        if !metadata.is_file() || metadata.len() > MAX_FOLDER_FILE {
            return Err(missing());
        }
        let bytes = std::fs::read(&full).map_err(|e| Error::io("A file of the book could not be read", &e))?;
        Ok((guess_media_type(path).to_owned(), bytes))
    }
}

pub const STYLESHEET_PATH: &str = "folio.css";

/// Typography for books Folio converts; the reader's own settings (font,
/// size, colors) still apply on top.
pub const STYLESHEET: &str = "\
p { margin: 0 0 0.75em; }
h1, h2, h3 { text-align: center; margin: 1em 0 0.75em; }
h4, h5, h6 { margin: 1em 0 0.5em; }
.verse { white-space: pre-line; margin: 0 0 0.75em 2em; }
blockquote { margin: 1em 2em; }
pre { white-space: pre-wrap; }
img { max-width: 100%; }
.fb2 p { text-indent: 1.5em; margin: 0; }
.fb2 .title p, .fb2 .subtitle, .fb2 .image, .fb2 .text-author, .fb2 .notes p, .fb2 .stanza p { text-indent: 0; }
.fb2 .title p { text-align: center; font-weight: bold; }
.fb2 .subtitle { text-align: center; font-weight: bold; margin: 1em 0; }
.fb2 .image { text-align: center; margin: 1em 0; }
.fb2 .empty { margin: 0; }
.fb2 .epigraph { margin: 1em 0 1em 30%; font-style: italic; }
.fb2 .text-author { text-align: right; font-style: normal; }
.fb2 .poem { margin: 1em 0 1em 2em; }
.fb2 .stanza { margin-bottom: 1em; }
.fb2 .notes section { margin-bottom: 1em; }
.doc table { border-collapse: collapse; margin: 1em 0; }
.doc td { border: 1px solid color-mix(in srgb, currentColor 35%, transparent); padding: 0.2em 0.5em; vertical-align: top; }
.doc td p, .doc li p { margin: 0; }
.doc li.nested { list-style: none; }
.doc .title { text-align: center; }
.doc .subtitle { text-align: center; font-style: italic; }
.doc .textbox { display: block; margin: 0.5em 0; padding: 0 0.75em; border-left: 3px solid color-mix(in srgb, currentColor 35%, transparent); }
.doc .notes { font-size: 0.9em; }
.doc .note { margin: 0 0 0.5em; }
.doc .note p { display: inline; margin: 0; }
.doc .noteref, .doc .noteback { text-decoration: none; }
";

/// Escapes text for XHTML content and attribute values.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Characters XML does not allow.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// A complete XHTML document using the generated stylesheet.
pub fn xhtml(title: &str, language: &str, body_class: &str, body: &str) -> String {
    let lang =
        if language.is_empty() { String::new() } else { format!(" lang=\"{0}\" xml:lang=\"{0}\"", escape(language)) };
    let class = if body_class.is_empty() { String::new() } else { format!(" class=\"{body_class}\"") };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"{lang}>\n\
         <head><meta charset=\"utf-8\"/><title>{}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"{STYLESHEET_PATH}\"/></head>\n\
         <body{class}>\n{body}\n</body>\n</html>\n",
        escape(title)
    )
}

/// Decodes text whose encoding may be marked by a BOM or declared (an XML
/// declaration or HTML meta tag), and otherwise is guessed: UTF-8 when it is
/// valid, else the most likely legacy encoding for the bytes.
pub fn decode(bytes: &[u8], declared: Option<&str>) -> String {
    if let Some((encoding, bom)) = Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[bom..]).0.into_owned();
    }
    if let Some(encoding) = declared.and_then(|label| Encoding::for_label(label.trim().as_bytes())) {
        // A declared UTF-16 in a file without a BOM is almost always wrong.
        if encoding != encoding_rs::UTF_16LE && encoding != encoding_rs::UTF_16BE {
            return encoding.decode_without_bom_handling(bytes).0.into_owned();
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    detector.guess(None, true).decode_without_bom_handling(bytes).0.into_owned()
}

/// The `encoding` of an XML declaration at the start of the bytes.
pub fn xml_declared_encoding(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned();
    let declaration = head.strip_prefix("\u{feff}").unwrap_or(&head);
    let end = declaration.find("?>")?;
    let declaration = &declaration[..end];
    let at = declaration.find("encoding")?;
    let rest = declaration[at + "encoding".len()..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    value.find(quote).map(|end| value[..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_by_bom_declaration_or_guess() {
        assert_eq!(decode("caf\u{e9}".as_bytes(), None), "café");
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'h', b'i'], None), "hi");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0], None), "hi");
        // Windows-1252 é, not valid UTF-8.
        assert_eq!(decode(b"caf\xe9 au lait", None), "café au lait");
        // Declared Windows-1251.
        assert_eq!(decode(b"\xcf\xf0\xe8\xe2\xe5\xf2", Some("windows-1251")), "Привет");
        assert_eq!(
            xml_declared_encoding(b"<?xml version=\"1.0\" encoding='windows-1251'?><a/>").as_deref(),
            Some("windows-1251")
        );
        assert_eq!(xml_declared_encoding(b"<?xml version=\"1.0\"?><a/>"), None);
    }

    #[test]
    fn serves_memory_then_folder_and_never_outside_it() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("book");
        std::fs::create_dir_all(inner.join("images")).unwrap();
        std::fs::write(inner.join("images/a.png"), b"png").unwrap();
        std::fs::write(dir.path().join("secret.txt"), b"secret").unwrap();
        let mut book = MemoryBook::new(Some(inner.clone()));
        book.add("0001.xhtml", "application/xhtml+xml", b"<html/>".to_vec());
        assert_eq!(book.read("0001.XHTML").unwrap().0, "application/xhtml+xml");
        assert_eq!(book.read("folio.css").unwrap().0, "text/css");
        assert_eq!(book.read("images/a.png").unwrap(), ("image/png".into(), b"png".to_vec()));
        for escape in ["../secret.txt", "images/../../secret.txt", "C:/Windows/win.ini", "/secret.txt", ""] {
            assert_eq!(book.read(escape).unwrap_err().kind, ErrorKind::NotFound, "{escape}");
        }
        assert_eq!(escape("a<b & \"c\"\u{1}"), "a&lt;b &amp; &quot;c&quot;");
    }
}

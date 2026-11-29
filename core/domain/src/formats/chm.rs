//! Compiled HTML Help (CHM) as a reflowable book, read with libchm.
//!
//! The pages are the help file's own HTML, served from the archive as the
//! reader asks for them. The reading order and Contents come from the
//! table of contents (`.hhc`); the title and the language come from the
//! `#SYSTEM` file. Pages are decoded by their declared character set, else
//! as UTF-8 when valid, else by the help file's language, and served as
//! UTF-8. Scripts in pages do not run.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use encoding_rs::Encoding;
use libchm::{ChmFile, EntrySel};

use crate::book::{Content, Loaded, Resources};
use crate::epub::guess_media_type;
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

/// Largest file read from the archive.
const MAX_ENTRY: u64 = 128 * 1024 * 1024;

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

pub fn load(path: &Path) -> Result<Loaded> {
    let mut file = ChmFile::open(path).map_err(|e| damaged(format!("The help file could not be read: {e}.")))?;
    let entries = file
        .entries(EntrySel::NORMAL | EntrySel::FILES)
        .map_err(|e| damaged(format!("The help file's directory could not be read: {e}.")))?;
    // Lower-cased path without the leading "/" → (path as stored, length).
    let files: HashMap<String, (String, u64)> =
        entries.iter().map(|e| (e.path.trim_start_matches('/').to_lowercase(), (e.path.clone(), e.length))).collect();

    let system = file.read_path("/#SYSTEM").map(|b| System::parse(&b)).unwrap_or_default();
    let encoding = system.lcid.map(code_page_encoding).unwrap_or(encoding_rs::WINDOWS_1252);

    let contents =
        system.contents.as_deref().map(normalize).filter(|c| files.contains_key(&c.to_lowercase())).or_else(|| {
            let mut hhc: Vec<&String> = files.keys().filter(|k| k.ends_with(".hhc")).collect();
            hhc.sort();
            hhc.first().map(|k| (*k).clone())
        });
    let sitemap = contents
        .and_then(|c| read_entry(&mut file, &files, &c))
        .map(|bytes| parse_sitemap(&decode_html(&bytes, encoding), encoding))
        .unwrap_or_default();

    let mut spine: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |path: &str, spine: &mut Vec<String>| {
        let key = path.to_lowercase();
        if files.contains_key(&key) && is_page(&key) && seen.insert(key) {
            spine.push(path.to_owned());
        }
    };
    if let Some(topic) = system.default_topic.as_deref().map(normalize) {
        add(&topic, &mut spine);
    }
    for entry in &sitemap {
        if let Some((local, _)) = &entry.local {
            add(local, &mut spine);
        }
    }
    if spine.len() <= 1 {
        let mut pages: Vec<&String> = files.keys().filter(|k| is_page(k)).collect();
        pages.sort();
        for page in pages {
            let stored = files[page].0.trim_start_matches('/').to_owned();
            add(&stored, &mut spine);
        }
    }
    if spine.is_empty() {
        return Err(damaged("The help file has no pages."));
    }
    let index: HashMap<String, u32> = spine.iter().enumerate().map(|(i, p)| (p.to_lowercase(), i as u32)).collect();
    let toc = sitemap
        .iter()
        .filter(|e| !e.name.is_empty())
        .map(|e| TocEntry {
            title: e.name.clone(),
            depth: e.depth,
            target: e
                .local
                .as_ref()
                .and_then(|(local, anchor)| index.get(&local.to_lowercase()).map(|&i| (i, anchor.clone()))),
        })
        .collect();
    let spine = spine
        .iter()
        .map(|p| SpineItem { path: p.clone(), size: files.get(&p.to_lowercase()).map_or(1, |f| f.1.max(1)) })
        .collect();

    let title = system
        .title
        .map(|t| collapse_whitespace(&t))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(Loaded {
        title,
        authors: String::new(),
        language: system.lcid.map(language_tag).unwrap_or_default().to_owned(),
        right_to_left: false,
        pages: Vec::new(),
        spine,
        toc,
        content: Content::Reflowable(Arc::new(ChmBook { file: Mutex::new(file), files, encoding })),
    })
}

fn is_page(path: &str) -> bool {
    path.ends_with(".htm") || path.ends_with(".html") || path.ends_with(".xhtml")
}

fn read_entry(file: &mut ChmFile, files: &HashMap<String, (String, u64)>, path: &str) -> Option<Vec<u8>> {
    let (stored, length) = files.get(&path.to_lowercase())?;
    if *length > MAX_ENTRY {
        return None;
    }
    file.read_path(stored).ok()
}

struct ChmBook {
    file: Mutex<ChmFile>,
    files: HashMap<String, (String, u64)>,
    encoding: &'static Encoding,
}

impl Resources for ChmBook {
    fn read(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let path = normalize(path);
        let bytes = read_entry(&mut super::lock(&self.file), &self.files, &path)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("The help file has no file named {path}.")))?;
        let media_type = guess_media_type(&path);
        if media_type == "text/html" || media_type == "application/xhtml+xml" {
            return Ok(("text/html; charset=utf-8".to_owned(), decode_html(&bytes, self.encoding).into_bytes()));
        }
        Ok((media_type.to_owned(), bytes))
    }
}

/// A page's text: by BOM, then the charset its markup declares, then
/// UTF-8 when valid, then the help file's code page.
fn decode_html(bytes: &[u8], fallback: &'static Encoding) -> String {
    if let Some((encoding, bom)) = Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[bom..]).0.into_owned();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    let declared = head.find("charset=").and_then(|at| {
        let rest = head[at + "charset=".len()..].trim_start_matches(['"', '\'']);
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
        Encoding::for_label(&rest.as_bytes()[..end])
    });
    let declared = declared.filter(|e| *e != encoding_rs::UTF_16LE && *e != encoding_rs::UTF_16BE);
    if let Some(encoding) = declared {
        return encoding.decode_without_bom_handling(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => fallback.decode_without_bom_handling(bytes).0.into_owned(),
    }
}

/// A link inside the help file as a path from its root: `ms-its:` and
/// `mk:@MSITStore:` prefixes, a leading "/", "./" and backslashes removed.
fn normalize(local: &str) -> String {
    let local = local.trim();
    let local = local.rsplit_once("::").map_or(local, |(_, inner)| inner);
    let local = local.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for piece in local.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[derive(Default)]
struct System {
    contents: Option<String>,
    default_topic: Option<String>,
    title: Option<String>,
    lcid: Option<u32>,
}

impl System {
    fn parse(bytes: &[u8]) -> Self {
        let mut system = Self::default();
        let mut raw_title: Option<&[u8]> = None;
        let mut at = 4;
        let text = |data: &[u8]| {
            let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            String::from_utf8_lossy(&data[..end]).into_owned()
        };
        while at + 4 <= bytes.len() {
            let code = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
            let length = u16::from_le_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
            at += 4;
            let Some(data) = bytes.get(at..at + length) else { break };
            match code {
                0 => system.contents = Some(text(data)).filter(|t| !t.is_empty()),
                2 => system.default_topic = Some(text(data)).filter(|t| !t.is_empty()),
                3 => raw_title = Some(&data[..data.iter().position(|&b| b == 0).unwrap_or(data.len())]),
                4 if data.len() >= 4 => system.lcid = Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
                _ => {}
            }
            at += length;
        }
        // The title is in the help file's code page, or sometimes UTF-8.
        system.title = raw_title.filter(|t| !t.is_empty()).map(|raw| match std::str::from_utf8(raw) {
            Ok(text) => text.to_owned(),
            Err(_) => {
                let encoding = system.lcid.map(code_page_encoding).unwrap_or(encoding_rs::WINDOWS_1252);
                encoding.decode_without_bom_handling(raw).0.into_owned()
            }
        });
        system
    }
}

/// The ANSI code page of a Windows locale, as an encoding.
fn code_page_encoding(lcid: u32) -> &'static Encoding {
    let language = lcid & 0x3ff;
    let label = match language {
        0x19 | 0x22 | 0x23 | 0x02 | 0x2f | 0x3f | 0x40 | 0x44 | 0x50 => "windows-1251",
        0x05 | 0x15 | 0x0e | 0x18 | 0x1b | 0x24 | 0x1c => "windows-1250",
        0x1a => {
            if lcid == 0x0c1a || lcid == 0x1c1a {
                "windows-1251"
            } else {
                "windows-1250"
            }
        }
        0x08 => "windows-1253",
        0x1f | 0x2c => "windows-1254",
        0x0d => "windows-1255",
        0x01 | 0x20 | 0x29 => "windows-1256",
        0x25..=0x27 => "windows-1257",
        0x2a => "windows-1258",
        0x1e => "windows-874",
        0x11 => "shift_jis",
        0x12 => "euc-kr",
        0x04 => {
            if matches!(lcid >> 10, 0x02 | 0x04) {
                "gbk"
            } else {
                "big5"
            }
        }
        _ => "windows-1252",
    };
    Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
}

/// The language of a Windows locale, as a BCP 47 tag, for the languages help files are written in most.
fn language_tag(lcid: u32) -> &'static str {
    match lcid & 0x3ff {
        0x01 => "ar",
        0x02 => "bg",
        0x04 => "zh",
        0x05 => "cs",
        0x06 => "da",
        0x07 => "de",
        0x08 => "el",
        0x09 => "en",
        0x0a => "es",
        0x0b => "fi",
        0x0c => "fr",
        0x0d => "he",
        0x0e => "hu",
        0x10 => "it",
        0x11 => "ja",
        0x12 => "ko",
        0x13 => "nl",
        0x14 => "no",
        0x15 => "pl",
        0x16 => "pt",
        0x18 => "ro",
        0x19 => "ru",
        0x1a => "hr",
        0x1b => "sk",
        0x1d => "sv",
        0x1e => "th",
        0x1f => "tr",
        0x22 => "uk",
        0x24 => "sl",
        0x25 => "et",
        0x26 => "lv",
        0x27 => "lt",
        0x2a => "vi",
        _ => "",
    }
}

/// One entry of a sitemap (.hhc): its name, depth and target (path, anchor).
#[derive(Debug, PartialEq)]
struct SitemapEntry {
    name: String,
    depth: u32,
    local: Option<(String, String)>,
}

/// The entries of an HTML Help table of contents, in order.
fn parse_sitemap(html: &str, encoding: &'static Encoding) -> Vec<SitemapEntry> {
    let mut entries = Vec::new();
    let mut depth: u32 = 0;
    let mut current: Option<(String, Option<String>)> = None;
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        // Comments may hold markup.
        if let Some(after) = rest.strip_prefix("!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        let (name, attributes) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        match name.to_ascii_lowercase().as_str() {
            "ul" => depth += 1,
            "/ul" => depth = depth.saturating_sub(1),
            "object" => {
                let attributes = parse_attributes(attributes, encoding);
                if attributes.get("type").is_some_and(|t| t.eq_ignore_ascii_case("text/sitemap")) {
                    current = Some((String::new(), None));
                }
            }
            "param" => {
                if let Some((name, local)) = current.as_mut() {
                    let attributes = parse_attributes(attributes, encoding);
                    let key = attributes.get("name").map(|n| n.to_ascii_lowercase()).unwrap_or_default();
                    let value = attributes.get("value").cloned().unwrap_or_default();
                    match key.as_str() {
                        "name" if name.is_empty() => *name = collapse_whitespace(&value),
                        "local" if local.is_none() && !value.trim().is_empty() => *local = Some(value),
                        _ => {}
                    }
                }
            }
            "/object" => {
                if let Some((name, local)) = current.take() {
                    let local = local.map(|l| {
                        let (path, anchor) = l.split_once('#').unwrap_or((&l, ""));
                        (normalize(path), anchor.to_owned())
                    });
                    let local = local.filter(|(path, _)| !path.is_empty() && !path.contains(':'));
                    entries.push(SitemapEntry { name, depth: depth.saturating_sub(1), local });
                }
            }
            _ => {}
        }
    }
    entries
}

fn parse_attributes(text: &str, encoding: &'static Encoding) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut rest = text.trim().trim_end_matches('/');
    while !rest.is_empty() {
        let name_end = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        let value = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (value, remaining) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let inner = &after[1..];
                    let end = inner.find(q).unwrap_or(inner.len());
                    (&inner[..end], inner.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            rest = remaining.trim_start();
            unescape(value, encoding)
        } else {
            String::new()
        };
        if !name.is_empty() {
            map.insert(name, value);
        }
    }
    map
}

/// Latin-1 entity names, from U+00A0.
const LATIN1: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not", "shy",
    "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro", "para", "middot", "cedil", "sup1", "ordm",
    "raquo", "frac14", "frac12", "frac34", "iquest", "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig",
    "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve",
    "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN",
    "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc",
    "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml",
    "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml",
];

/// Decodes character references. Help compilers wrote some bytes of a
/// non-Latin code page as Latin-1 entity names (`&iquest;` for the byte
/// 0xBF, which is "ż" in Windows-1250), so those are read through the help
/// file's code page.
fn unescape(text: &str, encoding: &'static Encoding) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|end| {
            let entity = &rest[1..end];
            let c = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if LATIN1.contains(&entity) => {
                    let byte = 0xA0 + LATIN1.iter().position(|e| *e == entity).unwrap_or(0) as u8;
                    encoding.decode_without_bom_handling(&[byte]).0.chars().next()
                }
                _ => entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_table_of_contents() {
        let hhc = r#"<!DOCTYPE HTML PUBLIC "-//IETF//DTD HTML//EN"><HTML><BODY>
<OBJECT type="text/site properties"><param name="ImageType" value="Folder"></OBJECT>
<UL>
  <LI> <OBJECT type="text/sitemap"><param name="Name" value="Intro &amp; overview"><param name="Local" value="html\intro.htm"></OBJECT>
  <UL>
    <LI> <OBJECT type="text/sitemap"><param name="Name" value="Details"><param name="Local" value="html/intro.htm#details"></OBJECT>
  </UL>
  <LI> <OBJECT type="text/sitemap"><param name="Name" value="Group"></OBJECT>
  <!-- <LI> <OBJECT type="text/sitemap"><param name="Name" value="Hidden"></OBJECT> -->
  <LI> <OBJECT type="text/sitemap"><param name="Name" value="Web"><param name="Local" value="ms-its:other.chm::/a.htm"></OBJECT>
</UL></BODY></HTML>"#;
        let entries = parse_sitemap(hhc, encoding_rs::WINDOWS_1252);
        let got: Vec<_> = entries.iter().map(|e| (e.name.as_str(), e.depth, e.local.clone())).collect();
        assert_eq!(
            got,
            vec![
                ("Intro & overview", 0, Some(("html/intro.htm".to_owned(), String::new()))),
                ("Details", 1, Some(("html/intro.htm".to_owned(), "details".to_owned()))),
                ("Group", 0, None),
                ("Web", 0, Some(("a.htm".to_owned(), String::new()))),
            ]
        );
    }

    #[test]
    fn decodes_pages_by_declaration_utf8_or_code_page() {
        let cyrillic = encoding_rs::WINDOWS_1251;
        assert_eq!(
            decode_html(b"<meta charset=\"windows-1251\">\xcf\xf0\xe8", encoding_rs::WINDOWS_1252),
            "<meta charset=\"windows-1251\">При"
        );
        assert_eq!(decode_html("<p>Привет</p>".as_bytes(), cyrillic), "<p>Привет</p>");
        assert_eq!(decode_html(b"<p>\xcf\xf0\xe8</p>", cyrillic), "<p>При</p>");
        assert_eq!(code_page_encoding(0x0419), encoding_rs::WINDOWS_1251);
        assert_eq!(code_page_encoding(0x0409), encoding_rs::WINDOWS_1252);
        assert_eq!(code_page_encoding(0x0804), encoding_rs::GBK);
        assert_eq!(normalize("mk:@MSITStore:C:\\x.chm::/html/../a.htm"), "a.htm");
        assert_eq!(unescape("Mo&iquest;liwo&#347;ci &amp; &nbsp;", encoding_rs::WINDOWS_1250), "Możliwości & \u{a0}");
        assert_eq!(unescape("&eacute;t&eacute; &bogus;", encoding_rs::WINDOWS_1252), "été &bogus;");
        assert_eq!(language_tag(0x0415), "pl");
    }

    #[test]
    fn reads_the_system_file() {
        let mut bytes = vec![3, 0, 0, 0];
        for (code, data) in
            [(0u16, &b"toc.hhc\0"[..]), (2, b"index.htm\0"), (3, b"Help Title\0"), (4, &[0x19, 0x04, 0, 0])]
        {
            bytes.extend_from_slice(&code.to_le_bytes());
            bytes.extend_from_slice(&(data.len() as u16).to_le_bytes());
            bytes.extend_from_slice(data);
        }
        let system = System::parse(&bytes);
        assert_eq!(system.contents.as_deref(), Some("toc.hhc"));
        assert_eq!(system.default_topic.as_deref(), Some("index.htm"));
        assert_eq!(system.title.as_deref(), Some("Help Title"));
        assert_eq!(system.lcid, Some(0x0419));
    }
}

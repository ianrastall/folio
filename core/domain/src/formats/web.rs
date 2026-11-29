//! HTML and Markdown files as reflowable books.
//!
//! An HTML file is shown as it is, with the images and stylesheets beside it
//! read from its folder (and never from outside it). Markdown is rendered to
//! HTML first, with an anchor on each heading for the Contents pane.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::memory::{MemoryBook, STYLESHEET_PATH, decode, escape};
use crate::book::{Content, Loaded};
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

const MAX_FILE: u64 = 128 * 1024 * 1024;

fn read(path: &Path) -> Result<Vec<u8>> {
    let length = std::fs::metadata(path).map_err(|e| Error::io("The book could not be opened", &e))?.len();
    if length > MAX_FILE {
        return Err(Error::new(ErrorKind::Unsupported, "Files larger than 128 MB cannot be opened."));
    }
    std::fs::read(path).map_err(|e| Error::io("The book could not be opened", &e))
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn load_html(path: &Path) -> Result<Loaded> {
    let bytes = read(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let text = decode(&bytes, None);
    let title = between(&text, "<title", "</title>")
        .map(|t| collapse_whitespace(&unescape(t.split_once('>').map_or("", |(_, v)| v))))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| stem(path));
    let language = attribute_in(&text, "<html", "lang").unwrap_or_default();
    let book = MemoryBook::new(path.parent().map(Path::to_path_buf));
    Ok(Loaded {
        title,
        authors: meta(&text, "author").unwrap_or_default(),
        language,
        right_to_left: false,
        pages: Vec::new(),
        spine: vec![SpineItem { path: name, size: bytes.len().max(1) as u64 }],
        toc: Vec::new(),
        content: Content::Reflowable(Arc::new(book)),
    })
}

pub fn load_markdown(path: &Path) -> Result<Loaded> {
    let text = decode(&read(path)?, None);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let mut events: Vec<Event> = Parser::new_ext(&text, options).collect();

    // Give every heading an id, and list the headings for Contents.
    let mut used = HashSet::new();
    let mut toc = Vec::new();
    let mut first_h1 = None;
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::Heading { level, id, .. }) = &events[i] {
            let level = *level;
            let mut title = String::new();
            let mut j = i + 1;
            while j < events.len() && !matches!(events[j], Event::End(TagEnd::Heading(_))) {
                if let Event::Text(t) | Event::Code(t) = &events[j] {
                    title.push_str(t);
                }
                j += 1;
            }
            let title = collapse_whitespace(&title);
            let anchor = match id {
                Some(id) => id.to_string(),
                None => unique(slug(&title), &mut used),
            };
            used.insert(anchor.clone());
            if let Event::Start(Tag::Heading { id, .. }) = &mut events[i] {
                *id = Some(CowStr::from(anchor.clone()));
            }
            if level == HeadingLevel::H1 && first_h1.is_none() {
                first_h1 = Some(title.clone());
            }
            if level <= HeadingLevel::H3 && !title.is_empty() {
                toc.push(TocEntry { title, depth: level as u32 - 1, target: Some((0, anchor)) });
            }
            i = j;
        }
        i += 1;
    }
    // Shallowest heading level present sits at depth 0.
    if let Some(min) = toc.iter().map(|e| e.depth).min() {
        for entry in &mut toc {
            entry.depth -= min;
        }
    }
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, events.into_iter());
    let title = first_h1.unwrap_or_else(|| stem(path));
    let document = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>\
         <link rel=\"stylesheet\" href=\"{STYLESHEET_PATH}\"></head>\n<body>\n{body}</body></html>\n",
        escape(&title)
    );
    // In memory, at the root of the book, so relative image paths resolve to the file's folder.
    let name = format!("{}.folio.html", stem(path));
    let mut book = MemoryBook::new(path.parent().map(Path::to_path_buf));
    let size = document.len() as u64;
    book.add(&name, "text/html", document.into_bytes());
    Ok(Loaded {
        title,
        authors: String::new(),
        language: String::new(),
        right_to_left: false,
        pages: Vec::new(),
        spine: vec![SpineItem { path: name, size }],
        toc,
        content: Content::Reflowable(Arc::new(book)),
    })
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-').to_owned();
    if slug.is_empty() { "section".to_owned() } else { slug }
}

fn unique(base: String, used: &mut HashSet<String>) -> String {
    if !used.contains(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|c| !used.contains(c)).expect("an unused suffix exists")
}

/// The text between the first `open` and the following `close`, case-insensitively.
fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let start = lower.find(open)?;
    let end = lower[start..].find(close)? + start;
    text.get(start + open.len()..end)
}

/// An attribute's value within the first tag starting with `tag`.
fn attribute_in(text: &str, tag: &str, name: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = lower.find(tag)?;
    let end = lower[start..].find('>')? + start;
    let element = &text[start..end];
    let at = element.to_ascii_lowercase().find(&format!("{name}="))?;
    let rest = &element[at + name.len() + 1..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    rest[1..].find(quote).map(|e| rest[1..1 + e].to_owned())
}

/// `<meta name="author" content="…">`.
fn meta(text: &str, name: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("<meta") {
        let start = from + found;
        let end = lower[start..].find('>')? + start;
        let element = &text[start..=end];
        let element_lower = element.to_ascii_lowercase();
        if element_lower.contains(&format!("name=\"{name}\"")) || element_lower.contains(&format!("name='{name}'")) {
            return attribute_in(element, "<meta", "content").map(|v| unescape(&v));
        }
        from = end;
    }
    None
}

fn unescape(text: &str) -> String {
    text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_gets_a_contents_and_its_images() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("img")).unwrap();
        std::fs::write(dir.path().join("img/a.png"), b"png").unwrap();
        let path = dir.path().join("notes.md");
        std::fs::write(&path, "# Field Notes\n\nIntro.\n\n## First part\n\n![a](img/a.png)\n\n## First part\n\n### Detail\n\n| a | b |\n|---|---|\n| 1 | 2 |\n").unwrap();
        let loaded = load_markdown(&path).unwrap();
        assert_eq!(loaded.title, "Field Notes");
        let toc: Vec<(&str, u32, &str)> =
            loaded.toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.as_ref().unwrap().1.as_str())).collect();
        assert_eq!(
            toc,
            [
                ("Field Notes", 0, "field-notes"),
                ("First part", 1, "first-part"),
                ("First part", 1, "first-part-2"),
                ("Detail", 2, "detail")
            ]
        );
        let Content::Reflowable(book) = &loaded.content else { panic!() };
        let (media_type, html) = book.read(&loaded.spine[0].path).unwrap();
        let html = String::from_utf8(html).unwrap();
        assert_eq!(media_type, "text/html");
        assert!(html.contains("<h2 id=\"first-part-2\">") && html.contains("<table>"), "{html}");
        assert_eq!(book.read("img/a.png").unwrap().1, b"png");
    }

    #[test]
    fn html_is_served_from_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("story.html");
        std::fs::write(
            &path,
            "<!DOCTYPE html><html lang=\"en\"><head><title>The  Story &amp; More</title><meta name=\"author\" content=\"Ada Writer\"></head><body><p>Hi</p></body></html>",
        )
        .unwrap();
        let loaded = load_html(&path).unwrap();
        assert_eq!(
            (loaded.title.as_str(), loaded.authors.as_str(), loaded.language.as_str()),
            ("The Story & More", "Ada Writer", "en")
        );
        let Content::Reflowable(book) = &loaded.content else { panic!() };
        assert_eq!(book.read("story.html").unwrap().0, "text/html");
    }
}

//! Plain text (.txt) as a reflowable book.
//!
//! The text is decoded (BOM, UTF-8, or the likeliest legacy encoding), a
//! Project Gutenberg header and licence are set aside (their title and
//! author kept), paragraphs are found at blank lines and their hard-wrapped
//! lines joined, verse keeps its line breaks, and headings such as
//! "CHAPTER IV" start a new document and a Contents entry.

use std::path::Path;
use std::sync::Arc;

use super::memory::{MemoryBook, decode, escape, xhtml};
use crate::book::{Content, Loaded};
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

/// Largest text file opened.
const MAX_TEXT: u64 = 128 * 1024 * 1024;
/// A document without a heading is split after about this many bytes of XHTML.
const SPLIT_AT: usize = 160 * 1024;

enum Block {
    Heading { text: String, depth: u32 },
    Paragraph(String),
    Verse(Vec<String>),
}

pub fn load(path: &Path) -> Result<Loaded> {
    let length = std::fs::metadata(path).map_err(|e| Error::io("The book could not be opened", &e))?.len();
    if length > MAX_TEXT {
        return Err(Error::new(ErrorKind::Unsupported, "Text files larger than 128 MB cannot be opened."));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io("The book could not be opened", &e))?;
    let text = decode(&bytes, None).replace("\r\n", "\n").replace('\r', "\n");
    let (header, body) = gutenberg(&text);
    let field = |name: &str| {
        header.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_owned())).filter(|v| !v.is_empty())
    };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let title = field("Title:").unwrap_or(stem);
    let authors = field("Author:").unwrap_or_default();
    let language = field("Language:").map(|l| language_tag(&l)).unwrap_or_default();
    // Project Gutenberg marks italics with underscores: _like this_.
    let italics = !header.is_empty();
    Ok(build(&title, &authors, &language, &blocks(body), italics))
}

/// A book from text already decoded (PalmDOC's, for one).
pub(super) fn from_text(title: &str, authors: &str, language: &str, text: &str) -> Loaded {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    build(title, authors, language, &blocks(&text), false)
}

/// Splits off a Project Gutenberg header and licence: (header, body).
fn gutenberg(text: &str) -> (&str, &str) {
    let start = text.find("*** START OF").or_else(|| text.find("***START OF"));
    let Some(start) = start else { return ("", text) };
    let body_start = text[start..].find('\n').map_or(text.len(), |n| start + n + 1);
    let end = text[body_start..].find("*** END OF").or_else(|| text[body_start..].find("***END OF"));
    let body_end = end.map_or(text.len(), |e| body_start + e);
    (&text[..start], &text[body_start..body_end])
}

fn language_tag(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "english" => "en",
        "french" => "fr",
        "german" => "de",
        "spanish" => "es",
        "italian" => "it",
        "portuguese" => "pt",
        "dutch" => "nl",
        "russian" => "ru",
        "latin" => "la",
        _ => "",
    }
    .to_owned()
}

fn blocks(body: &str) -> Vec<Block> {
    let lines: Vec<&str> = body.lines().map(str::trim_end).collect();
    let non_empty: Vec<usize> = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.chars().count()).collect();
    if non_empty.is_empty() {
        return Vec::new();
    }
    // The usual width of a full line, for telling wrapped prose from verse.
    let mut widths = non_empty.clone();
    widths.sort_unstable();
    let typical = widths[widths.len() * 9 / 10];
    let blank_lines = lines.len() - non_empty.len();
    // Text with almost no blank lines puts one paragraph on each line.
    let one_per_line = lines.len() > 40 && blank_lines * 50 < lines.len();

    let mut paragraphs: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in &lines {
        if line.trim().is_empty() || one_per_line {
            if one_per_line && !line.trim().is_empty() {
                current.push(line);
            }
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }

    let found: Vec<Option<(u32, bool)>> = paragraphs.iter().map(|p| heading_level(p)).collect();
    // Lines in capitals count as headings only in a book without named ones
    // ("CHAPTER IV", "Part Two", "XII"): elsewhere they are usually signatures
    // and labels.
    let named = found.iter().filter(|h| matches!(h, Some((_, true)))).count();
    let headings: Vec<Option<u32>> =
        found.iter().map(|h| h.filter(|(_, strong)| *strong || named < 3).map(|(level, _)| level)).collect();
    // With parts or books above chapters, chapters sit one level down.
    let has_parts = headings.contains(&Some(0));
    paragraphs
        .into_iter()
        .zip(headings)
        .map(|(lines, heading)| match heading {
            Some(level) => {
                let depth = if has_parts { level } else { 0 };
                Block::Heading {
                    text: heading_text(&lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ")),
                    depth,
                }
            }
            None if lines.len() > 1
                && typical > 40
                && lines[..lines.len() - 1].iter().all(|l| l.chars().count() * 10 < typical * 7) =>
            {
                Block::Verse(lines.iter().map(|l| (*l).to_owned()).collect())
            }
            None => Block::Paragraph(join_wrapped(&lines)),
        })
        .collect()
}

/// Joins hard-wrapped lines, mending words hyphenated across a line end.
fn join_wrapped(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        let line = line.trim();
        if out.is_empty() {
            out.push_str(line);
        } else if out.ends_with('-')
            && out.chars().rev().nth(1).is_some_and(char::is_alphabetic)
            && line.chars().next().is_some_and(char::is_lowercase)
        {
            out.pop();
            out.push_str(line);
        } else {
            out.push(' ');
            out.push_str(line);
        }
    }
    out
}

/// The heading level (0 for a part or book, 1 for a chapter) and whether the
/// heading is named (true) or only a line in capitals (false); None for text.
fn heading_level(lines: &[&str]) -> Option<(u32, bool)> {
    if lines.len() > 2 {
        return None;
    }
    let joined = lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
    let text = heading_text(&joined);
    let length = text.chars().count();
    // An illustration's caption is not a heading, though its last line can be
    // one ("Chapter I.]" closing the caption above it).
    if length == 0 || length > 70 || text.to_lowercase().starts_with("illustration") || text.contains(['[', ']']) {
        return None;
    }
    let lower = text.to_lowercase();
    let first = lower.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default();
    if matches!(first, "part" | "book" | "volume") && lower.split_whitespace().count() <= 8 {
        return Some((0, true));
    }
    if matches!(
        first,
        "chapter"
            | "prologue"
            | "epilogue"
            | "preface"
            | "introduction"
            | "foreword"
            | "afterword"
            | "appendix"
            | "letter"
            | "act"
    ) && lower.split_whitespace().count() <= 10
    {
        return Some((1, true));
    }
    let bare = text.trim_end_matches(['.', ':']);
    if !bare.is_empty() && (bare.chars().all(|c| c.is_ascii_digit()) && bare.len() <= 3 || is_roman(bare)) {
        return Some((1, true));
    }
    // A short line in capitals, such as "THE RETURN".
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    if length <= 50 && letters >= 3 && !text.chars().any(char::is_lowercase) && lines.len() == 1 && !text.contains('_')
    {
        return Some((1, false));
    }
    None
}

fn is_roman(text: &str) -> bool {
    text.len() <= 8 && text.chars().all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C'))
}

/// Turns blocks into documents: each heading starts one, and a long stretch
/// without headings is split so no document grows too large to lay out quickly.
fn build(title: &str, authors: &str, language: &str, blocks: &[Block], italics: bool) -> Loaded {
    let text = |s: &str| if italics { underscores_to_em(&escape(s)) } else { escape(s) };
    let mut book = MemoryBook::new(None);
    let mut spine = Vec::new();
    let mut toc = Vec::new();
    let mut body = String::new();
    let mut doc_title = title.to_owned();
    let flush = |body: &mut String, doc_title: &str, book: &mut MemoryBook, spine: &mut Vec<SpineItem>| {
        if body.is_empty() {
            return;
        }
        let path = format!("{:04}.xhtml", spine.len() + 1);
        let document = xhtml(doc_title, language, "", body);
        book.add(&path, "application/xhtml+xml", document.into_bytes());
        spine.push(SpineItem { size: book.size(&path).max(1), path });
        body.clear();
    };
    for block in blocks {
        match block {
            Block::Heading { text, depth } => {
                flush(&mut body, &doc_title, &mut book, &mut spine);
                doc_title = text.replace('_', "");
                toc.push(TocEntry {
                    title: text.replace('_', ""),
                    depth: *depth,
                    target: Some((spine.len() as u32, String::new())),
                });
                let tag = if *depth == 0 { "h1" } else { "h2" };
                body.push_str(&format!("<{tag}>{}</{tag}>\n", escape(&text.replace('_', ""))));
            }
            Block::Paragraph(paragraph) => body.push_str(&format!("<p>{}</p>\n", text(paragraph))),
            Block::Verse(lines) => {
                let lines: Vec<String> = lines.iter().map(|l| text(l.trim_end())).collect();
                body.push_str(&format!("<p class=\"verse\">{}</p>\n", lines.join("<br/>")));
            }
        }
        if body.len() > SPLIT_AT {
            flush(&mut body, &doc_title, &mut book, &mut spine);
        }
    }
    flush(&mut body, &doc_title, &mut book, &mut spine);
    if spine.is_empty() {
        let path = "0001.xhtml".to_owned();
        book.add(&path, "application/xhtml+xml", xhtml(title, language, "", "<p></p>").into_bytes());
        spine.push(SpineItem { path, size: 1 });
    }
    Loaded {
        title: title.to_owned(),
        authors: authors.to_owned(),
        language: language.to_owned(),
        right_to_left: false,
        pages: Vec::new(),
        spine,
        toc,
        content: Content::Reflowable(Arc::new(book)),
    }
}

/// A heading's text without the brackets of a caption it ends or begins.
fn heading_text(text: &str) -> String {
    text.trim().trim_start_matches('[').trim_end_matches(']').trim().to_owned()
}

/// Turns `_word_` spans into italics, as Project Gutenberg writes them. An
/// underscore opens a span only before a word character and closes it only
/// after one, so snake_case names inside words stay as they are.
fn underscores_to_em(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut open = false;
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            let before = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
            let after = chars.get(i + 1).copied();
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            if !open && !word(before) && after.is_some_and(|c| !c.is_whitespace()) {
                out.push_str("<em>");
                open = true;
                continue;
            }
            if open && !word(after) && before.is_some_and(|c| !c.is_whitespace()) {
                out.push_str("</em>");
                open = false;
                continue;
            }
        }
        out.push(c);
    }
    if open {
        out.push_str("</em>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(loaded: &Loaded, index: usize) -> String {
        let Content::Reflowable(book) = &loaded.content else { panic!("not reflowable") };
        String::from_utf8(book.read(&loaded.spine[index].path).unwrap().1).unwrap()
    }

    #[test]
    fn finds_chapters_paragraphs_and_verse() {
        let text = "The Project Gutenberg eBook\nTitle: A Short Tale\nAuthor: Ada Writer\nLanguage: English\n\n\
                    *** START OF THE PROJECT GUTENBERG EBOOK A SHORT TALE ***\n\n\
                    CHAPTER I.\n\nIt was a dark and stormy night; the rain fell in torrents, except at\n\
                    occasional intervals, when it was checked by a vio-\nlent gust of wind which swept up the streets.\n\n\
                    Roses are red,\nViolets are blue,\nSugar is sweet,\nAnd so are you.\n\n\
                    CHAPTER II.\n\nThe second chapter begins here, with a line that is quite long enough to be prose.\n\n\
                    *** END OF THE PROJECT GUTENBERG EBOOK A SHORT TALE ***\nLicence text.\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tale.txt");
        std::fs::write(&path, text).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(
            (loaded.title.as_str(), loaded.authors.as_str(), loaded.language.as_str()),
            ("A Short Tale", "Ada Writer", "en")
        );
        let titles: Vec<&str> = loaded.toc.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["CHAPTER I.", "CHAPTER II."]);
        assert_eq!(loaded.spine.len(), 2);
        let first = read(&loaded, 0);
        assert!(first.contains("except at occasional intervals, when it was checked by a violent gust"), "{first}");
        assert!(first.contains("<p class=\"verse\">Roses are red,<br/>Violets are blue,"), "{first}");
        assert!(!read(&loaded, 1).contains("Licence"));
    }

    #[test]
    fn one_paragraph_per_line_and_long_text_is_split() {
        let line = "A line of prose that stands alone as its own paragraph in this file.\n";
        let text = line.repeat(4000);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lines.txt");
        std::fs::write(&path, &text).unwrap();
        let loaded = load(&path).unwrap();
        assert!(loaded.spine.len() > 1, "{}", loaded.spine.len());
        assert!(loaded.toc.is_empty());
        assert_eq!(read(&loaded, 0).matches("<p>").count(), read(&loaded, 0).matches("</p>").count());
        assert_eq!(loaded.title, "lines");
    }

    #[test]
    fn recognises_headings() {
        assert_eq!(heading_level(&["CHAPTER XII"]), Some((1, true)));
        assert_eq!(heading_level(&["Part Two: The Return"]), Some((0, true)));
        assert_eq!(heading_level(&["XIV."]), Some((1, true)));
        assert_eq!(heading_level(&["12"]), Some((1, true)));
        assert_eq!(heading_level(&["THE RETURN"]), Some((1, false)));
        assert_eq!(heading_level(&["It was a dark and stormy night."]), None);
        assert_eq!(heading_level(&["I"]), Some((1, true)));
        assert_eq!(heading_level(&["I saw her."]), None);
        assert_eq!(heading_level(&["Chapter I.]"]), Some((1, true)));
        assert_eq!(heading_level(&["[Illustration: The Garden]"]), None);
        assert_eq!(heading_level(&["_GEORGE SAINTSBURY._"]), None);
    }

    #[test]
    fn gutenberg_underscores_become_italics() {
        assert_eq!(underscores_to_em("a _very_ fine day"), "a <em>very</em> fine day");
        assert_eq!(underscores_to_em("_Pride and Prejudice_."), "<em>Pride and Prejudice</em>.");
        assert_eq!(underscores_to_em("snake_case_name stays"), "snake_case_name stays");
    }
}

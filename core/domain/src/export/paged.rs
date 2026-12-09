//! A paged book's text as blocks.
//!
//! - Lines are joined into paragraphs. A paragraph ends at a blank line, and
//!   after a short line unless the next starts in lower case; a word broken
//!   by a hyphen at a line's end is mended. A paragraph left open at the
//!   foot of a page carries on at the top of the next.
//! - A line that is only a page number, at the top or foot of a page, is
//!   left out.
//! - Where the format gives type sizes (PDF), lines set clearly larger than
//!   the book's body text are headings: the largest size is level 1, the
//!   next level 2, and so on. Consecutive heading lines of one size are one
//!   heading.
//! - Contents entries are headings too: an entry whose title matches a
//!   heading line on its page sets that heading's level; any other entry
//!   goes in as a heading where its page starts.

use std::collections::HashMap;

use super::{Block, Document, Inline, Style};
use crate::TocEntry;
use crate::book::TextLine;

/// How much larger than body text a line must be to count as a heading:
/// known type sizes, and sizes estimated from OCR word heights, which vary more.
const HEADING_RATIO: f32 = 1.18;
const ESTIMATED_HEADING_RATIO: f32 = 1.45;
/// The longest line taken as a heading.
const HEADING_CHARS: usize = 150;

enum Piece {
    Heading(u8, String),
    Line(String),
    Blank,
}

pub(super) fn read(document: &mut Document, toc: &[TocEntry], pages: Vec<Vec<TextLine>>) {
    let levels = heading_levels(&pages);
    let mut open: Option<String> = None;
    for (index, lines) in pages.into_iter().enumerate() {
        let page = u32::try_from(index).unwrap_or(u32::MAX);
        let mut pieces = pieces(lines, &levels);
        let entries: Vec<&TocEntry> = toc
            .iter()
            .filter(|e| e.target.as_ref().is_some_and(|t| t.0 == page) && !e.title.trim().is_empty())
            .collect();
        // Contents entries name the headings on their page, or stand before it.
        let mut before = Vec::new();
        for entry in entries {
            let level = u8::try_from(entry.depth + 1).unwrap_or(6).min(6);
            let key = normalized(&entry.title);
            let found = pieces.iter_mut().find_map(|p| match p {
                Piece::Heading(l, text) if normalized(text) == key => Some(l),
                _ => None,
            });
            if let Some(l) = found {
                *l = level;
            } else if let Some(at) =
                pieces.iter().position(|p| matches!(p, Piece::Line(text) if normalized(text) == key))
            {
                pieces[at] = Piece::Heading(level, entry.title.trim().to_owned());
            } else {
                before.push(Piece::Heading(level, entry.title.trim().to_owned()));
            }
        }
        if !before.is_empty() {
            before.extend(pieces);
            pieces = before;
        }
        open = paragraphs(document, pieces, open);
    }
    if let Some(paragraph) = open {
        push_paragraph(document, paragraph);
    }
}

/// Heading levels by type size, from the book's body size (the size most
/// of its characters are set in). Known sizes are compared to the half
/// point; sizes estimated by OCR to the nearest 2 points, need to be
/// clearly larger, and give at most three levels.
struct Levels {
    /// Sizes per bin: 2 for half points, 0.5 for 2-point bins.
    bins: f32,
    levels: HashMap<u32, u8>,
}

impl Levels {
    fn of(&self, line: &TextLine) -> Option<u8> {
        if line.size <= 0.0 || line.text.chars().count() > HEADING_CHARS {
            return None;
        }
        self.levels.get(&((line.size * self.bins).round() as u32)).copied()
    }
}

fn heading_levels(pages: &[Vec<TextLine>]) -> Levels {
    let lines = || pages.iter().flatten().filter(|l| l.size > 0.0);
    let chars = |l: &TextLine| l.text.chars().count();
    let estimated: usize = lines().filter(|l| l.estimated).map(chars).sum();
    let known: usize = lines().filter(|l| !l.estimated).map(chars).sum();
    let by_estimate = estimated > known;
    let (bins, ratio, most) = if by_estimate { (0.5, ESTIMATED_HEADING_RATIO, 3) } else { (2.0, HEADING_RATIO, 6) };
    let mut weight: HashMap<u32, usize> = HashMap::new();
    for line in lines() {
        *weight.entry((line.size * bins).round() as u32).or_default() += chars(line);
    }
    let Some((&body, _)) = weight.iter().max_by_key(|(size, chars)| (**chars, std::cmp::Reverse(**size))) else {
        return Levels { bins, levels: HashMap::new() };
    };
    let mut larger: Vec<u32> = weight.keys().copied().filter(|&s| s as f32 >= body as f32 * ratio).collect();
    larger.sort_unstable_by(|a, b| b.cmp(a));
    let levels =
        larger.into_iter().enumerate().map(|(i, size)| (size, u8::try_from(i + 1).unwrap_or(6).min(most))).collect();
    Levels { bins, levels }
}

fn pieces(lines: Vec<TextLine>, levels: &Levels) -> Vec<Piece> {
    let mut lines: Vec<TextLine> = lines
        .into_iter()
        .map(|l| TextLine { text: l.text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}').to_owned(), ..l })
        .collect();
    // Running page numbers at the top and foot of the page.
    while lines.first().is_some_and(|l| l.text.is_empty() || is_page_number(&l.text)) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.text.is_empty() || is_page_number(&l.text)) {
        lines.pop();
    }
    let mut pieces: Vec<Piece> = Vec::new();
    // Sizes estimated by OCR vary from line to line, so there a heading is a
    // large line on its own: two or more in a row are large body text.
    let estimated = lines.iter().any(|l| l.estimated);
    let levels: Vec<Option<u8>> = lines.iter().map(|l| if l.text.is_empty() { None } else { levels.of(l) }).collect();
    for (i, line) in lines.into_iter().enumerate() {
        if line.text.is_empty() {
            pieces.push(Piece::Blank);
            continue;
        }
        let mut level = levels[i];
        if estimated && level.is_some() {
            let neighbour = |j: Option<usize>| j.and_then(|j| levels.get(j).copied().flatten()).is_some();
            if neighbour(i.checked_sub(1)) || neighbour(Some(i + 1)) {
                level = None;
            }
        }
        match (level, pieces.last_mut()) {
            (Some(level), Some(Piece::Heading(previous, text))) if *previous == level => {
                text.push(' ');
                text.push_str(&line.text);
            }
            (Some(level), _) => pieces.push(Piece::Heading(level, line.text)),
            (None, _) => pieces.push(Piece::Line(line.text)),
        }
    }
    pieces
}

/// Adds a page's pieces to the document, continuing `open` (a paragraph
/// left open at the foot of the last page). Returns the paragraph this
/// page leaves open, if any.
fn paragraphs(document: &mut Document, pieces: Vec<Piece>, mut open: Option<String>) -> Option<String> {
    let full = full_line(&pieces);
    let count = pieces.len();
    let mut pieces = pieces.into_iter().enumerate().peekable();
    while let Some((i, piece)) = pieces.next() {
        match piece {
            Piece::Heading(level, text) => {
                if let Some(paragraph) = open.take() {
                    push_paragraph(document, paragraph);
                }
                document.blocks.push(Block::Heading(level, vec![plain(text)]));
            }
            Piece::Blank => {
                if let Some(paragraph) = open.take() {
                    push_paragraph(document, paragraph);
                }
            }
            Piece::Line(line) => {
                let short = line.chars().count() * 10 < full * 7;
                let next_continues = matches!(pieces.peek(), Some((_, Piece::Line(next))) if starts_lower(next));
                let paragraph = match open.take() {
                    Some(previous) => join(&previous, &line),
                    None => line,
                };
                let last = i + 1 == count;
                if short && !next_continues && !last {
                    push_paragraph(document, paragraph);
                } else {
                    open = Some(paragraph);
                }
            }
        }
    }
    // A paragraph that ends a sentence at the foot of the page ends there;
    // one that does not carries on over the page.
    match open {
        Some(paragraph) if ends_sentence(&paragraph) => {
            push_paragraph(document, paragraph);
            None
        }
        other => other,
    }
}

/// A typical full line on the page: the upper quartile of line lengths.
fn full_line(pieces: &[Piece]) -> usize {
    let mut lengths: Vec<usize> =
        pieces.iter().filter_map(|p| if let Piece::Line(t) = p { Some(t.chars().count()) } else { None }).collect();
    if lengths.is_empty() {
        return 1;
    }
    lengths.sort_unstable();
    lengths[lengths.len() * 3 / 4].max(1)
}

fn plain(text: String) -> Inline {
    Inline::Text { text, style: Style::default(), link: None }
}

fn push_paragraph(document: &mut Document, paragraph: String) {
    let paragraph = paragraph.trim().to_owned();
    if !paragraph.is_empty() {
        document.blocks.push(Block::Paragraph(vec![plain(paragraph)]));
    }
}

/// Two pieces of a paragraph joined: a word broken by a hyphen is mended,
/// otherwise a space goes between.
fn join(before: &str, after: &str) -> String {
    if let Some(stem) = before.strip_suffix(['-', '\u{ad}'])
        && starts_lower(after)
        && stem.chars().last().is_some_and(char::is_alphabetic)
    {
        return format!("{stem}{after}");
    }
    format!("{before} {after}")
}

fn starts_lower(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_lowercase)
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(['"', '\'', '\u{201d}', '\u{2019}', ')', ']', '»', '*']);
    trimmed.ends_with(['.', '!', '?', ':', '…', ';'])
}

/// "12", "Page 12", "- 12 -", "12 of 40", "xii": a running page number.
fn is_page_number(text: &str) -> bool {
    let lower = text.to_lowercase();
    let core = lower.trim_matches(|c: char| c == '-' || c == '–' || c == '—' || c.is_whitespace());
    let core = core.strip_prefix("page").map_or(core, str::trim);
    let number = core.split(" of ").next().unwrap_or(core).trim();
    !number.is_empty() && number.len() <= 8 && (number.chars().all(|c| c.is_ascii_digit()) || is_roman(number))
}

/// A lower-case Roman numeral up to 399, written the usual way.
fn is_roman(text: &str) -> bool {
    const TENS: [&str; 10] = ["", "x", "xx", "xxx", "xl", "l", "lx", "lxx", "lxxx", "xc"];
    const ONES: [&str; 10] = ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix"];
    (1..400).any(|n: usize| format!("{}{}{}", "c".repeat(n / 100), TENS[n / 10 % 10], ONES[n % 10]) == text)
}

/// Text compared loosely: letters and digits only, in lower case.
fn normalized(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::plain_text;

    fn lines(text: &str, size: f32) -> Vec<TextLine> {
        text.lines().map(|l| TextLine { text: l.to_owned(), size, estimated: false }).collect()
    }

    fn texts(document: &Document) -> Vec<String> {
        document
            .blocks
            .iter()
            .map(|b| match b {
                Block::Heading(level, c) => format!("h{level} {}", plain_text(c, &[])),
                Block::Paragraph(c) => plain_text(c, &[]),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn lines_become_paragraphs_and_broken_words_are_mended() {
        let page = "The quick brown fox jumps over the lazy\n\
                    dog and keeps on running far across the\n\
                    green fields of the coun-\n\
                    try until night.\n\
                    A new paragraph starts here and it runs\n\
                    on to the foot of the page without";
        let mut document = Document::default();
        read(&mut document, &[], vec![lines(page, 0.0)]);
        let found = texts(&document);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("lazy dog") && found[0].contains("country until night."));
        assert!(found[1].ends_with("without"));
    }

    #[test]
    fn a_paragraph_carries_over_the_page_and_headings_come_from_contents() {
        let pages = vec![
            lines("Chapter text that goes on and on across\nthe whole page, line after line, to the\n7", 0.0),
            lines("8\nend of the sentence.\n\nNext one.", 0.0),
        ];
        let toc = [TocEntry { title: "Chapter One".into(), depth: 0, target: Some((0, String::new())) }];
        let mut document = Document::default();
        read(&mut document, &toc, pages);
        let found = texts(&document);
        assert_eq!(found[0], "h1 Chapter One");
        assert!(found[1].ends_with("to the end of the sentence."), "{found:?}");
        assert_eq!(found[2], "Next one.");
        assert_eq!(found.len(), 3, "{found:?}");
    }

    #[test]
    fn larger_type_makes_headings_and_short_lines_end_paragraphs() {
        let mut page = lines("Page 1", 9.0);
        page.extend(lines("A Reference Guide", 20.0));
        page.extend(lines("Purpose and scope", 14.0));
        page.extend(lines(
            "My preferred starting point for a project is the one that\nthe brief settles first and then keeps\nAnother paragraph that begins after a short line and keeps on\ngoing well past the end of the line.",
            10.0,
        ));
        let mut document = Document::default();
        read(&mut document, &[], vec![page]);
        let found = texts(&document);
        assert_eq!(found[0], "h1 A Reference Guide");
        assert_eq!(found[1], "h2 Purpose and scope");
        assert!(found[2].ends_with("then keeps"), "{found:?}");
        assert!(found[3].starts_with("Another paragraph"), "{found:?}");
    }

    #[test]
    fn page_numbers_are_recognised() {
        for text in ["12", "Page 12", "- 12 -", "12 of 40", "xii", "— 3 —"] {
            assert!(is_page_number(text), "{text}");
        }
        for text in ["12 Angry Men", "Chapter 3", "civil"] {
            assert!(!is_page_number(text), "{text}");
        }
    }
}

//! A document as Markdown (CommonMark with GitHub's tables and
//! strikethrough). The title and authors go in YAML front matter; pictures
//! are linked from the folder they are written to.

use super::{Block, Document, Inline, Style};

pub(super) fn write(document: &Document, folder: &str) -> String {
    let mut out = String::new();
    if !document.title.is_empty() || !document.authors.is_empty() {
        out.push_str("---\n");
        if !document.title.is_empty() {
            out.push_str(&format!("title: {}\n", yaml_string(&document.title)));
        }
        if !document.authors.is_empty() {
            out.push_str(&format!("author: {}\n", yaml_string(&document.authors)));
        }
        if !document.language.is_empty() {
            out.push_str(&format!("lang: {}\n", yaml_string(&document.language)));
        }
        out.push_str("---\n\n");
    }
    let mut previous_was_item = false;
    for block in &document.blocks {
        let is_item = matches!(block, Block::ListItem { .. });
        if previous_was_item && !is_item {
            out.push('\n');
        }
        match block {
            Block::Heading(level, content) => {
                let text = inline(content, document, folder, false).replace("\\\n", " ").replace('\n', " ");
                out.push_str(&format!("{} {}\n\n", "#".repeat(usize::from(*level).clamp(1, 6)), text.trim()));
            }
            Block::Paragraph(content) => {
                out.push_str(&inline(content, document, folder, true));
                out.push_str("\n\n");
            }
            Block::Quote(content) => {
                for line in inline(content, document, folder, true).lines() {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::ListItem { depth, number, content } => {
                let marker = number.map_or_else(|| "-".to_owned(), |n| format!("{n}."));
                let indent = "   ".repeat(usize::from(*depth));
                let text = inline(content, document, folder, false);
                let continuation = format!("\n{indent}{}", " ".repeat(marker.len() + 1));
                out.push_str(&format!("{indent}{marker} {}\n", text.replace('\n', &continuation)));
            }
            Block::Preformatted(text) => {
                let fence = if text.contains("```") { "~~~~" } else { "```" };
                out.push_str(&format!("{fence}\n{text}\n{fence}\n\n"));
            }
            Block::Table { rows, header } => {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let cell = |content: &Vec<super::Inline>| {
                    inline(content, document, folder, false).replace('|', "\\|").replace('\n', "<br>")
                };
                let row_text = |row: &Vec<Vec<super::Inline>>| {
                    let mut cells: Vec<String> = row.iter().map(cell).collect();
                    cells.resize(columns, String::new());
                    format!("| {} |\n", cells.join(" | "))
                };
                let mut body = rows.iter();
                if *header {
                    if let Some(first) = body.next() {
                        out.push_str(&row_text(first));
                    }
                } else {
                    out.push_str(&format!("|{}\n", " |".repeat(columns)));
                }
                out.push_str(&format!("|{}\n", " --- |".repeat(columns)));
                for row in body {
                    out.push_str(&row_text(row));
                }
                out.push('\n');
            }
            Block::Rule => out.push_str("* * *\n\n"),
        }
        previous_was_item = is_item;
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

fn yaml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Inline content as Markdown. `block_start` escapes what would otherwise
/// start a heading, quote or list at the start of a line.
fn inline(content: &[Inline], document: &Document, folder: &str, block_start: bool) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < content.len() {
        match &content[i] {
            Inline::Break => out.push_str("\\\n"),
            Inline::Image(index) => {
                if let Some(image) = document.images.get(*index) {
                    out.push_str(&format!("![{}]({}/{})", escape(&image.alt), url_path(folder), url_path(&image.name)));
                }
            }
            Inline::Text { link: Some(href), .. } => {
                // Runs of one link, whatever their emphasis, become one link.
                let mut text = String::new();
                while let Some(Inline::Text { text: t, style, link: Some(h) }) = content.get(i)
                    && h == href
                {
                    text.push_str(&styled(t, *style));
                    i += 1;
                }
                let label = if text.trim().is_empty() { escape(href) } else { text };
                out.push_str(&format!("[{label}](<{}>)", href.replace('>', "%3E")));
                continue;
            }
            Inline::Text { text, style, link: None } => out.push_str(&styled(text, *style)),
        }
        i += 1;
    }
    if block_start { escape_line_starts(&out) } else { out }
}

/// Text with its emphasis marks, white space kept outside them as Markdown requires.
fn styled(text: &str, style: Style) -> String {
    if style.code {
        let fence = if text.contains('`') { "``" } else { "`" };
        let inner = text.trim();
        if inner.is_empty() {
            return text.to_owned();
        }
        let (lead, tail) = edges(text);
        return format!("{lead}{fence}{inner}{fence}{tail}");
    }
    let escaped = escape(text);
    let inner = escaped.trim();
    if inner.is_empty() {
        return escaped;
    }
    let (lead, tail) = edges(&escaped);
    let mut marked = inner.to_owned();
    if style.superscript {
        marked = format!("<sup>{marked}</sup>");
    } else if style.subscript {
        marked = format!("<sub>{marked}</sub>");
    }
    if style.strike {
        marked = format!("~~{marked}~~");
    }
    if style.italic {
        marked = format!("*{marked}*");
    }
    if style.bold {
        marked = format!("**{marked}**");
    }
    format!("{lead}{marked}{tail}")
}

fn edges(text: &str) -> (&str, &str) {
    let lead = &text[..text.len() - text.trim_start().len()];
    let tail = &text[text.trim_end().len()..];
    (lead, tail)
}

/// Escapes the characters that would read as Markdown syntax inside a line.
fn escape(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        // An underscore inside a word cannot start emphasis; one tilde cannot strike through.
        let inside_word =
            i > 0 && chars[i - 1].is_alphanumeric() && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
        let special = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' => true,
            '_' => !inside_word,
            '~' => chars.get(i + 1) == Some(&'~') || (i > 0 && chars[i - 1] == '~'),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Escapes what would start a heading, list or block at the start of a line.
fn escape_line_starts(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let trimmed = line.trim_start();
            let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
            let numbered = digits > 0 && matches!(trimmed[digits..].chars().next(), Some('.' | ')'));
            if numbered {
                let at = line.len() - trimmed.len() + digits;
                format!("{}\\{}", &line[..at], &line[at..])
            } else if trimmed.starts_with(['#', '+', '-', '=', '>', '|']) {
                format!("\\{trimmed}")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn url_path(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            _ => out.push(c),
        }
    }
    out
}

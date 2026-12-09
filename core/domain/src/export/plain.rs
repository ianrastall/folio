//! A document as plain text: headings underlined or set apart, paragraphs
//! separated by blank lines, lists marked, table cells separated by tabs.
//! Lines are not wrapped. Links show their address after their text.

use super::{Block, Document, Inline, plain_text};

pub(super) fn write(document: &Document) -> String {
    let mut out = String::new();
    if !document.title.is_empty() {
        out.push_str(&document.title);
        out.push('\n');
        if !document.authors.is_empty() {
            out.push_str(&document.authors);
            out.push('\n');
        }
        out.push('\n');
    }
    let mut previous_was_item = false;
    for block in &document.blocks {
        let is_item = matches!(block, Block::ListItem { .. });
        if previous_was_item && !is_item {
            out.push('\n');
        }
        match block {
            Block::Heading(level, content) => {
                let text = text(content, document).replace('\n', " ");
                let text = text.trim();
                out.push('\n');
                out.push_str(text);
                out.push('\n');
                match level {
                    1 => out.push_str(&"=".repeat(text.chars().count())),
                    2 => out.push_str(&"-".repeat(text.chars().count())),
                    _ => {}
                }
                if *level <= 2 {
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::Paragraph(content) => {
                out.push_str(&text(content, document));
                out.push_str("\n\n");
            }
            Block::Quote(content) => {
                for line in text(content, document).lines() {
                    out.push_str("    ");
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::ListItem { depth, number, content } => {
                let marker = number.map_or_else(|| "•".to_owned(), |n| format!("{n}."));
                let indent = "  ".repeat(usize::from(*depth));
                out.push_str(&format!("{indent}{marker} {}\n", text(content, document).replace('\n', " ")));
            }
            Block::Preformatted(code) => {
                out.push_str(code);
                out.push_str("\n\n");
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    let cells: Vec<String> = row.iter().map(|c| text(c, document).replace(['\n', '\t'], " ")).collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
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
    // Windows editors expect CRLF line ends in a .txt file.
    out.replace('\n', "\r\n")
}

/// Inline content as text, with each link's address after it when the text does not show it.
fn text(content: &[Inline], document: &Document) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < content.len() {
        if let Inline::Text { link: Some(href), .. } = &content[i] {
            let mut label = String::new();
            while let Some(Inline::Text { text, link: Some(h), .. }) = content.get(i)
                && h == href
            {
                label.push_str(text);
                i += 1;
            }
            let shown = href.strip_prefix("mailto:").unwrap_or(href);
            if label.trim() == shown || label.trim() == href {
                out.push_str(&label);
            } else {
                out.push_str(&format!("{label} <{shown}>"));
            }
            continue;
        }
        out.push_str(&plain_text(&content[i..=i], &document.images));
        i += 1;
    }
    out
}

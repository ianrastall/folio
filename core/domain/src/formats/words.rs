//! A page's text as words with boxes, for search and selection on pages
//! drawn as pictures (DjVu text layers, XPS glyph runs). The words are
//! joined into one text in reading order, with a space between words and a
//! line break between lines. A part of a word is measured from its
//! characters' spans where the format gives them (XPS), and as an even
//! share of the word's box otherwise (DjVu).

use crate::book::{PageHit, PagePoint, SearchOptions, Selection, TextRect};
use crate::pdf::MAX_PAGE_HITS;
use crate::text::collapse_whitespace;

/// Characters of context on each side of a match.
const CONTEXT: usize = 40;

/// A word of a page's text layer, where it is, and where it falls in the page text.
#[derive(Debug, Clone)]
pub(super) struct Word {
    rect: TextRect,
    line: usize,
    /// Character range in [`WordLayout::chars`].
    start: usize,
    end: usize,
    text: String,
    /// Each character's left and right edge, where known.
    spans: Option<Vec<(f32, f32)>>,
}

impl Word {
    /// The left and right edge of the word's characters `from..to` (offsets in the word).
    fn part(&self, from: usize, to: usize) -> (f32, f32) {
        if let Some(spans) = &self.spans {
            let chosen = &spans[from..to];
            let left = chosen.iter().map(|s| s.0).fold(f32::MAX, f32::min);
            let right = chosen.iter().map(|s| s.1).fold(f32::MIN, f32::max);
            return (left, right);
        }
        let n = (self.end - self.start) as f32;
        let width = self.rect.right - self.rect.left;
        (self.rect.left + width * from as f32 / n, self.rect.left + width * to as f32 / n)
    }

    /// The character (offset in the word) nearest a horizontal position.
    fn offset_at(&self, x: f32) -> usize {
        let n = self.end - self.start;
        if let Some(spans) = &self.spans {
            return spans
                .iter()
                .enumerate()
                .map(|(i, s)| (i, (x - (s.0 + s.1) / 2.0).abs()))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(0, |(i, _)| i);
        }
        let width = (self.rect.right - self.rect.left).max(f32::EPSILON);
        (((x - self.rect.left) / width) * n as f32).floor().clamp(0.0, (n - 1) as f32) as usize
    }
}

/// A page's words in reading order, joined into one text with a space
/// between words and a line break between lines.
#[derive(Debug, Default)]
pub(crate) struct WordLayout {
    words: Vec<Word>,
    chars: Vec<char>,
}

impl WordLayout {
    /// Adds a word of the given line (numbers only need to differ between lines), in reading order.
    pub(crate) fn push(&mut self, text: &str, rect: TextRect, line: usize) {
        let text = text.trim();
        if !text.is_empty() {
            self.words.push(Word { rect, line, start: 0, end: 0, text: text.to_owned(), spans: None });
        }
    }

    /// Adds a word with each character's left and right edge.
    pub(crate) fn push_spans(&mut self, text: &str, rect: TextRect, line: usize, spans: Vec<(f32, f32)>) {
        if text.is_empty() {
            return;
        }
        let spans = (spans.len() == text.chars().count()).then_some(spans);
        self.words.push(Word { rect, line, start: 0, end: 0, text: text.to_owned(), spans });
    }

    /// The page's text: words joined by spaces, lines by line breaks.
    pub(crate) fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub(crate) fn finish(&mut self) {
        let mut previous = None;
        for word in &mut self.words {
            if let Some(line) = previous {
                self.chars.push(if line == word.line { ' ' } else { '\n' });
            }
            word.start = self.chars.len();
            self.chars.extend(word.text.chars());
            word.end = self.chars.len();
            previous = Some(word.line);
        }
    }

    /// Rectangles covering characters `start..end`, one per line; a part of a
    /// word is measured as an even share of its box.
    fn rects(&self, start: usize, end: usize) -> Vec<TextRect> {
        let mut rects: Vec<(usize, TextRect)> = Vec::new();
        for word in self.words.iter().filter(|w| w.start < end && start < w.end) {
            let (left, right) = word.part(start.max(word.start) - word.start, end.min(word.end) - word.start);
            let part = TextRect { left, right, ..word.rect };
            match rects.last_mut() {
                Some((line, rect)) if *line == word.line => {
                    rect.left = rect.left.min(part.left);
                    rect.top = rect.top.min(part.top);
                    rect.right = rect.right.max(part.right);
                    rect.bottom = rect.bottom.max(part.bottom);
                }
                _ => rects.push((word.line, part)),
            }
        }
        rects.into_iter().map(|(_, r)| r).collect()
    }

    pub(crate) fn search(&self, query: &str, options: SearchOptions) -> Vec<PageHit> {
        let fold = |c: char| {
            if c.is_whitespace() {
                ' '
            } else if options.match_case {
                c
            } else {
                c.to_lowercase().next().unwrap_or(c)
            }
        };
        let needle: Vec<char> = collapse_whitespace(query).chars().map(fold).collect();
        if needle.is_empty() || needle.len() > self.chars.len() {
            return Vec::new();
        }
        let haystack: Vec<char> = self.chars.iter().copied().map(fold).collect();
        let word_char = |i: usize| haystack.get(i).is_some_and(|c| c.is_alphanumeric());
        let mut hits = Vec::new();
        let mut at = 0;
        while at + needle.len() <= haystack.len() && hits.len() < MAX_PAGE_HITS {
            let end = at + needle.len();
            let whole = !options.whole_word || ((at == 0 || !word_char(at - 1)) && !word_char(end));
            if haystack[at..end] == needle[..] && whole {
                let before = at.saturating_sub(CONTEXT);
                let after = (end + CONTEXT).min(self.chars.len());
                let mut context = collapse_whitespace(&self.chars[before..after].iter().collect::<String>());
                if before > 0 {
                    context.insert(0, '…');
                }
                if after < self.chars.len() {
                    context.push('…');
                }
                hits.push(PageHit { rects: self.rects(at, end), context });
                at = end;
            } else {
                at += 1;
            }
        }
        hits
    }

    /// The character under a point, or the nearest one; lines weigh more
    /// than columns, so a point beside a line picks that line.
    fn char_at(&self, point: PagePoint) -> Option<usize> {
        let word = self
            .words
            .iter()
            .map(|w| {
                let dx = (w.rect.left - point.x).max(point.x - w.rect.right).max(0.0);
                let dy = (w.rect.top - point.y).max(point.y - w.rect.bottom).max(0.0);
                (dx + dy * 4.0, w)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?
            .1;
        Some(word.start + word.offset_at(point.x))
    }

    pub(crate) fn select(&self, from: PagePoint, to: PagePoint, by_word: bool) -> Selection {
        let (Some(a), Some(b)) = (self.char_at(from), self.char_at(to)) else {
            return Selection::default();
        };
        let (mut start, mut end) = (a.min(b), a.max(b) + 1);
        if by_word {
            if let Some(w) = self.words.iter().find(|w| w.start <= start && start < w.end) {
                start = w.start;
            }
            if let Some(w) = self.words.iter().find(|w| w.start < end && end <= w.end) {
                end = w.end;
            }
        }
        Selection { text: self.chars[start..end].iter().collect(), rects: self.rects(start, end) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(lines: &[&[(&str, u32)]]) -> WordLayout {
        // Words 10 units per character, lines 20 units apart, on a 1000 × 1000 page.
        let mut page = WordLayout::default();
        for (n, line) in lines.iter().enumerate() {
            let mut x = 0;
            for &(text, gap) in line.iter() {
                x += gap;
                let width = text.chars().count() as f32 * 10.0;
                let top = n as f32 * 20.0;
                page.words.push(Word {
                    rect: TextRect {
                        left: x as f32 / 1000.0,
                        top: top / 1000.0,
                        right: (x as f32 + width) / 1000.0,
                        bottom: (top + 10.0) / 1000.0,
                    },
                    line: n,
                    start: 0,
                    end: 0,
                    text: text.to_owned(),
                    spans: None,
                });
                x += width as u32;
            }
        }
        page.finish();
        page
    }

    #[test]
    fn joins_words_and_lines() {
        let page = layout(&[&[("The", 0), ("quick", 10)], &[("brown", 0), ("fox", 10)]]);
        assert_eq!(page.chars.iter().collect::<String>(), "The quick\nbrown fox");
    }

    #[test]
    fn finds_across_lines_and_measures_parts_of_words() {
        let page = layout(&[&[("The", 0), ("quick", 10)], &[("brown", 0), ("fox", 10)]]);
        let hits = page.search("QUICK brown", SearchOptions::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rects.len(), 2);
        assert_eq!(hits[0].context, "The quick brown fox");
        assert!(page.search("QUICK", SearchOptions { match_case: true, whole_word: false }).is_empty());

        let part = page.search("ui", SearchOptions::default());
        let r = part[0].rects[0];
        assert!((r.left - 0.05).abs() < 1e-4 && (r.right - 0.07).abs() < 1e-4, "{r:?}");
        assert!(page.search("ui", SearchOptions { match_case: false, whole_word: true }).is_empty());
        assert_eq!(page.search("fox", SearchOptions { match_case: false, whole_word: true }).len(), 1);
    }

    #[test]
    fn selects_between_points_in_reading_order() {
        let page = layout(&[&[("The", 0), ("quick", 10)], &[("brown", 0), ("fox", 10)]]);
        // From inside "quick" (its "i") to inside "brown" (its "o"), dragged backwards.
        let to = PagePoint { x: 0.065, y: 0.005 };
        let from = PagePoint { x: 0.025, y: 0.025 };
        assert_eq!(page.select(from, to, false).text, "ick\nbro");
        assert_eq!(page.select(from, to, true).text, "quick\nbrown");
        // A point beside a line picks the end of that line.
        let beside = PagePoint { x: 0.5, y: 0.006 };
        assert_eq!(page.select(beside, beside, true).text, "quick");
    }
}

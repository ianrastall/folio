//! DjVu: scanned books and papers, read with djvu-rs.
//!
//! Pages are drawn by djvu-rs at the size asked for. Contents come from the
//! document's bookmarks (NAVM). Where a page has a hidden text layer (the
//! output of OCR), its words, with their boxes, give search and selection.
//! Indirect documents, whose pages are separate files beside the index
//! file, are read from that folder only.

use std::path::{Component, Path, PathBuf};

use djvu_rs::djvu_render::{RenderOptions, render_pixmap};
use djvu_rs::text::{TextZone, TextZoneKind};
use djvu_rs::{DjVuBookmark, DjVuDocument, DocError, Rotation};

use crate::book::{Content, Loaded, PageHit, PagePoint, Pages, SearchOptions, Selection, TextRect};
use crate::pdf::MAX_PAGE_HITS;
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result, TocEntry};

/// Characters of context on each side of a match.
const CONTEXT: usize = 40;
/// Decoded page layers kept between renders, least recently drawn dropped first.
const CACHE_BUDGET: usize = 256 * 1024 * 1024;
/// The largest drawing djvu-rs makes of a page shown above its own size, in pixels.
const MAX_UPSCALE_PIXELS: u64 = 24_000_000;

fn damaged(page: Option<u32>, error: &DocError) -> Error {
    match page {
        Some(page) => {
            Error::new(ErrorKind::Damaged, format!("Page {} of the DjVu book could not be read: {error}.", page + 1))
        }
        None => Error::new(ErrorKind::Damaged, format!("The DjVu book could not be read: {error}.")),
    }
}

pub fn load(path: &Path) -> Result<Loaded> {
    let data = std::fs::read(path).map_err(|e| Error::io("The book could not be opened", &e))?;
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let document = DjVuDocument::parse_with_resolver(&data, Some(move |name: &str| component(&folder, name)))
        .map_err(|e| damaged(None, &e))?;
    if document.page_count() == 0 {
        return Err(Error::new(ErrorKind::Damaged, "The DjVu book has no pages."));
    }

    let mut pages = Vec::with_capacity(document.page_count());
    let mut has_text = false;
    for index in 0..document.page_count() {
        let page = document.page(index).map_err(|e| damaged(Some(index as u32), &e))?;
        let dpi = f32::from(page.dpi().max(1));
        let (width, height) = (f32::from(page.width()), f32::from(page.height()));
        let (width, height) = if quarter_turn(page.rotation()) { (height, width) } else { (width, height) };
        pages.push((width * 72.0 / dpi, height * 72.0 / dpi));
        has_text |= page.find_chunk(b"TXTz").is_some() || page.find_chunk(b"TXTa").is_some();
    }

    let metadata = document.metadata().ok().flatten().unwrap_or_default();
    let title = metadata
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let page_ids: Vec<String> = document
        .component_directory()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.kind == 'P')
        .map(|c| c.id)
        .collect();
    let mut toc = Vec::new();
    outline(document.bookmarks(), 0, &page_ids, pages.len(), &mut toc);

    Ok(Loaded {
        title: title.trim().to_owned(),
        authors: metadata.author.unwrap_or_default().trim().to_owned(),
        language: String::new(),
        right_to_left: false,
        pages,
        spine: Vec::new(),
        toc,
        content: Content::Paged(std::sync::Arc::new(DjvuBook { document, has_text })),
    })
}

/// A page file of an indirect document: a plain relative name inside the
/// document's own folder, never an absolute path or one that climbs out.
fn component(folder: &Path, name: &str) -> std::result::Result<Vec<u8>, DocError> {
    let relative = Path::new(name.strip_prefix("file://").unwrap_or(name));
    if relative.as_os_str().is_empty() || !relative.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(DocError::IndirectResolve(name.to_owned()));
    }
    let path: PathBuf = folder.join(relative);
    std::fs::read(path).map_err(|_| DocError::IndirectResolve(name.to_owned()))
}

/// The size, before rotation, to have djvu-rs draw a page of `nw` × `nh`
/// pixels that is to be shown `w` pixels wide; Folio resizes from there.
/// djvu-rs places a page's layers exactly at its own size, half and twice
/// it, but at other sizes the image drifts from its text layer, and at a
/// quarter and below its strokes thicken. So a page is drawn at half size
/// when shown at half or less, twice its size when shown larger than itself
/// (within [`MAX_UPSCALE_PIXELS`]), and its own size otherwise.
fn drawing_size(nw: u32, nh: u32, w: u32) -> (u32, u32) {
    if w > nw && u64::from(nw * 2) * u64::from(nh * 2) <= MAX_UPSCALE_PIXELS {
        (nw * 2, nh * 2)
    } else if w <= nw / 2 {
        (nw.div_ceil(2), nh.div_ceil(2))
    } else {
        (nw, nh)
    }
}

fn quarter_turn(rotation: Rotation) -> bool {
    matches!(rotation, Rotation::Ccw90 | Rotation::Cw90)
}

fn outline(marks: &[DjVuBookmark], depth: u32, page_ids: &[String], count: usize, out: &mut Vec<TocEntry>) {
    for mark in marks {
        let title = collapse_whitespace(&mark.title);
        if !title.is_empty() {
            let target = bookmark_page(&mark.url, page_ids).filter(|&p| p < count).map(|p| (p as u32, String::new()));
            out.push(TocEntry { title, depth, target });
        }
        outline(&mark.children, depth + 1, page_ids, count, out);
    }
}

/// The page a bookmark points at: `#12` and `#page=12` count from 1, and
/// `#name` names a page file of the document.
fn bookmark_page(url: &str, page_ids: &[String]) -> Option<usize> {
    let fragment = url.trim().strip_prefix('#')?;
    let number =
        fragment.strip_prefix("page").map(|rest| rest.trim_start_matches(['=', '_'])).unwrap_or(fragment).trim();
    if let Ok(n) = number.parse::<usize>() {
        return Some(n.max(1) - 1);
    }
    page_ids.iter().position(|id| id == fragment)
}

struct DjvuBook {
    document: DjVuDocument,
    has_text: bool,
}

impl Pages for DjvuBook {
    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        let source = self.page(page)?;
        let (width, height) = (width.max(1), height.max(1));
        // djvu-rs takes the size before the page's own rotation.
        let w = if quarter_turn(source.rotation()) { height } else { width };
        let (nw, nh) = (u32::from(source.width()).max(1), u32::from(source.height()).max(1));
        let (w, h) = drawing_size(nw, nh, w);
        let options = RenderOptions::new(w, h).with_permissive(true);
        let pixmap = render_pixmap(source, &options).map_err(|e| {
            Error::new(ErrorKind::Damaged, format!("Page {} of the DjVu book could not be drawn: {e}.", page + 1))
        })?;
        self.document.enforce_cache_budget(CACHE_BUDGET, &[page as usize]);
        let (mut rgba, w, h) = (pixmap.data, pixmap.width, pixmap.height);
        if (w, h) != (width, height) {
            let image = image::RgbaImage::from_raw(w, h, rgba)
                .ok_or_else(|| Error::new(ErrorKind::Damaged, "A DjVu page was drawn at the wrong size."))?;
            rgba = image::imageops::resize(&image, width, height, image::imageops::FilterType::CatmullRom).into_raw();
        }
        // RGBA to opaque BGRA, on white where a page is transparent.
        for px in rgba.as_chunks_mut::<4>().0 {
            let a = u32::from(px[3]);
            let over = |c: u8| ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8;
            let (r, g, b) = (over(px[0]), over(px[1]), over(px[2]));
            px.copy_from_slice(&[b, g, r, 255]);
        }
        Ok(rgba)
    }

    fn searchable(&self) -> bool {
        self.has_text
    }

    fn search(&self, page: u32, query: &str, options: SearchOptions) -> Result<Vec<PageHit>> {
        let layout = self.layout(page)?;
        Ok(layout.search(query, options))
    }

    fn select(&self, page: u32, from: PagePoint, to: PagePoint, by_word: bool) -> Result<Selection> {
        let layout = self.layout(page)?;
        Ok(layout.select(from, to, by_word))
    }
}

impl DjvuBook {
    fn page(&self, page: u32) -> Result<&djvu_rs::DjVuPage> {
        self.document.page(page as usize).map_err(|e| damaged(Some(page), &e))
    }

    fn layout(&self, page: u32) -> Result<TextLayout> {
        if !self.has_text {
            return Ok(TextLayout::default());
        }
        let source = self.page(page)?;
        let (mut w, mut h) = (u32::from(source.width()).max(1), u32::from(source.height()).max(1));
        if quarter_turn(source.rotation()) {
            (w, h) = (h, w);
        }
        let Some(layer) = source.text_layer_at_size(w, h).map_err(|e| damaged(Some(page), &e))? else {
            return Ok(TextLayout::default());
        };
        let mut layout = TextLayout::default();
        let mut lines = 0;
        for zone in &layer.zones {
            layout.collect(zone, None, &mut lines, w as f32, h as f32);
        }
        layout.finish();
        Ok(layout)
    }
}

/// A word of a page's text layer, where it is, and where it falls in the page text.
#[derive(Debug, Clone)]
struct Word {
    rect: TextRect,
    line: usize,
    /// Character range in [`TextLayout::chars`].
    start: usize,
    end: usize,
    text: String,
}

/// A page's words in reading order, joined into one text with a space
/// between words and a line break between lines.
#[derive(Debug, Default)]
struct TextLayout {
    words: Vec<Word>,
    chars: Vec<char>,
}

impl TextLayout {
    fn collect(&mut self, zone: &TextZone, line: Option<usize>, lines: &mut usize, w: f32, h: f32) {
        let push = |zone: &TextZone, line: usize, words: &mut Vec<Word>| {
            let text = zone.text.trim();
            if text.is_empty() || zone.rect.width == 0 || zone.rect.height == 0 {
                return;
            }
            let r = &zone.rect;
            let rect = TextRect {
                left: r.x as f32 / w,
                top: r.y as f32 / h,
                right: (r.x + r.width) as f32 / w,
                bottom: (r.y + r.height) as f32 / h,
            };
            words.push(Word { rect, line, start: 0, end: 0, text: text.to_owned() });
        };
        match zone.kind {
            TextZoneKind::Word | TextZoneKind::Character => {
                let line = line.unwrap_or_else(|| next(lines));
                push(zone, line, &mut self.words);
            }
            TextZoneKind::Line => {
                let line = next(lines);
                if zone.children.is_empty() {
                    push(zone, line, &mut self.words);
                }
                for child in &zone.children {
                    self.collect(child, Some(line), lines, w, h);
                }
            }
            _ if zone.children.is_empty() => {
                let line = next(lines);
                push(zone, line, &mut self.words);
            }
            _ => {
                for child in &zone.children {
                    self.collect(child, line, lines, w, h);
                }
            }
        }
    }

    fn finish(&mut self) {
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
            let n = (word.end - word.start) as f32;
            let width = word.rect.right - word.rect.left;
            let from = (start.max(word.start) - word.start) as f32 / n;
            let to = (end.min(word.end) - word.start) as f32 / n;
            let part =
                TextRect { left: word.rect.left + width * from, right: word.rect.left + width * to, ..word.rect };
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

    fn search(&self, query: &str, options: SearchOptions) -> Vec<PageHit> {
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
        let n = word.end - word.start;
        let width = (word.rect.right - word.rect.left).max(f32::EPSILON);
        let offset = (((point.x - word.rect.left) / width) * n as f32).floor().clamp(0.0, (n - 1) as f32);
        Some(word.start + offset as usize)
    }

    fn select(&self, from: PagePoint, to: PagePoint, by_word: bool) -> Selection {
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

fn next(lines: &mut usize) -> usize {
    *lines += 1;
    *lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(lines: &[&[(&str, u32)]]) -> TextLayout {
        // Words 10 units per character, lines 20 units apart, on a 1000 × 1000 page.
        let mut page = TextLayout::default();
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

    #[test]
    fn pages_are_drawn_at_half_their_own_or_twice_their_size() {
        assert_eq!(drawing_size(2000, 2800, 2500), (4000, 5600));
        assert_eq!(drawing_size(2160, 2940, 2160), (2160, 2940));
        assert_eq!(drawing_size(2160, 2940, 1081), (2160, 2940));
        assert_eq!(drawing_size(2160, 2940, 1080), (1080, 1470));
        assert_eq!(drawing_size(2161, 2941, 200), (1081, 1471));
        // Too large to double: drawn at its own size and scaled up.
        assert_eq!(drawing_size(5000, 7000, 6000), (5000, 7000));
    }

    #[test]
    fn bookmarks_point_at_pages_by_number_or_name() {
        let ids = vec!["p0001.djvu".to_owned(), "p0002.djvu".to_owned()];
        assert_eq!(bookmark_page("#2", &ids), Some(1));
        assert_eq!(bookmark_page("#page=1", &ids), Some(0));
        assert_eq!(bookmark_page("#p0002.djvu", &ids), Some(1));
        assert_eq!(bookmark_page("https://example.com", &ids), None);
    }

    #[test]
    fn indirect_pages_stay_in_the_book_folder() {
        let folder = Path::new("C:/books");
        for name in ["../secret.djvu", "C:/Windows/win.ini", "", "/etc/passwd", "a/../../b"] {
            assert!(component(folder, name).is_err(), "{name}");
        }
    }
}

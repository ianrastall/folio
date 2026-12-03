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

use super::words::WordLayout;
use crate::book::{Content, Loaded, PageHit, PagePoint, Pages, SearchOptions, Selection, TextRect};
use crate::browse::{Fact, Inspection, Region};
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result, TocEntry};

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
    fn pixel_size(&self, page: u32) -> Option<(u32, u32)> {
        let source = self.page(page).ok()?;
        let (w, h) = (u32::from(source.width()).max(1), u32::from(source.height()).max(1));
        Some(if quarter_turn(source.rotation()) { (h, w) } else { (w, h) })
    }

    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        let pixmap = self.draw(page, (width, height))?;
        let rgba = crate::scale::resize_rgba(
            &pixmap.data,
            (pixmap.width, pixmap.height),
            (width.max(1), height.max(1)),
            crate::scale::FilterType::CatmullRom,
            true,
        )?;
        Ok(super::comic::onto_paper(rgba))
    }

    fn render_region(&self, page: u32, region: Region) -> Result<Vec<u8>> {
        let (width, height) = region.full_size();
        let pixmap = self.draw(page, (width.round() as u32, height.round() as u32))?;
        let rgba = region.crop(&pixmap.data, (pixmap.width, pixmap.height), true)?;
        Ok(super::comic::onto_paper(rgba))
    }

    fn inspect(&self, page: u32, _file_size: Option<u64>) -> Result<Inspection> {
        let source = self.page(page)?;
        let native = self.pixel_size(page);
        let has_text = source.find_chunk(b"TXTz").is_some() || source.find_chunk(b"TXTa").is_some();
        let mut facts = vec![Fact::new("Text layer", if has_text { "Yes" } else { "No" })];
        if source.dpi() > 0 {
            facts.push(Fact::new("Scan resolution", format!("{} dpi", source.dpi())));
        }
        if let Some((w, h)) = native {
            facts.push(Fact::new("Page image", format!("{w} × {h} px")));
        }
        let has_layer = |chunk| source.find_chunk(chunk).is_some();
        if has_layer(b"BG44") || has_layer(b"FG44") || has_layer(b"FGbz") {
            facts.push(Fact::new("Scan colour", "Colour or greyscale"));
        } else if has_layer(b"Sjbz") {
            facts.push(Fact::new("Scan colour", "Black and white"));
        }
        Ok(Inspection { facts, native_size: native.map(|(w, h)| (w as f32, h as f32)), center: None })
    }

    fn searchable(&self) -> bool {
        self.has_text
    }

    fn text(&self, page: u32) -> Result<String> {
        Ok(self.layout(page)?.text())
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
    fn draw(&self, page: u32, (width, height): (u32, u32)) -> Result<djvu_rs::Pixmap> {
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
        Ok(pixmap)
    }

    fn page(&self, page: u32) -> Result<&djvu_rs::DjVuPage> {
        self.document.page(page as usize).map_err(|e| damaged(Some(page), &e))
    }

    fn layout(&self, page: u32) -> Result<WordLayout> {
        if !self.has_text {
            return Ok(WordLayout::default());
        }
        let source = self.page(page)?;
        let (mut w, mut h) = (u32::from(source.width()).max(1), u32::from(source.height()).max(1));
        if quarter_turn(source.rotation()) {
            (w, h) = (h, w);
        }
        let Some(layer) = source.text_layer_at_size(w, h).map_err(|e| damaged(Some(page), &e))? else {
            return Ok(WordLayout::default());
        };
        let mut layout = WordLayout::default();
        let mut lines = 0;
        for zone in &layer.zones {
            collect(&mut layout, zone, None, &mut lines, w as f32, h as f32);
        }
        layout.finish();
        Ok(layout)
    }
}

/// Adds the words of a text zone and its children, each line numbered.
fn collect(layout: &mut WordLayout, zone: &TextZone, line: Option<usize>, lines: &mut usize, w: f32, h: f32) {
    let push = |zone: &TextZone, line: usize, layout: &mut WordLayout| {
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
        layout.push(text, rect, line);
    };
    match zone.kind {
        TextZoneKind::Word | TextZoneKind::Character => {
            let line = line.unwrap_or_else(|| next(lines));
            push(zone, line, layout);
        }
        TextZoneKind::Line => {
            let line = next(lines);
            if zone.children.is_empty() {
                push(zone, line, layout);
            }
            for child in &zone.children {
                collect(layout, child, Some(line), lines, w, h);
            }
        }
        _ if zone.children.is_empty() => {
            let line = next(lines);
            push(zone, line, layout);
        }
        _ => {
            for child in &zone.children {
                collect(layout, child, line, lines, w, h);
            }
        }
    }
}

fn next(lines: &mut usize) -> usize {
    *lines += 1;
    *lines
}

#[cfg(test)]
mod tests {
    use super::*;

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

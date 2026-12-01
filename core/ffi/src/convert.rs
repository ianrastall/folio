//! Conversions between the domain types and the protobuf messages.

use folio_core::book::{PageHit, Selection, TextRect};
use folio_core::formats::FormatInfo;
use folio_core::{BookInfo, Drm, ErrorKind, Format, Layout, Position, RecentBook};

use crate::messages;

pub fn error_kind(kind: ErrorKind) -> messages::ErrorKind {
    match kind {
        ErrorKind::InvalidArgument => messages::ErrorKind::InvalidArgument,
        ErrorKind::NotFound => messages::ErrorKind::NotFound,
        ErrorKind::Io => messages::ErrorKind::Io,
        ErrorKind::Unsupported => messages::ErrorKind::Unsupported,
        ErrorKind::Damaged => messages::ErrorKind::Damaged,
        ErrorKind::Password => messages::ErrorKind::Password,
        ErrorKind::Engine => messages::ErrorKind::Engine,
        ErrorKind::Internal => messages::ErrorKind::Internal,
        ErrorKind::Drm => messages::ErrorKind::Drm,
    }
}

pub fn drm(drm: Option<Drm>) -> messages::DrmScheme {
    match drm {
        None => messages::DrmScheme::Unspecified,
        Some(Drm::Adobe) => messages::DrmScheme::Adobe,
        Some(Drm::ReadiumLcp) => messages::DrmScheme::ReadiumLcp,
        Some(Drm::Apple) => messages::DrmScheme::Apple,
        Some(Drm::Kindle) => messages::DrmScheme::Kindle,
        Some(Drm::Other) => messages::DrmScheme::Other,
    }
}

pub fn layout(layout: Layout) -> messages::BookLayout {
    match layout {
        Layout::Reflowable => messages::BookLayout::Reflowable,
        Layout::Paged => messages::BookLayout::Paged,
    }
}

pub fn format_info(info: &FormatInfo) -> messages::FormatInfo {
    messages::FormatInfo {
        name: info.name.to_owned(),
        extensions: info.extensions.iter().map(|e| (*e).to_owned()).collect(),
        layout: layout(info.layout) as i32,
    }
}

/// The original two formats keep their enum values; newer ones are known by name.
pub fn format(format: Option<Format>) -> messages::BookFormat {
    match format {
        Some(Format::Pdf) => messages::BookFormat::Pdf,
        Some(Format::Epub) => messages::BookFormat::Epub,
        Some(_) | None => messages::BookFormat::Unspecified,
    }
}

pub fn text_rect(r: &TextRect) -> messages::TextRect {
    messages::TextRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

pub fn page_hits(hits: &[PageHit]) -> messages::PageHits {
    messages::PageHits {
        hits: hits
            .iter()
            .map(|h| messages::PageHit { rects: h.rects.iter().map(text_rect).collect(), context: h.context.clone() })
            .collect(),
    }
}

pub fn selection(s: &Selection) -> messages::Selection {
    messages::Selection { text: s.text.clone(), rects: s.rects.iter().map(text_rect).collect() }
}

pub fn position_to_message(p: &Position) -> messages::Position {
    messages::Position { index: p.index, fraction: p.fraction, progress: p.progress, zoom: p.zoom }
}

pub fn position_from_message(p: &messages::Position) -> Position {
    Position { index: p.index, fraction: p.fraction, progress: p.progress, zoom: p.zoom }
}

pub fn book_to_message(info: &BookInfo) -> messages::BookInfo {
    messages::BookInfo {
        book_id: info.id,
        format: format(Some(info.format)) as i32,
        format_name: info.format.name().to_owned(),
        layout: layout(info.layout) as i32,
        searchable: info.searchable,
        path: info.path.to_string_lossy().into_owned(),
        title: info.title.clone(),
        authors: info.authors.clone(),
        pages: info.pages.iter().map(|&(width, height)| messages::PageSize { width, height }).collect(),
        spine: info.spine.iter().map(|s| messages::SpineItem { path: s.path.clone(), size: s.size }).collect(),
        toc: info
            .toc
            .iter()
            .map(|e| messages::TocEntry {
                title: e.title.clone(),
                depth: e.depth,
                has_target: e.target.is_some(),
                index: e.target.as_ref().map_or(0, |t| t.0),
                fragment: e.target.as_ref().map(|t| t.1.clone()).unwrap_or_default(),
            })
            .collect(),
        has_position: info.position.is_some(),
        position: info.position.as_ref().map(position_to_message),
        language: info.language.clone(),
        right_to_left: info.right_to_left,
        two_pages: info.two_pages,
        ocr_available: info.ocr_available,
    }
}

pub fn recent_to_message(b: &RecentBook) -> messages::RecentBook {
    messages::RecentBook {
        path: b.path.clone(),
        title: b.title.clone(),
        authors: b.authors.clone(),
        format: format(b.format) as i32,
        format_name: b.format_name.clone(),
        progress: b.progress,
        last_opened: b.last_opened,
        exists: b.exists,
    }
}

//! Conversions between the domain types and the protobuf messages.

use folio_core::{BookInfo, ErrorKind, Format, Position, RecentBook};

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
    }
}

pub fn format(format: Format) -> messages::BookFormat {
    match format {
        Format::Pdf => messages::BookFormat::Pdf,
        Format::Epub => messages::BookFormat::Epub,
    }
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
        format: format(info.format) as i32,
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
    }
}

pub fn recent_to_message(b: &RecentBook) -> messages::RecentBook {
    messages::RecentBook {
        path: b.path.clone(),
        title: b.title.clone(),
        authors: b.authors.clone(),
        format: format(b.format) as i32,
        progress: b.progress,
        last_opened: b.last_opened,
        exists: b.exists,
    }
}

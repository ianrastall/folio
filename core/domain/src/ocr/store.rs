//! Pages read by OCR, kept on disk so each is read once:
//! `<data>\ocr\<book key>\<page>.json`, written through a temporary file.
//! A file from a different cascade version, or one that cannot be read, is
//! ignored and the page is read again.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::OcrPage;

/// Raised when the cascade changes so that earlier readings should be redone.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    #[serde(flatten)]
    page: OcrPage,
}

fn file(store: &Path, key: &str, page: u32) -> Option<std::path::PathBuf> {
    // The key is a fingerprint (hex and digits); anything else is refused.
    key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-').then(|| store.join(key).join(format!("{page}.json")))
}

pub(super) fn load(store: &Path, key: &str, page: u32) -> Option<OcrPage> {
    let bytes = std::fs::read(file(store, key, page)?).ok()?;
    let stored: Stored = serde_json::from_slice(&bytes).ok()?;
    (stored.version == VERSION).then_some(stored.page)
}

pub(super) fn save(store: &Path, key: &str, page: u32, result: &OcrPage) {
    let Some(path) = file(store, key, page) else { return };
    let Some(folder) = path.parent() else { return };
    if std::fs::create_dir_all(folder).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_vec(&Stored { version: VERSION, page: result.clone() }) else { return };
    let temporary = path.with_extension("tmp");
    if std::fs::write(&temporary, json).is_ok() && std::fs::rename(&temporary, &path).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

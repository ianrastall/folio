//! Reading the text of pages that are pictures (scans, comics, pictures,
//! PDF pages without text) by OCR, in a cascade where each step settles what
//! it can and hands only the rest on:
//!
//! 1. A page with a text layer of its own (PDF, DjVu, XPS) is never read;
//!    its own text is used. (The caller checks this; see `Core::ocr_page`.)
//! 2. The page is drawn at 300 dpi and read by Windows OCR and by Tesseract
//!    (fast English model). Words are paired by how much their boxes
//!    overlap; a pair that reads exactly the same is settled.
//! 3. Every other word (a pair that differs, or a word only one engine
//!    found) is re-read: the page is drawn again at twice the size, the
//!    disputed spots are cut out, stacked into one strip and read by
//!    Tesseract's best English model. A re-reading that matches either
//!    engine's is taken; otherwise the reading with the highest Tesseract
//!    confidence wins, Windows' reading counting as [`WINDOWS_PRIOR`]
//!    since Windows gives no confidence.
//!
//! When only one engine is available the cascade still runs: Windows alone
//! is taken as it reads; Tesseract alone has its words below
//! [`TESSERACT_SURE`] re-read.
//!
//! Results are kept per page under `<data>\ocr\<book fingerprint>\`, so a
//! page is read once.

mod store;
pub mod tess;
mod winocr;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::book::{Pages, TextLine, TextRect};
use crate::formats::words::WordLayout;
use crate::{Error, ErrorKind, Result};
pub use tess::Tesseract;

/// Pages are read at this resolution.
const OCR_DPI: f32 = 300.0;
/// Limits on the page image read: its longest side and its area.
const MAX_SIDE: f32 = 6000.0;
const MAX_PIXELS: f32 = 36_000_000.0;
/// Limits on the larger drawing the disputed spots are cut from.
const REREAD_MAX_SIDE: f32 = 9000.0;
const REREAD_MAX_PIXELS: f32 = 64_000_000.0;
/// How much two words' boxes must overlap (intersection over union) to be the same word.
const SAME_WORD: f32 = 0.35;
/// The confidence Windows' reading counts as, since Windows gives none.
pub const WINDOWS_PRIOR: f32 = 60.0;
/// Tesseract readings at least this sure are taken when Tesseract reads alone.
pub const TESSERACT_SURE: f32 = 80.0;
/// A word only Tesseract found, re-read to nothing, is kept only this sure (else it was a speck).
const KEEP_ALONE: f32 = 50.0;
/// Words read with less confidence than this are left out, and lines whose
/// words average less (Windows' readings count as [`WINDOWS_PRIOR`]).
const MIN_WORD: f32 = 35.0;
const MIN_LINE: f32 = 58.0;
/// The most disputed words re-read on one page; past it the rest keep Tesseract's reading.
const MAX_DISPUTES: usize = 800;
/// The tallest strip of disputed spots given to Tesseract at once.
const MAX_STRIP_HEIGHT: u32 = 7000;

/// A word as an engine read it, in pixels of the image it read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawWord {
    pub text: String,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    /// Tesseract's confidence, 0 to 100; -1 for Windows, which gives none.
    pub confidence: f32,
    /// Tesseract's block, paragraph and line; Windows' line in the last place.
    pub line: (u32, u32, u32),
}

impl RawWord {
    fn overlap(&self, other: &RawWord) -> f32 {
        let w = (self.right.min(other.right) - self.left.max(other.left)).max(0.0);
        let h = (self.bottom.min(other.bottom) - self.top.max(other.top)).max(0.0);
        let inter = w * h;
        let area = |r: &RawWord| (r.right - r.left).max(0.0) * (r.bottom - r.top).max(0.0);
        let union = area(self) + area(other) - inter;
        if union <= 0.0 { 0.0 } else { inter / union }
    }
}

/// A word of a page read by OCR: its text, its box as fractions of the
/// page, its line (in reading order) and how sure the reading is (0 to 100).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrWord {
    #[serde(rename = "t")]
    pub text: String,
    #[serde(rename = "r")]
    pub rect: [f32; 4],
    #[serde(rename = "l")]
    pub line: u32,
    #[serde(rename = "c")]
    pub confidence: f32,
}

/// What reading a page found, and how the cascade went.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OcrPage {
    pub words: Vec<OcrWord>,
    /// Words both engines read the same.
    #[serde(default)]
    pub agreed: u32,
    /// Words re-read at the larger size.
    #[serde(default)]
    pub reread: u32,
}

impl OcrPage {
    /// The page's words laid out for search and selection.
    pub(crate) fn layout(&self) -> WordLayout {
        let mut layout = WordLayout::default();
        for word in &self.words {
            let [left, top, right, bottom] = word.rect;
            layout.push(&word.text, TextRect { left, top, right, bottom }, word.line as usize);
        }
        layout.finish();
        layout
    }

    /// The page's lines, each with a type size estimated from its words'
    /// heights on a page `page_height` points tall.
    pub fn lines(&self, page_height: f32) -> Vec<TextLine> {
        let mut lines: Vec<TextLine> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        let mut current = None;
        let flush = |lines: &mut Vec<TextLine>, heights: &mut Vec<f32>, text: &mut String| {
            if text.is_empty() {
                return;
            }
            heights.sort_by(f32::total_cmp);
            let size = heights.get(heights.len() / 2).copied().unwrap_or(0.0) * page_height;
            lines.push(TextLine { text: std::mem::take(text), size, estimated: true });
            heights.clear();
        };
        let mut text = String::new();
        for word in &self.words {
            if current != Some(word.line) {
                flush(&mut lines, &mut heights, &mut text);
                current = Some(word.line);
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&word.text);
            heights.push(word.rect[3] - word.rect[1]);
        }
        flush(&mut lines, &mut heights, &mut text);
        lines
    }
}

/// The OCR engines Folio has, and where it keeps what they read.
pub struct Ocr {
    tesseract: Option<Tesseract>,
    store: PathBuf,
}

impl Ocr {
    pub fn new(data_dir: &Path, tesseract_root: Option<&Path>) -> Self {
        Self { tesseract: tesseract_root.and_then(Tesseract::find), store: data_dir.join("ocr") }
    }

    /// Whether any OCR engine can run.
    pub fn available(&self) -> bool {
        self.tesseract.is_some() || windows_available()
    }

    /// A page read earlier, from the store.
    pub fn cached(&self, key: &str, page: u32) -> Option<OcrPage> {
        store::load(&self.store, key, page)
    }

    /// Reads a page through the cascade and keeps the result. `size` is the
    /// page's size in points.
    pub fn read(&self, key: &str, pages: &dyn Pages, page: u32, size: (f32, f32)) -> Result<OcrPage> {
        let windows = windows_available();
        if self.tesseract.is_none() && !windows {
            return Err(Error::new(
                ErrorKind::Engine,
                "No OCR engine is available: Tesseract is missing from Folio's folder and Windows OCR has no language installed.",
            ));
        }
        // FOLIO_OCR_TIMING prints how long each step takes, for tuning.
        let timing = std::env::var_os("FOLIO_OCR_TIMING").is_some();
        let started = std::time::Instant::now();
        let step = |name: &str| {
            if timing {
                eprintln!("  {name}: {} ms", started.elapsed().as_millis());
            }
        };
        // A picture page is read at its own size: 300 dpi from points would
        // enlarge a comic's or scan's pixels, and Tesseract reads very large
        // type badly. Small pictures (below 1500 px on the long side) are
        // doubled.
        let native = pages.pixel_size(page).filter(|&(w, h)| w > 0 && h > 0);
        let base = match native {
            Some((w, _)) => {
                let doubled = if w.max(native.map_or(0, |n| n.1)) < 1500 { 2.0 } else { 1.0 };
                w as f32 * doubled / size.0
            }
            None => OCR_DPI / 72.0,
        };
        let (width, height) = fit(size, base, MAX_SIDE, MAX_PIXELS);
        let bgra = pages.render(page, width, height)?;
        step("drawn");
        // The two engines read the page at the same time.
        let (from_windows, from_tesseract) = std::thread::scope(|scope| {
            let windows_read = scope.spawn(|| {
                if !windows {
                    return Vec::new();
                }
                winocr::recognize(&bgra, width, height).unwrap_or_else(|e| {
                    if timing {
                        eprintln!("  Windows OCR failed: {e}");
                    }
                    Vec::new()
                })
            });
            let tesseract_read = match &self.tesseract {
                Some(tesseract) => {
                    png(&gray(&bgra), width, height).and_then(|png| tesseract.recognize(&png, tess::Model::Fast, false))
                }
                None => Ok(Vec::new()),
            };
            (windows_read.join().unwrap_or_default(), tesseract_read)
        });
        let from_tesseract = from_tesseract?;
        step("read by both engines");
        if timing {
            eprintln!(
                "  {width} x {height}; Windows read {} words, Tesseract {}",
                from_windows.len(),
                from_tesseract.len()
            );
        }
        let mut cascade = Cascade::new(from_windows, from_tesseract, self.tesseract.is_some(), windows);
        if timing {
            eprintln!("  {} agreed, {} disputed", cascade.agreed, cascade.disputes.len());
        }
        if let Some(tesseract) = &self.tesseract
            && !cascade.disputes.is_empty()
        {
            let factor = fit_factor(size, 2.0 * base, REREAD_MAX_SIDE, REREAD_MAX_PIXELS);
            let (big_width, big_height) = fit(size, factor, REREAD_MAX_SIDE, REREAD_MAX_PIXELS);
            let big = gray(&pages.render(page, big_width, big_height)?);
            step("drawn larger");
            let scale = big_width as f32 / width as f32;
            cascade.reread(tesseract, &big, big_width, big_height, scale)?;
            step("re-read");
        }
        let result = cascade.finish(width as f32, height as f32);
        store::save(&self.store, key, page, &result);
        Ok(result)
    }
}

/// Whether Windows OCR has a language for this user, checked once.
fn windows_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        std::thread::spawn(|| winocr::recognize(&[255; 4 * 8 * 8], 8, 8).is_ok()).join().unwrap_or(false)
    })
}

/// The pixel size of a page drawn at `scale` pixels per point, within the limits.
fn fit((w, h): (f32, f32), scale: f32, max_side: f32, max_pixels: f32) -> (u32, u32) {
    let scale = fit_factor((w, h), scale, max_side, max_pixels);
    (((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1))
}

fn fit_factor((w, h): (f32, f32), scale: f32, max_side: f32, max_pixels: f32) -> f32 {
    let mut scale = scale;
    let side = w.max(h) * scale;
    if side > max_side {
        scale *= max_side / side;
    }
    let area = w * h * scale * scale;
    if area > max_pixels {
        scale *= (max_pixels / area).sqrt();
    }
    scale
}

/// BGRA to 8-bit grey.
fn gray(bgra: &[u8]) -> Vec<u8> {
    bgra.as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((u32::from(p[2]) * 77 + u32::from(p[1]) * 150 + u32::from(p[0]) * 29) >> 8) as u8)
        .collect()
}

fn png(gray: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let image = image::GrayImage::from_raw(width, height, gray.to_vec())
        .ok_or_else(|| Error::new(ErrorKind::Internal, "A page image had the wrong size."))?;
    let mut out = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| Error::new(ErrorKind::Internal, format!("A page image could not be encoded: {e}.")))?;
    Ok(out)
}

/// A disputed word's spot in the larger drawing: its slot, then x, y, width and height.
type Spot = (usize, u32, u32, u32, u32);

/// A word in the result: settled, or in dispute until re-read.
struct Slot {
    word: RawWord,
    /// Windows' reading, when Windows found this word.
    windows: Option<String>,
    /// Tesseract's reading and confidence, when Tesseract found it.
    tesseract: Option<(String, f32)>,
    settled: bool,
}

struct Cascade {
    slots: Vec<Slot>,
    /// Indexes of the slots in dispute.
    disputes: Vec<usize>,
    agreed: u32,
    reread: u32,
}

impl Cascade {
    fn new(windows: Vec<RawWord>, tesseract: Vec<RawWord>, have_tesseract: bool, have_windows: bool) -> Self {
        let mut slots = Vec::with_capacity(tesseract.len() + windows.len());
        let mut taken = vec![false; windows.len()];
        let mut agreed = 0;
        for t in tesseract {
            let best = windows
                .iter()
                .enumerate()
                .filter(|(i, _)| !taken[*i])
                .map(|(i, w)| (i, t.overlap(w)))
                .filter(|(_, o)| *o >= SAME_WORD)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let windows_text = best.map(|(i, _)| {
                taken[i] = true;
                windows[i].text.clone()
            });
            let settled = match &windows_text {
                Some(w) => *w == t.text,
                // Tesseract alone: sure readings are settled.
                None => !have_windows && t.confidence >= TESSERACT_SURE,
            };
            if settled && windows_text.is_some() {
                agreed += 1;
            }
            let tesseract_reading = Some((t.text.clone(), t.confidence));
            slots.push(Slot { word: t, windows: windows_text, tesseract: tesseract_reading, settled });
        }
        // Words only Windows found go into the Tesseract line they sit on, or a line of their own.
        for (w, _) in windows.into_iter().zip(taken).filter(|(_, taken)| !taken) {
            let line = slots
                .iter()
                .filter(|s| s.tesseract.is_some())
                .find(|s| {
                    let overlap = s.word.bottom.min(w.bottom) - s.word.top.max(w.top);
                    let height = (s.word.bottom - s.word.top).min(w.bottom - w.top).max(1.0);
                    overlap >= 0.5 * height
                        && (s.word.left - w.right).abs().min((w.left - s.word.right).abs()) < 4.0 * height
                })
                .map(|s| s.word.line)
                .unwrap_or((u32::MAX, 0, w.line.2));
            let text = w.text.clone();
            // Windows alone is taken as it reads.
            let settled = !have_tesseract;
            slots.push(Slot { word: RawWord { line, ..w }, windows: Some(text), tesseract: None, settled });
        }
        let mut disputes: Vec<usize> = (0..slots.len()).filter(|&i| !slots[i].settled).collect();
        disputes.truncate(MAX_DISPUTES);
        Self { slots, disputes, agreed, reread: 0 }
    }

    /// Re-reads the disputed words from `big`, a grey drawing of the page
    /// `scale` times the size the engines read.
    fn reread(&mut self, tesseract: &Tesseract, big: &[u8], width: u32, height: u32, scale: f32) -> Result<()> {
        const GAP: u32 = 24;
        let mut strips: Vec<Vec<Spot>> = vec![Vec::new()];
        let mut strip_height = 0;
        // Each disputed spot, cut out with a margin: (slot, x, y, w, h) in `big`.
        for &index in &self.disputes {
            let word = &self.slots[index].word;
            let pad = ((word.bottom - word.top) * 0.3).max(4.0);
            let x0 = ((word.left - pad) * scale).max(0.0) as u32;
            let y0 = ((word.top - pad) * scale).max(0.0) as u32;
            let x1 = (((word.right + pad) * scale) as u32).min(width);
            let y1 = (((word.bottom + pad) * scale) as u32).min(height);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let h = y1 - y0;
            if strip_height + h + GAP > MAX_STRIP_HEIGHT && !strips.last().is_some_and(Vec::is_empty) {
                strips.push(Vec::new());
                strip_height = 0;
            }
            strips.last_mut().expect("a strip").push((index, x0, y0, x1 - x0, h));
            strip_height += h + GAP;
        }
        for spots in strips.into_iter().filter(|s| !s.is_empty()) {
            let strip_width = spots.iter().map(|s| s.3).max().unwrap_or(1) + 2 * GAP;
            let strip_height: u32 = spots.iter().map(|s| s.4 + GAP).sum::<u32>() + GAP;
            let mut strip = vec![255u8; (strip_width * strip_height) as usize];
            let mut bands = Vec::with_capacity(spots.len());
            let mut y = GAP;
            for &(index, x0, y0, w, h) in &spots {
                for row in 0..h {
                    let from = ((y0 + row) * width + x0) as usize;
                    let to = ((y + row) * strip_width + GAP) as usize;
                    strip[to..to + w as usize].copy_from_slice(&big[from..from + w as usize]);
                }
                bands.push((index, y, y + h));
                y += h + GAP;
            }
            let words = tesseract.recognize(&png(&strip, strip_width, strip_height)?, tess::Model::Best, true)?;
            let mut readings: HashMap<usize, (Vec<String>, f32)> = HashMap::new();
            for word in words {
                let middle = (word.top + word.bottom) / 2.0;
                if let Some(&(index, _, _)) =
                    bands.iter().find(|(_, top, bottom)| middle >= *top as f32 && middle < *bottom as f32)
                {
                    let entry = readings.entry(index).or_insert_with(|| (Vec::new(), 100.0));
                    entry.0.push(word.text);
                    entry.1 = entry.1.min(word.confidence);
                }
            }
            for (index, _, _) in bands {
                let reading = readings.remove(&index).map(|(words, confidence)| (words.join(" "), confidence));
                self.resolve(index, reading);
                self.reread += 1;
            }
        }
        Ok(())
    }

    /// Settles a disputed word with its re-reading, if it had one.
    fn resolve(&mut self, index: usize, reading: Option<(String, f32)>) {
        let slot = &mut self.slots[index];
        let mut candidates: Vec<(String, f32)> = Vec::new();
        if let Some((text, confidence)) = &reading {
            let matches_one = slot.windows.as_deref() == Some(text.as_str())
                || slot.tesseract.as_ref().is_some_and(|(t, _)| t == text);
            if matches_one {
                let confidence = slot.tesseract.as_ref().map_or(*confidence, |(_, c)| c.max(*confidence));
                slot.word.text = text.clone();
                slot.word.confidence = confidence;
                slot.settled = true;
                return;
            }
            candidates.push((text.clone(), *confidence));
        }
        if let Some((text, confidence)) = &slot.tesseract {
            let alone = slot.windows.is_none() && reading.is_none();
            if !alone || *confidence >= KEEP_ALONE {
                candidates.push((text.clone(), *confidence));
            }
        }
        // A word Tesseract never saw, which its best model at twice the size
        // finds nothing in either, is a mark in a picture, not a word.
        if let Some(text) = &slot.windows
            && (slot.tesseract.is_some() || reading.is_some())
        {
            candidates.push((text.clone(), WINDOWS_PRIOR));
        }
        // The re-reading comes first, so it wins a tie.
        match candidates.into_iter().filter(|(t, _)| !t.trim().is_empty()).reduce(|a, b| if b.1 > a.1 { b } else { a })
        {
            Some((text, confidence)) => {
                slot.word.text = text;
                slot.word.confidence = confidence;
                slot.settled = true;
            }
            None => slot.word.text.clear(),
        }
    }

    /// The words in reading order, boxes as fractions of the page image.
    fn finish(self, width: f32, height: f32) -> OcrPage {
        let mut words: Vec<RawWord> = self
            .slots
            .into_iter()
            .filter(|s| !s.word.text.trim().is_empty())
            .map(|s| {
                let confidence = if s.word.confidence < 0.0 { WINDOWS_PRIOR } else { s.word.confidence };
                RawWord { confidence, ..s.word }
            })
            .filter(|w| w.confidence >= MIN_WORD)
            .collect();
        // Lines read with little confidence are marks in pictures (a comic's art), not text.
        let mut sums: HashMap<(u32, u32, u32), (f32, f32)> = HashMap::new();
        for w in &words {
            let sum = sums.entry(w.line).or_default();
            sum.0 += w.confidence;
            sum.1 += 1.0;
        }
        words.retain(|w| sums.get(&w.line).is_some_and(|(total, count)| total / count >= MIN_LINE));
        // Lines in Tesseract's reading order; a line only Windows found goes
        // before the first Tesseract line below it.
        let mut tops: HashMap<(u32, u32, u32), (usize, f32)> = HashMap::new();
        for (i, w) in words.iter().enumerate() {
            let entry = tops.entry(w.line).or_insert((i, w.top));
            entry.1 = entry.1.min(w.top);
        }
        let mut lines: Vec<((u32, u32, u32), f32)> =
            tops.iter().filter(|(k, _)| k.0 != u32::MAX).map(|(k, v)| (*k, v.1)).collect();
        lines.sort_by_key(|(k, _)| *k);
        let mut windows_lines: Vec<((u32, u32, u32), f32)> =
            tops.iter().filter(|(k, _)| k.0 == u32::MAX).map(|(k, v)| (*k, v.1)).collect();
        windows_lines.sort_by(|a, b| a.1.total_cmp(&b.1));
        for line in windows_lines {
            let at = lines.iter().position(|(_, top)| *top > line.1).unwrap_or(lines.len());
            lines.insert(at, line);
        }
        let order: HashMap<(u32, u32, u32), u32> =
            lines.iter().enumerate().map(|(i, (k, _))| (*k, u32::try_from(i).unwrap_or(u32::MAX))).collect();
        words.sort_by(|a, b| order[&a.line].cmp(&order[&b.line]).then(a.left.total_cmp(&b.left)));
        OcrPage {
            words: words
                .into_iter()
                .map(|w| OcrWord {
                    line: order[&w.line],
                    rect: [
                        (w.left / width).clamp(0.0, 1.0),
                        (w.top / height).clamp(0.0, 1.0),
                        (w.right / width).clamp(0.0, 1.0),
                        (w.bottom / height).clamp(0.0, 1.0),
                    ],
                    text: w.text,
                    confidence: w.confidence,
                })
                .collect(),
            agreed: self.agreed,
            reread: self.reread,
        }
    }
}

#[cfg(test)]
mod tests;

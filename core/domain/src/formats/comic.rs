//! Comic book archives (.cbz, .cb7, .cbt, .cbr: ZIP, 7z, TAR or RAR full of
//! page images) as paged books. Pages are the images in natural order
//! ("page2" before "page10"); ComicInfo.xml, when present, gives the title
//! and writer. ZIP and TAR pages are read from the file when drawn; 7z and
//! RAR archives, which are usually compressed as one stream, are read into
//! memory once when the book opens. A picture file on its own (.png, .jpg
//! and the other page formats) opens the same way, as a book of one page.

use std::cmp::Ordering;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use image::ImageReader;
use zip::ZipArchive;

use crate::book::{Content, Loaded, Pages};
use crate::browse::{Fact, Inspection, Region};
use crate::scale::{FilterType, resize_rgba};
use crate::text::{collapse_whitespace, decode_xml};
use crate::{Error, ErrorKind, Result};

// The UnRAR source behind the `unrar` crate calls registry, token and crypto
// functions from advapi32 without linking it.
#[link(name = "advapi32")]
unsafe extern "system" {}

/// Picture formats Folio decodes, as pages of a comic or as files of their own.
pub const IMAGE_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "gif", "webp", "bmp", "jfif"];
/// Largest archive read into memory (7z and RAR).
const MAX_IN_MEMORY: u64 = 2 * 1024 * 1024 * 1024;
/// Largest single page image.
const MAX_PAGE: u64 = 256 * 1024 * 1024;
/// Bytes read from the start of a page to learn its size without decoding it.
const HEADER_BYTES: u64 = 256 * 1024;
/// Decoded pages kept for redrawing, so zooming does not decode the pages
/// around the one being read again. The page drawn last is always kept.
const DECODED_BUDGET: usize = 192 * 1024 * 1024;
/// A page's pixels are shown at 96 per inch at 100%: points = pixels × 0.75.
const POINTS_PER_PIXEL: f32 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Zip,
    SevenZip,
    Tar,
    Rar,
}

/// The kind of archive from its first bytes.
pub fn kind(head: &[u8]) -> Option<Kind> {
    if head.starts_with(b"PK\x03\x04") {
        Some(Kind::Zip)
    } else if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        Some(Kind::SevenZip)
    } else if head.starts_with(b"Rar!\x1A\x07") {
        Some(Kind::Rar)
    } else if head.len() >= 262 && &head[257..262] == b"ustar" {
        Some(Kind::Tar)
    } else {
        None
    }
}

/// True when a file starts like a PNG, JPEG, GIF or WebP picture. BMP's
/// two-byte mark is too weak to go by; those are known by their extension.
pub fn is_picture(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(&[0xFF, 0xD8, 0xFF])
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
}

fn is_image(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let file = lower.rsplit(['/', '\\']).next().unwrap_or_default();
    !file.starts_with('.')
        && !lower.contains("__macosx")
        && file.rsplit('.').next().is_some_and(|e| IMAGE_EXTENSIONS.contains(&e))
}

/// True when most files in a ZIP are images, so it is a comic rather than another package.
pub fn looks_like_comic(names: &[String]) -> bool {
    let files: Vec<&String> = names.iter().filter(|n| !n.ends_with('/')).collect();
    let images = files.iter().filter(|n| is_image(n)).count();
    images > 0 && images * 2 >= files.len()
}

/// Compares names as people number pages: "page2" before "page10", case ignored.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let order = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| da.len().cmp(&db.len()));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

enum Store {
    Zip(Mutex<ZipArchive<BufReader<File>>>),
    /// Offset and length of each page in the file.
    Tar(PathBuf, Vec<(u64, u64)>),
    Memory(Vec<Vec<u8>>),
    /// A picture file on its own: its one page.
    File(PathBuf),
}

/// A decoded page, as RGBA ready to scale.
struct Decoded {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    opaque: bool,
}

struct Comic {
    names: Vec<String>,
    store: Store,
    /// Recently decoded pages, least recently drawn first, within [`DECODED_BUDGET`].
    decoded: Mutex<Vec<(u32, Arc<Decoded>)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

impl Comic {
    fn page_bytes(&self, page: usize, limit: Option<u64>) -> Result<Vec<u8>> {
        let limit = limit.unwrap_or(MAX_PAGE);
        match &self.store {
            Store::Zip(archive) => {
                let mut archive = lock(archive);
                let entry = archive
                    .by_name(&self.names[page])
                    .map_err(|e| damaged(format!("A page could not be read: {e}")))?;
                if entry.size() > MAX_PAGE {
                    return Err(Error::new(ErrorKind::Unsupported, "A page image is too large to show."));
                }
                let mut bytes = Vec::new();
                entry
                    .take(limit)
                    .read_to_end(&mut bytes)
                    .map_err(|e| damaged(format!("A page could not be read: {e}")))?;
                Ok(bytes)
            }
            Store::Tar(path, spans) => {
                let (offset, length) = spans[page];
                let mut file = File::open(path).map_err(|e| Error::io("A page could not be read", &e))?;
                file.seek(SeekFrom::Start(offset)).map_err(|e| Error::io("A page could not be read", &e))?;
                let mut bytes = Vec::new();
                file.take(length.min(limit))
                    .read_to_end(&mut bytes)
                    .map_err(|e| Error::io("A page could not be read", &e))?;
                Ok(bytes)
            }
            Store::Memory(pages) => {
                let bytes = &pages[page];
                Ok(bytes[..bytes.len().min(limit as usize)].to_vec())
            }
            Store::File(path) => {
                let file = File::open(path).map_err(|e| Error::io("The image could not be read", &e))?;
                let mut bytes = Vec::new();
                file.take(limit).read_to_end(&mut bytes).map_err(|e| Error::io("The image could not be read", &e))?;
                Ok(bytes)
            }
        }
    }

    /// A page's size in pixels, from its header when possible.
    fn dimensions(&self, page: usize) -> Option<(u32, u32)> {
        let header =
            |bytes: Vec<u8>| ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok();
        self.page_bytes(page, Some(HEADER_BYTES))
            .ok()
            .and_then(header)
            .or_else(|| self.page_bytes(page, None).ok().and_then(header))
    }

    fn page_length(&self, page: usize) -> Option<u64> {
        match &self.store {
            Store::Zip(archive) => lock(archive).by_name(&self.names[page]).ok().map(|entry| entry.size()),
            Store::Tar(_, spans) => Some(spans[page].1),
            Store::Memory(pages) => Some(pages[page].len() as u64),
            Store::File(path) => std::fs::metadata(path).ok().map(|m| m.len()),
        }
    }

    fn decode(&self, page: u32) -> Result<Arc<Decoded>> {
        {
            let mut decoded = lock(&self.decoded);
            if let Some(at) = decoded.iter().position(|(cached, _)| *cached == page) {
                let entry = decoded.remove(at);
                let image = Arc::clone(&entry.1);
                decoded.push(entry);
                return Ok(image);
            }
        }
        let bytes = self.page_bytes(page as usize, None)?;
        let image = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| damaged(format!("Page {} could not be read: {e}", page + 1)))?
            .decode()
            .map_err(|e| damaged(format!("Page {} is not an image Folio can show: {e}", page + 1)))?;
        let opaque = !image.color().has_alpha();
        let (width, height) = (image.width(), image.height());
        let image = Arc::new(Decoded { rgba: image.into_rgba8().into_raw(), width, height, opaque });
        let mut decoded = lock(&self.decoded);
        decoded.push((page, Arc::clone(&image)));
        let mut total: usize = decoded.iter().map(|(_, d)| d.rgba.len()).sum();
        while total > DECODED_BUDGET && decoded.len() > 1 {
            total -= decoded.remove(0).1.rgba.len();
        }
        Ok(image)
    }
}

impl Pages for Comic {
    fn pixel_size(&self, page: u32) -> Option<(u32, u32)> {
        if let Some((_, image)) = lock(&self.decoded).iter().find(|(p, _)| *p == page) {
            return Some((image.width, image.height));
        }
        ((page as usize) < self.names.len()).then(|| self.dimensions(page as usize)).flatten()
    }

    fn inspect(&self, page: u32, _file_size: Option<u64>) -> Result<Inspection> {
        let mut sizes = Vec::new();
        let mut formats = std::collections::BTreeSet::new();
        let mut selected = None;
        let mut quality = None;
        for i in 0..self.names.len() {
            let Ok(header) = self.page_bytes(i, Some(HEADER_BYTES)) else { continue };
            let Ok(reader) = ImageReader::new(Cursor::new(&header)).with_guessed_format() else { continue };
            let format = reader.format();
            if let Some(name) = format.and_then(image_format) {
                formats.insert(name);
            }
            let size = reader.into_dimensions().ok().or_else(|| self.dimensions(i));
            sizes.extend(size);
            if i == page as usize {
                selected = size;
                if format == Some(image::ImageFormat::Jpeg) {
                    quality = jpeg_quality(&header);
                }
            }
        }
        let mut facts = Vec::new();
        if !formats.is_empty() {
            facts.push(Fact::new("Image formats", formats.into_iter().collect::<Vec<_>>().join(", ")));
        }
        let pixels = |(w, h)| format!("{w} × {h} px");
        if let Some((w, h)) = selected {
            facts.push(Fact::new("Page image", pixels((w, h))));
            if let Some(bytes) = self.page_length(page as usize) {
                facts.push(Fact::new(
                    "Page bytes per pixel",
                    format!("{:.2}", bytes as f64 / (f64::from(w) * f64::from(h))),
                ));
            }
        }
        if let Some(q) = quality {
            facts.push(Fact::new("Estimated JPEG quality", format!("{q}%")));
        }
        sizes.sort_unstable_by_key(|&(w, h)| (u64::from(w) * u64::from(h), w, h));
        if let Some(&smallest) = sizes.first() {
            facts.push(Fact::new("Typical page image", pixels(sizes[(sizes.len() - 1) / 2])));
            facts.push(Fact::new("Smallest page image", pixels(smallest)));
            facts.push(Fact::new("Landscape spreads", sizes.iter().filter(|(w, h)| w > h).count()));
        }
        Ok(Inspection { facts, native_size: selected.map(|(w, h)| (w as f32, h as f32)), center: None })
    }

    fn render_region(&self, page: u32, region: Region) -> Result<Vec<u8>> {
        let image = self.decode(page)?;
        let cropped = region.crop(&image.rgba, (image.width, image.height), image.opaque)?;
        Ok(onto_paper(cropped))
    }

    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        if page as usize >= self.names.len() {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("The book has no page {}.", page + 1)));
        }
        check_size(width, height)?;
        let image = self.decode(page)?;
        on_paper(&image.rgba, (image.width, image.height), image.opaque, (width, height))
    }
}

/// Refuses a size a page cannot be drawn at.
pub fn check_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 || width > crate::pdf::MAX_SIDE || height > crate::pdf::MAX_SIDE {
        return Err(Error::new(ErrorKind::InvalidArgument, format!("A page cannot be drawn at {width} × {height}.")));
    }
    Ok(())
}

/// RGBA pixels scaled to `width` × `height` and laid on white paper, as the
/// BGRA a paged view draws, so transparent parts show as paper.
pub fn on_paper(rgba: &[u8], source: (u32, u32), opaque: bool, (width, height): (u32, u32)) -> Result<Vec<u8>> {
    let filter = if width < source.0 { FilterType::Bilinear } else { FilterType::CatmullRom };
    Ok(onto_paper(resize_rgba(rgba, source, (width, height), filter, opaque)?))
}

pub(crate) fn onto_paper(mut rgba: Vec<u8>) -> Vec<u8> {
    for p in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b, a] = *p;
        let over = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        *p = [over(b), over(g), over(r), 255];
    }
    rgba
}

fn image_format(format: image::ImageFormat) -> Option<&'static str> {
    use image::ImageFormat::*;
    Some(match format {
        Jpeg => "JPEG",
        Png => "PNG",
        WebP => "WebP",
        Gif => "GIF",
        Bmp => "BMP",
        _ => return None,
    })
}

fn jpeg_quality(mut bytes: &[u8]) -> Option<u32> {
    const STANDARD: [u8; 64] = [
        16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29,
        51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121,
        120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ];
    const ZIGZAG: [usize; 64] = [
        0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14,
        21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60,
        61, 54, 47, 55, 62, 63,
    ];
    bytes = bytes.strip_prefix(&[0xFF, 0xD8])?;
    while let Some(after_marker) = bytes.strip_prefix(&[0xFF]) {
        let marker_at = after_marker.iter().position(|&b| b != 0xFF)?;
        let (marker, rest) = after_marker[marker_at..].split_first()?;
        if matches!(marker, 0xDA | 0xD9) {
            break;
        }
        let length = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
        let mut tables = rest.get(2..length)?;
        if *marker == 0xDB {
            while let Some((&info, values)) = tables.split_first() {
                let precision = match info >> 4 {
                    0 => 1,
                    1 => 2,
                    _ => return None,
                };
                let data = values.get(..64 * precision)?;
                if info & 0x0F == 0 {
                    let sum: f64 = data
                        .chunks_exact(precision)
                        .zip(ZIGZAG)
                        .map(|(q, i)| {
                            let value = if precision == 1 { u16::from(q[0]) } else { u16::from_be_bytes([q[0], q[1]]) };
                            f64::from(value) * 100.0 / f64::from(STANDARD[i])
                        })
                        .sum();
                    let scale = sum / 64.0;
                    let quality = if scale <= 100.0 { (200.0 - scale) / 2.0 } else { 5000.0 / scale };
                    return Some(quality.round().clamp(1.0, 100.0) as u32);
                }
                tables = &values[data.len()..];
            }
        }
        bytes = &rest[length..];
    }
    None
}

/// What ComicInfo.xml says: (title, writer, read right to left). Manga
/// marked `YesAndRightToLeft` is read right to left.
fn comic_info(xml: &str) -> (String, String, bool) {
    let Ok(document) = roxmltree::Document::parse(xml) else { return Default::default() };
    let field = |name: &str| {
        document
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == name)
            .and_then(|n| n.text())
            .map(collapse_whitespace)
            .unwrap_or_default()
    };
    let (title, series, number) = (field("Title"), field("Series"), field("Number"));
    let title = match (series.is_empty(), number.is_empty(), title.is_empty()) {
        (false, false, _) => format!("{series} #{number}"),
        (false, true, _) => series,
        _ => title,
    };
    let right_to_left = field("Manga").eq_ignore_ascii_case("YesAndRightToLeft");
    (title, field("Writer"), right_to_left)
}

pub fn load(path: &Path, kind: Kind) -> Result<Loaded> {
    let open_error = |e: std::io::Error| Error::io("The book could not be opened", &e);
    let (mut names, store, info) = match kind {
        Kind::Zip => {
            let file = File::open(path).map_err(open_error)?;
            let mut archive = ZipArchive::new(BufReader::new(file))
                .map_err(|e| damaged(format!("The comic archive is damaged: {e}")))?;
            let names: Vec<String> = archive.file_names().filter(|n| is_image(n)).map(str::to_owned).collect();
            let info = archive.by_name("ComicInfo.xml").ok().and_then(|e| {
                let mut bytes = Vec::new();
                e.take(1024 * 1024).read_to_end(&mut bytes).ok().map(|_| decode_xml(&bytes))
            });
            (names, Store::Zip(Mutex::new(archive)), info)
        }
        Kind::Tar => {
            let file = File::open(path).map_err(open_error)?;
            let mut archive = tar::Archive::new(BufReader::new(file));
            let mut spans = Vec::new();
            let mut info = None;
            for entry in archive.entries().map_err(|e| damaged(format!("The comic archive is damaged: {e}")))? {
                let mut entry = entry.map_err(|e| damaged(format!("The comic archive is damaged: {e}")))?;
                let name = entry.path().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                if is_image(&name) {
                    spans.push((name, entry.raw_file_position(), entry.size()));
                } else if name.eq_ignore_ascii_case("ComicInfo.xml") {
                    let mut bytes = Vec::new();
                    let _ = entry.by_ref().take(1024 * 1024).read_to_end(&mut bytes);
                    info = Some(decode_xml(&bytes));
                }
            }
            spans.sort_by(|a, b| natural(&a.0, &b.0));
            let names = spans.iter().map(|s| s.0.clone()).collect();
            (names, Store::Tar(path.to_owned(), spans.into_iter().map(|s| (s.1, s.2)).collect()), info)
        }
        Kind::SevenZip | Kind::Rar => {
            let length = std::fs::metadata(path).map_err(open_error)?.len();
            if length > MAX_IN_MEMORY {
                return Err(Error::new(ErrorKind::Unsupported, "7z and RAR comics larger than 2 GB cannot be opened."));
            }
            let (mut pages, info) = if kind == Kind::Rar { read_rar(path)? } else { read_7z(path)? };
            pages.sort_by(|a, b| natural(&a.0, &b.0));
            let names = pages.iter().map(|p| p.0.clone()).collect();
            (names, Store::Memory(pages.into_iter().map(|p| p.1).collect()), info)
        }
    };
    if kind == Kind::Zip {
        names.sort_by(|a, b| natural(a, b));
    }
    if names.is_empty() {
        return Err(damaged("The archive has no page images."));
    }
    let comic = Comic { names, store, decoded: Mutex::new(Vec::new()) };
    let pages = (0..comic.names.len())
        .map(|i| {
            comic
                .dimensions(i)
                .map_or((612.0, 792.0), |(w, h)| (w as f32 * POINTS_PER_PIXEL, h as f32 * POINTS_PER_PIXEL))
        })
        .collect();
    let (info_title, writer, right_to_left) = info.as_deref().map(comic_info).unwrap_or_default();
    let title = if info_title.is_empty() {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        info_title
    };
    Ok(Loaded {
        title,
        authors: writer,
        language: String::new(),
        right_to_left,
        pages,
        spine: Vec::new(),
        toc: Vec::new(),
        content: Content::Paged(Arc::new(comic)),
    })
}

/// A picture file as a book of one page, titled by its file name.
pub fn load_image(path: &Path) -> Result<Loaded> {
    let length = std::fs::metadata(path).map_err(|e| Error::io("The image could not be opened", &e))?.len();
    if length > MAX_PAGE {
        return Err(Error::new(ErrorKind::Unsupported, "The image is too large to show (over 256 MB)."));
    }
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let comic = Comic { names: vec![name], store: Store::File(path.to_owned()), decoded: Mutex::new(Vec::new()) };
    let (width, height) =
        comic.dimensions(0).ok_or_else(|| damaged("The image is damaged or not in a format Folio reads."))?;
    Ok(Loaded {
        title: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        authors: String::new(),
        language: String::new(),
        right_to_left: false,
        pages: vec![(width as f32 * POINTS_PER_PIXEL, height as f32 * POINTS_PER_PIXEL)],
        spine: Vec::new(),
        toc: Vec::new(),
        content: Content::Paged(Arc::new(comic)),
    })
}

type Entries = (Vec<(String, Vec<u8>)>, Option<String>);

fn read_7z(path: &Path) -> Result<Entries> {
    let file = File::open(path).map_err(|e| Error::io("The book could not be opened", &e))?;
    let mut reader = sevenz_rust2::ArchiveReader::new(BufReader::new(file), sevenz_rust2::Password::empty())
        .map_err(|e| seven_zip_error(&e))?;
    let mut pages = Vec::new();
    let mut info = None;
    reader
        .for_each_entries(|entry, data| {
            if entry.is_directory() {
                return Ok(true);
            }
            let name = entry.name().replace('\\', "/");
            if is_image(&name) && entry.size() <= MAX_PAGE {
                let mut bytes = Vec::with_capacity(entry.size() as usize);
                data.read_to_end(&mut bytes)?;
                pages.push((name, bytes));
            } else if name.eq_ignore_ascii_case("ComicInfo.xml") {
                let mut bytes = Vec::new();
                data.read_to_end(&mut bytes)?;
                info = Some(decode_xml(&bytes));
            }
            Ok(true)
        })
        .map_err(|e| seven_zip_error(&e))?;
    Ok((pages, info))
}

fn seven_zip_error(error: &sevenz_rust2::Error) -> Error {
    let text = error.to_string();
    if text.to_ascii_lowercase().contains("password") {
        Error::new(ErrorKind::Password, "This comic archive is protected by a password. Folio cannot open it.")
    } else {
        damaged(format!("The 7z comic archive could not be read: {text}"))
    }
}

fn read_rar(path: &Path) -> Result<Entries> {
    let rar_error = |e: unrar::error::UnrarError| {
        let text = e.to_string();
        if text.to_ascii_lowercase().contains("password") {
            Error::new(ErrorKind::Password, "This comic archive is protected by a password. Folio cannot open it.")
        } else {
            damaged(format!("The RAR comic archive could not be read: {text}"))
        }
    };
    let mut archive = unrar::Archive::new(path).open_for_processing().map_err(rar_error)?;
    let mut pages = Vec::new();
    let mut info = None;
    while let Some(header) = archive.read_header().map_err(rar_error)? {
        let entry = header.entry();
        let name = entry.filename.to_string_lossy().replace('\\', "/");
        let wanted = entry.is_file()
            && (is_image(&name) || name.eq_ignore_ascii_case("ComicInfo.xml"))
            && entry.unpacked_size <= MAX_PAGE;
        archive = if wanted {
            let (bytes, rest) = header.read().map_err(rar_error)?;
            if is_image(&name) {
                pages.push((name, bytes));
            } else {
                info = Some(decode_xml(&bytes));
            }
            rest
        } else {
            header.skip().map_err(rar_error)?
        };
    }
    Ok((pages, info))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba(rgba));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image).write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    }

    #[test]
    fn sorts_pages_naturally() {
        let mut names = vec!["p10.jpg", "p2.jpg", "P1.jpg", "p02b.jpg", "cover.jpg"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["cover.jpg", "P1.jpg", "p2.jpg", "p02b.jpg", "p10.jpg"]);
        assert!(is_image("Chapter 1/001.JPG") && !is_image("__MACOSX/._001.jpg") && !is_image("notes.txt"));
    }

    #[test]
    fn reads_a_cbz_in_page_order_with_its_info() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("issue.cbz");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, color) in
            [("page10.png", [0, 0, 255, 255]), ("page2.png", [255, 0, 0, 255]), ("page1.png", [0, 255, 0, 128])]
        {
            zip.start_file(name, stored).unwrap();
            zip.write_all(&png(40, 60, color)).unwrap();
        }
        zip.start_file("ComicInfo.xml", stored).unwrap();
        zip.write_all(
            b"<ComicInfo><Series>Night Patrol</Series><Number>3</Number><Writer>Ada Writer</Writer></ComicInfo>",
        )
        .unwrap();
        zip.finish().unwrap();

        let loaded = load(&path, Kind::Zip).unwrap();
        assert_eq!((loaded.title.as_str(), loaded.authors.as_str()), ("Night Patrol #3", "Ada Writer"));
        assert!(!loaded.right_to_left);
        assert!(comic_info("<ComicInfo><Manga>YesAndRightToLeft</Manga></ComicInfo>").2);
        assert!(!comic_info("<ComicInfo><Manga>Yes</Manga></ComicInfo>").2);
        assert_eq!(loaded.pages, [(30.0, 45.0); 3]);
        let Content::Paged(pages) = &loaded.content else { panic!() };
        // Page 1 is half-transparent green over white paper.
        let first = pages.render(0, 20, 30).unwrap();
        assert_eq!(first.len(), 20 * 30 * 4);
        assert_eq!(&first[..4], &[127, 255, 127, 255]);
        // Page 2 is red (BGRA).
        assert_eq!(&pages.render(1, 20, 30).unwrap()[..4], &[0, 0, 255, 255]);
        assert_eq!(pages.render(3, 20, 30).unwrap_err().kind, ErrorKind::InvalidArgument);
    }

    #[test]
    fn reads_a_cbt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("issue.cbt");
        let mut builder = tar::Builder::new(File::create(&path).unwrap());
        for name in ["b/2.png", "a/1.png"] {
            let bytes = png(10, 20, [0, 0, 0, 255]);
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_cksum();
            builder.append_data(&mut header, name, bytes.as_slice()).unwrap();
        }
        builder.finish().unwrap();
        drop(builder);
        let head = std::fs::read(&path).unwrap();
        assert_eq!(kind(&head), Some(Kind::Tar));
        let loaded = load(&path, Kind::Tar).unwrap();
        assert_eq!(loaded.pages.len(), 2);
        let Content::Paged(pages) = &loaded.content else { panic!() };
        assert_eq!(&pages.render(0, 5, 10).unwrap()[..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn reads_a_picture_as_a_book_of_one_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Cover Art.png");
        std::fs::write(&path, png(80, 120, [255, 0, 0, 255])).unwrap();
        assert!(is_picture(&std::fs::read(&path).unwrap()));
        let loaded = load_image(&path).unwrap();
        assert_eq!(loaded.title, "Cover Art");
        assert_eq!(loaded.pages, [(60.0, 90.0)]);
        let Content::Paged(pages) = &loaded.content else { panic!() };
        assert_eq!(&pages.render(0, 40, 60).unwrap()[..4], &[0, 0, 255, 255]);
        assert_eq!(pages.render(1, 40, 60).unwrap_err().kind, ErrorKind::InvalidArgument);

        let broken = dir.path().join("broken.jpg");
        std::fs::write(&broken, b"not a picture").unwrap();
        assert_eq!(load_image(&broken).err().unwrap().kind, ErrorKind::Damaged);
    }

    #[test]
    fn an_archive_without_images_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.cbz");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.finish().unwrap();
        assert_eq!(load(&path, Kind::Zip).err().unwrap().kind, ErrorKind::Damaged);
    }
}

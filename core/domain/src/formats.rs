//! The file formats Folio opens: how each is recognised, and the adapter
//! that turns a file of that format into a reflowable or paged [`Loaded`]
//! book. Adding a format means a [`Format`] variant, an entry in
//! [`FORMATS`], a case in [`detect`] where the extension alone is not
//! enough, and a case in [`load`].

mod chm;
mod comic;
mod composer;
mod djvu;
mod docx;
mod fb2;
mod memory;
mod mobi;
mod odt;
mod plain;
mod rtf;
mod web;
mod words;
mod xps;
mod xps_text;

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use zip::ZipArchive;

use crate::book::{Content, Layout, Loaded, PageHit, PagePoint, Pages, Resources, SearchOptions, Selection};
use crate::drm::{self, Drm};
use crate::epub::Epub;
use crate::pdf::PdfEngine;
use crate::{Error, ErrorKind, Format, Result};

pub struct FormatInfo {
    pub format: Format,
    /// Stored in library.json; never changes once released.
    pub key: &'static str,
    pub name: &'static str,
    /// Lower case, without the dot.
    pub extensions: &'static [&'static str],
    pub layout: Layout,
}

pub const FORMATS: &[FormatInfo] = &[
    FormatInfo { format: Format::Epub, key: "epub", name: "EPUB", extensions: &["epub"], layout: Layout::Reflowable },
    FormatInfo { format: Format::Pdf, key: "pdf", name: "PDF", extensions: &["pdf"], layout: Layout::Paged },
    FormatInfo {
        format: Format::Kindle,
        key: "mobi",
        name: "Kindle",
        extensions: &["mobi", "azw3", "azw", "kf8", "prc", "pdb"],
        layout: Layout::Reflowable,
    },
    FormatInfo { format: Format::Djvu, key: "djvu", name: "DjVu", extensions: &["djvu", "djv"], layout: Layout::Paged },
    FormatInfo { format: Format::Xps, key: "xps", name: "XPS", extensions: &["xps", "oxps"], layout: Layout::Paged },
    FormatInfo {
        format: Format::Word,
        key: "docx",
        name: "Word",
        extensions: &["docx", "docm", "dotx", "dotm"],
        layout: Layout::Reflowable,
    },
    FormatInfo {
        format: Format::OpenDocument,
        key: "odt",
        name: "OpenDocument",
        extensions: &["odt", "ott", "fodt"],
        layout: Layout::Reflowable,
    },
    FormatInfo { format: Format::Rtf, key: "rtf", name: "RTF", extensions: &["rtf"], layout: Layout::Reflowable },
    FormatInfo { format: Format::Chm, key: "chm", name: "CHM", extensions: &["chm"], layout: Layout::Reflowable },
    FormatInfo {
        format: Format::Fb2,
        key: "fb2",
        name: "FB2",
        extensions: &["fb2", "fbz"],
        layout: Layout::Reflowable,
    },
    FormatInfo {
        format: Format::Comic,
        key: "comic",
        name: "comic book",
        extensions: &["cbz", "cbr", "cb7", "cbt"],
        layout: Layout::Paged,
    },
    FormatInfo {
        format: Format::Text,
        key: "txt",
        name: "text",
        extensions: &["txt", "text"],
        layout: Layout::Reflowable,
    },
    FormatInfo {
        format: Format::Html,
        key: "html",
        name: "HTML",
        extensions: &["html", "htm", "xhtml", "xht"],
        layout: Layout::Reflowable,
    },
    FormatInfo {
        format: Format::Markdown,
        key: "md",
        name: "Markdown",
        extensions: &["md", "markdown"],
        layout: Layout::Reflowable,
    },
    FormatInfo {
        format: Format::Image,
        key: "image",
        name: "image",
        extensions: &comic::IMAGE_EXTENSIONS,
        layout: Layout::Paged,
    },
];

/// "PDF and EPUB", for messages.
pub fn names() -> String {
    let names: Vec<&str> = FORMATS.iter().map(|f| f.name).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// PDFium keeps process-wide state, so a process has one PDF engine, shared
/// by every [`crate::Core`] in it. It is loaded when the first PDF opens, so
/// reading only EPUB books never needs it; the first path given wins.
static PDF_ENGINE: Mutex<Option<PdfEngine>> = Mutex::new(None);

/// Where the engines adapters draw on are found.
pub struct Engines {
    pdfium_path: PathBuf,
}

impl Engines {
    pub fn new(pdfium_path: &Path) -> Self {
        Self { pdfium_path: pdfium_path.to_owned() }
    }
}

/// The encoding a document declares: in an XML declaration or a meta tag.
pub fn declared_encoding(bytes: &[u8]) -> Option<String> {
    if let Some(declared) = memory::xml_declared_encoding(bytes) {
        return Some(declared);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    let at = head.find("charset=")?;
    let rest = head[at + "charset=".len()..].trim_start_matches(['"', '\'']);
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
    Some(rest[..end].to_owned()).filter(|c| !c.is_empty())
}

/// A document's text: by BOM, the declared encoding, UTF-8 when valid, or a guess.
pub fn decode_markup(bytes: &[u8], declared: Option<&str>) -> String {
    memory::decode(bytes, declared)
}

/// The format of a file, from its content where that settles it and from
/// its extension otherwise.
pub fn detect(path: &Path) -> Result<Format> {
    let mut head = [0u8; 4096];
    let read = File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| Error::io("The book could not be opened", &e))?;
    let head = &head[..read];
    // A picture's signature is exact, and its data could hold any other mark below.
    if comic::is_picture(head) {
        return Ok(Format::Image);
    }
    if head.windows(5).any(|w| w == b"%PDF-") {
        return Ok(Format::Pdf);
    }
    if head.starts_with(b"AT&TFORM") {
        return Ok(Format::Djvu);
    }
    if head.starts_with(b"ITSF") {
        return Ok(Format::Chm);
    }
    if head.trim_ascii_start().starts_with(b"{\\rtf") {
        return Ok(Format::Rtf);
    }
    if head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return Err(compound_file(path));
    }
    if head.starts_with(b"PK\x03\x04") {
        return classify_zip(path);
    }
    // Kindle: a Palm database of type BOOKMOBI (MOBI, AZW, AZW3) or TEXtREAd
    // (PalmDOC), or Topaz, which is always protected.
    if matches!(head.get(60..68), Some(b"BOOKMOBI" | b"TEXtREAd")) || head.starts_with(b"TPZ") {
        return Ok(Format::Kindle);
    }
    let extension = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if extension == "kfx" || head.starts_with(b"CONT\x02\x00") {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "This is a KFX book, Amazon's newest Kindle format, which Folio cannot open. Open it in the Kindle app.",
        ));
    }
    if comic::kind(head).is_some() {
        // 7z, RAR and TAR archives are opened only as comics.
        return Ok(Format::Comic);
    }
    let text = String::from_utf8_lossy(&head[..head.len().min(1024)]).to_ascii_lowercase();
    if text.contains("<fictionbook") {
        return Ok(Format::Fb2);
    }
    if text.contains("<office:document") && text.contains("opendocument.text") {
        return Ok(Format::OpenDocument);
    }
    match by_extension(path) {
        Some(format) => Ok(format),
        None if text.trim_start_matches('\u{feff}').trim_start().starts_with("<!doctype html")
            || text.contains("<html") =>
        {
            Ok(Format::Html)
        }
        None => Err(unsupported(path)),
    }
}

fn by_extension(path: &Path) -> Option<Format> {
    let extension = path.extension()?.to_string_lossy().to_ascii_lowercase();
    FORMATS.iter().find(|f| f.extensions.contains(&extension.as_str())).map(|f| f.format)
}

fn unsupported(path: &Path) -> Error {
    let what =
        path.extension().map(|e| format!(".{} files", e.to_string_lossy())).unwrap_or_else(|| "this file".to_owned());
    Error::new(ErrorKind::Unsupported, format!("Folio cannot open {what}. It opens {} files.", names()))
}

/// An OLE compound file: an Office document protected with a password or
/// rights management (an `EncryptedPackage` stream), or a Word 97–2003
/// document, which Folio does not read.
fn compound_file(path: &Path) -> Error {
    let mut bytes = Vec::new();
    if let Ok(file) = File::open(path) {
        let _ = file.take(32 * 1024 * 1024).read_to_end(&mut bytes);
    }
    let utf16 = |name: &str| name.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let contains = |name: &str| {
        let needle = utf16(name);
        bytes.windows(needle.len()).any(|w| w == needle.as_slice())
    };
    if contains("EncryptedPackage") {
        Error::new(
            ErrorKind::Password,
            "This document is protected with a password or rights management, which Folio cannot open. Open it in Word.",
        )
    } else if contains("WordDocument") {
        Error::new(
            ErrorKind::Unsupported,
            "This is a Word 97–2003 document (.doc), which Folio cannot open. Open it in Word or LibreOffice and save it as .docx, then open that.",
        )
    } else {
        Error::new(ErrorKind::Unsupported, format!("Folio cannot open this file. It opens {} files.", names()))
    }
}

/// ZIP packages: EPUB, and protected packages that are recognised in order
/// to say so.
fn classify_zip(path: &Path) -> Result<Format> {
    let file = File::open(path).map_err(|e| Error::io("The book could not be opened", &e))?;
    let Ok(mut archive) = ZipArchive::new(BufReader::new(file)) else {
        return by_extension(path).ok_or_else(|| unsupported(path));
    };
    let entries: Vec<String> = archive.file_names().map(str::to_owned).collect();
    if entries.iter().any(|n| n.to_ascii_lowercase().ends_with("license.lcpl")) {
        return Err(Drm::ReadiumLcp.error());
    }
    let mut mimetype = String::new();
    if let Ok(entry) = archive.by_name("mimetype") {
        let _ = entry.take(256).read_to_string(&mut mimetype);
    }
    if mimetype.trim() == "application/epub+zip"
        || entries.iter().any(|n| n.eq_ignore_ascii_case("META-INF/container.xml"))
    {
        return Ok(Format::Epub);
    }
    // OpenDocument: text is read; spreadsheets and presentations are not books.
    let mimetype = mimetype.trim();
    if mimetype.starts_with("application/vnd.oasis.opendocument.text") {
        return Ok(Format::OpenDocument);
    }
    if mimetype.starts_with("application/vnd.oasis.opendocument.") {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "This OpenDocument file is not a text document (it may be a spreadsheet or presentation), which Folio cannot open.",
        ));
    }
    // Office Open XML: Word documents are read; workbooks and presentations are not books.
    if entries.iter().any(|n| n.eq_ignore_ascii_case("[Content_Types].xml")) {
        let has = |folder: &str| entries.iter().any(|n| n.to_ascii_lowercase().starts_with(folder));
        if has("word/") {
            return Ok(Format::Word);
        }
        if has("xl/") || has("ppt/") {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "This is an Excel workbook or PowerPoint presentation, which Folio cannot open.",
            ));
        }
    }
    // XPS and OpenXPS: a fixed document sequence, possibly stored in pieces.
    if entries.iter().any(|n| n.to_ascii_lowercase().contains(".fdseq")) {
        return Ok(Format::Xps);
    }
    if entries.iter().any(|n| n.to_ascii_lowercase().ends_with(".fb2")) && entries.len() <= 4 {
        return Ok(Format::Fb2);
    }
    if comic::looks_like_comic(&entries) {
        return Ok(Format::Comic);
    }
    by_extension(path).ok_or_else(|| {
        Error::new(
            ErrorKind::Unsupported,
            format!("This ZIP archive is not a book Folio can open. It opens {} files.", names()),
        )
    })
}

/// Opens a file of a known format. `id` identifies the book within the
/// process (the PDF engine is shared, so ids must not repeat across cores).
pub fn load(format: Format, path: &Path, id: u64, engines: &Engines) -> Result<Loaded> {
    match format {
        Format::Epub => load_epub(path),
        Format::Pdf => load_pdf(path, id, engines),
        Format::Fb2 => fb2::load(path),
        Format::Text => plain::load(path),
        Format::Html => web::load_html(path),
        Format::Markdown => web::load_markdown(path),
        Format::Kindle => mobi::load(path),
        Format::Djvu => djvu::load(path),
        Format::Xps => xps::load(path),
        Format::Word => docx::load(path),
        Format::OpenDocument => odt::load(path),
        Format::Rtf => rtf::load(path),
        Format::Chm => chm::load(path),
        Format::Image => comic::load_image(path),
        Format::Comic => {
            let mut head = [0u8; 512];
            let read = File::open(path)
                .and_then(|mut f| f.read(&mut head))
                .map_err(|e| Error::io("The book could not be opened", &e))?;
            let kind = comic::kind(&head[..read]).ok_or_else(|| {
                Error::new(ErrorKind::Damaged, "The file is not a ZIP, RAR, 7z or TAR comic archive.")
            })?;
            comic::load(path, kind)
        }
    }
}

impl Resources for Epub {
    fn read(&self, path: &str) -> Result<(String, Vec<u8>)> {
        Epub::read(self, path)
    }
}

fn load_epub(path: &Path) -> Result<Loaded> {
    let book = Epub::open(path)?;
    Ok(Loaded {
        title: book.title.clone(),
        authors: book.authors.clone(),
        language: book.language.clone(),
        right_to_left: book.right_to_left,
        pages: Vec::new(),
        spine: book.spine.clone(),
        toc: book.toc.clone(),
        content: Content::Reflowable(Arc::new(book)),
    })
}

/// A PDF open in the shared engine; closed there when dropped.
struct PdfBook {
    id: u64,
}

impl Pages for PdfBook {
    fn searchable(&self) -> bool {
        true
    }

    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        let mut engine = lock(&PDF_ENGINE);
        let engine = engine.as_mut().ok_or_else(|| Error::new(ErrorKind::Engine, "The PDF engine is not loaded."))?;
        engine.render(self.id, page, width, height)
    }

    fn search(&self, page: u32, query: &str, options: SearchOptions) -> Result<Vec<PageHit>> {
        let mut engine = lock(&PDF_ENGINE);
        let engine = engine.as_mut().ok_or_else(|| Error::new(ErrorKind::Engine, "The PDF engine is not loaded."))?;
        engine.search(self.id, page, query, options)
    }

    fn select(&self, page: u32, from: PagePoint, to: PagePoint, by_word: bool) -> Result<Selection> {
        let mut engine = lock(&PDF_ENGINE);
        let engine = engine.as_mut().ok_or_else(|| Error::new(ErrorKind::Engine, "The PDF engine is not loaded."))?;
        engine.select(self.id, page, from, to, by_word)
    }
}

impl Drop for PdfBook {
    fn drop(&mut self) {
        if let Some(engine) = lock(&PDF_ENGINE).as_mut() {
            engine.close(self.id);
        }
    }
}

fn load_pdf(path: &Path, id: u64, engines: &Engines) -> Result<Loaded> {
    let mut engine = lock(&PDF_ENGINE);
    if engine.is_none() {
        *engine = Some(PdfEngine::load(&engines.pdfium_path)?);
    }
    let pdf = match engine.as_mut().expect("loaded above").open(id, path) {
        Ok(pdf) => pdf,
        Err(error) if matches!(error.kind, ErrorKind::Unsupported | ErrorKind::Password | ErrorKind::Damaged) => {
            // A store's DRM shows up as a security handler PDFium does not know.
            return Err(pdf_drm(path).map_or(error, Drm::error));
        }
        Err(error) => return Err(error),
    };
    drop(engine);
    Ok(Loaded {
        title: pdf.title,
        authors: pdf.authors,
        language: String::new(),
        right_to_left: false,
        pages: pdf.pages,
        spine: Vec::new(),
        toc: pdf.outline,
        content: Content::Paged(Arc::new(PdfBook { id })),
    })
}

/// Looks through at most the first 64 MB of a PDF for a DRM security handler.
fn pdf_drm(path: &Path) -> Option<Drm> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(64 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
    drm::in_pdf(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{self, EpubStyle};

    #[test]
    fn every_format_is_listed_once_with_a_stable_key() {
        for info in FORMATS {
            assert_eq!(Format::from_key(info.key), Some(info.format));
            assert_eq!(info.format.layout(), info.layout);
            assert_eq!(FORMATS.iter().filter(|f| f.format == info.format).count(), 1);
        }
        assert_eq!(
            names(),
            "EPUB, PDF, Kindle, DjVu, XPS, Word, OpenDocument, RTF, CHM, FB2, comic book, text, HTML, Markdown and image"
        );
    }

    /// Open with and Default apps list exactly the extensions Folio reads.
    #[test]
    fn the_installer_registers_every_extension() {
        let script = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build/installer.iss"))
            .expect("build/installer.iss");
        let line = script.lines().find(|l| l.starts_with("#dim Extensions[")).expect("the Extensions array");
        let count: usize = line["#dim Extensions[".len()..].split(']').next().unwrap().parse().unwrap();
        let mut registered: Vec<&str> =
            line.split('"').skip(1).step_by(2).map(|e| e.strip_prefix('.').expect("starts with a dot")).collect();
        assert_eq!(registered.len(), count, "the array's declared size");
        let mut read: Vec<&str> = FORMATS.iter().flat_map(|f| f.extensions.iter().copied()).collect();
        registered.sort_unstable();
        read.sort_unstable();
        assert_eq!(registered, read);
    }

    #[test]
    fn detects_by_content_before_extension() {
        let dir = tempfile::tempdir().unwrap();
        let epub_named_pdf = dir.path().join("book.pdf");
        fixtures::write_epub(&epub_named_pdf, EpubStyle::Epub3).unwrap();
        assert_eq!(detect(&epub_named_pdf).unwrap(), Format::Epub);
        let pdf_named_epub = dir.path().join("book.epub");
        fixtures::write_pdf(&pdf_named_epub).unwrap();
        assert_eq!(detect(&pdf_named_epub).unwrap(), Format::Pdf);
        let jpeg_named_cbz = dir.path().join("scan.cbz");
        std::fs::write(&jpeg_named_cbz, [0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F']).unwrap();
        assert_eq!(detect(&jpeg_named_cbz).unwrap(), Format::Image);

        let text = dir.path().join("notes.xyz");
        std::fs::write(&text, b"hello").unwrap();
        let error = detect(&text).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert!(error.message.contains(".xyz"), "{}", error.message);
    }

    #[test]
    fn names_the_drm_of_a_protected_book() {
        let dir = tempfile::tempdir().unwrap();
        for (style, drm) in [
            (EpubStyle::Drm, Drm::Adobe),
            (EpubStyle::Lcp, Drm::ReadiumLcp),
            (EpubStyle::Apple, Drm::Apple),
            (EpubStyle::OtherDrm, Drm::Other),
        ] {
            let path = dir.path().join(format!("{style:?}.epub"));
            fixtures::write_epub(&path, style).unwrap();
            let error = detect(&path)
                .and_then(|f| load(f, &path, u64::MAX, &Engines::new(Path::new("absent.dll"))))
                .err()
                .unwrap();
            assert_eq!((error.kind, error.drm), (ErrorKind::Drm, Some(drm)), "{style:?}");
        }
    }

    /// Runs where PDFium is available: FOLIO_TEST_PDFIUM names pdfium.dll.
    #[test]
    fn names_adobe_drm_in_a_pdf() {
        let Some(pdfium) = std::env::var_os("FOLIO_TEST_PDFIUM") else { return };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("adept.pdf");
        fixtures::write_adept_pdf(&path).unwrap();
        let error = load(Format::Pdf, &path, u64::MAX - 1, &Engines::new(Path::new(&pdfium))).err().unwrap();
        assert_eq!((error.kind, error.drm), (ErrorKind::Drm, Some(Drm::Adobe)), "{}", error.message);
    }

    #[test]
    fn reads_a_djvu_book() {
        let dir = tempfile::tempdir().unwrap();
        // Named as something else: DjVu is recognised by its content.
        let path = dir.path().join("sample.bin");
        fixtures::write_djvu(&path).unwrap();
        assert_eq!(detect(&path).unwrap(), Format::Djvu);
        let book = load(Format::Djvu, &path, 0, &Engines::new(Path::new("unused"))).unwrap();
        assert_eq!((book.title.as_str(), book.authors.as_str()), ("A Folio DjVu Sample", "Folio"));
        assert_eq!(book.pages, vec![(432.0, 576.0), (432.0, 576.0)]);
        let toc: Vec<_> = book.toc.iter().map(|e| (e.title.as_str(), e.target.clone())).collect();
        assert_eq!(toc, vec![("Opening", Some((0, String::new()))), ("Second page", Some((1, String::new())))]);
        assert!(book.searchable());
        let Content::Paged(pages) = &book.content else { panic!("DjVu is paged") };

        // Half size: "Folio" is drawn at 30..55 × 50..60, and the margin is white.
        let pixels = pages.render(0, 300, 400).unwrap();
        assert_eq!(pixels.len(), 300 * 400 * 4);
        let at = |x: usize, y: usize| &pixels[(y * 300 + x) * 4..][..4];
        assert!(at(40, 55)[0] < 64, "{:?}", at(40, 55));
        assert_eq!(at(5, 5), [255, 255, 255, 255]);
        // Larger than the page's own 600 × 800 (djvu-rs is drawn at 2× and
        // resized): "Folio" stays at 90..165 × 150..180.
        let big = pages.render(0, 900, 1200).unwrap();
        let dark = |x: usize, y: usize| big[(y * 900 + x) * 4] < 128;
        assert!(dark(93, 153) && dark(160, 176));
        assert!(!dark(86, 160) && !dark(120, 146) && !dark(120, 184));

        let hits = pages.search(0, "reads djvu", SearchOptions::default()).unwrap();
        assert_eq!(hits.len(), 1);
        let r = hits[0].rects[0];
        assert!((r.left - 0.2).abs() < 0.01 && (r.right - 220.0 / 600.0).abs() < 0.01, "{r:?}");
        assert!((r.top - 0.125).abs() < 0.01 && (r.bottom - 0.15).abs() < 0.01, "{r:?}");
        assert_eq!(hits[0].context, "Folio reads DjVu scanned books");
        assert_eq!(pages.search(1, "second", SearchOptions::default()).unwrap().len(), 1);

        let from = PagePoint { x: 70.0 / 600.0, y: 150.0 / 800.0 };
        let to = PagePoint { x: 200.0 / 600.0, y: 150.0 / 800.0 };
        assert_eq!(pages.select(0, from, to, true).unwrap().text, "scanned books");
    }

    #[test]
    fn reads_an_xps_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.zip");
        fixtures::write_xps(&path).unwrap();
        assert_eq!(detect(&path).unwrap(), Format::Xps);
        let book = load(Format::Xps, &path, 0, &Engines::new(Path::new("unused"))).unwrap();
        assert_eq!((book.title.as_str(), book.authors.as_str()), ("A Folio XPS Sample", "Folio"));
        assert_eq!(book.pages, vec![(612.0, 792.0), (612.0, 792.0)]);
        let toc: Vec<_> = book.toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.clone())).collect();
        assert_eq!(toc, vec![("Opening", 0, Some((0, String::new()))), ("Closing", 1, Some((1, String::new())))]);
        assert!(book.searchable());
        let Content::Paged(pages) = &book.content else { panic!("XPS is paged") };

        // Text from the glyph runs: widths from the font for the first line,
        // from Indices (0.5 em = 12 px a character) for the second, which a
        // canvas moves down to the baseline at 400.
        let reads = pages.search(0, "reads", SearchOptions::default()).unwrap();
        assert_eq!(reads.len(), 1);
        let r = reads[0].rects[0];
        assert!(r.top < 300.0 / 1056.0 && r.bottom > 300.0 / 1056.0, "{r:?}");
        assert!(r.left > 130.0 / 816.0 && r.right < 260.0 / 816.0 && r.left < r.right, "{r:?}");
        assert_eq!(reads[0].context, "Folio reads XPS search text");
        let text = pages.search(0, "TEXT", SearchOptions::default()).unwrap();
        let t = text[0].rects[0];
        assert!((t.left - 180.0 / 816.0).abs() < 0.001 && (t.right - 228.0 / 816.0).abs() < 0.001, "{t:?}");
        assert!(t.top < 400.0 / 1056.0 && t.bottom > 400.0 / 1056.0 && t.top > 320.0 / 1056.0, "{t:?}");
        assert!(pages.search(1, "reads", SearchOptions::default()).unwrap().is_empty());
        let middle = PagePoint { x: 200.0 / 816.0, y: 395.0 / 1056.0 };
        assert_eq!(pages.select(0, middle, middle, true).unwrap().text, "text");

        // Half size: the bar is at 48..240 × 48..72; page 2 also has one at 48..360 × 480..504.
        for page in 0..2 {
            let pixels = pages.render(page, 408, 528).unwrap();
            assert_eq!(pixels.len(), 408 * 528 * 4);
            let at = |x: usize, y: usize| pixels[(y * 408 + x) * 4..][..4].to_vec();
            assert_eq!(at(100, 60), [0, 0, 0, 255]);
            assert_eq!(at(10, 10), [255, 255, 255, 255]);
            assert_eq!(at(200, 490)[0] == 0, page == 1);
        }
        assert!(pages.render(2, 10, 10).is_err());
        drop(book);
    }

    #[test]
    fn detects_office_documents_by_content() {
        let dir = tempfile::tempdir().unwrap();
        let docx = dir.path().join("word.bin");
        fixtures::write_docx(&docx).unwrap();
        let odt = dir.path().join("odt.bin");
        fixtures::write_odt(&odt).unwrap();
        let rtf = dir.path().join("rtf.bin");
        fixtures::write_rtf(&rtf).unwrap();
        assert_eq!(detect(&docx).unwrap(), Format::Word);
        assert_eq!(detect(&odt).unwrap(), Format::OpenDocument);
        assert_eq!(detect(&rtf).unwrap(), Format::Rtf);

        // OLE compound files: a protected Office document, and a Word 97–2003 one.
        let compound = |name: &str, stream: &str| {
            let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
            bytes.resize(512, 0);
            bytes.extend(stream.encode_utf16().flat_map(u16::to_le_bytes));
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            detect(&path).unwrap_err()
        };
        let locked = compound("locked.docx", "EncryptedPackage");
        assert_eq!(locked.kind, ErrorKind::Password);
        let legacy = compound("old.doc", "WordDocument");
        assert_eq!(legacy.kind, ErrorKind::Unsupported);
        assert!(legacy.message.contains("Word 97–2003"), "{}", legacy.message);
    }
}

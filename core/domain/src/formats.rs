//! The file formats Folio opens: how each is recognised, and the adapter
//! that turns a file of that format into a reflowable or paged [`Loaded`]
//! book. Adding a format means a [`Format`] variant, an entry in
//! [`FORMATS`], a case in [`detect`] where the extension alone is not
//! enough, and a case in [`load`].

mod comic;
mod fb2;
mod memory;
mod mobi;
mod plain;
mod web;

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

/// The format of a file, from its content where that settles it and from
/// its extension otherwise.
pub fn detect(path: &Path) -> Result<Format> {
    let mut head = [0u8; 4096];
    let read = File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| Error::io("The book could not be opened", &e))?;
    let head = &head[..read];
    if head.windows(5).any(|w| w == b"%PDF-") {
        return Ok(Format::Pdf);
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
    Error::new(ErrorKind::Unsupported, format!("Folio cannot open {what}. It opens {} books.", names()))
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
    if entries.iter().any(|n| n.to_ascii_lowercase().ends_with(".fb2")) && entries.len() <= 4 {
        return Ok(Format::Fb2);
    }
    if comic::looks_like_comic(&entries) {
        return Ok(Format::Comic);
    }
    by_extension(path).ok_or_else(|| {
        Error::new(
            ErrorKind::Unsupported,
            format!("This ZIP archive is not a book Folio can open. It opens {} books.", names()),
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
        assert_eq!(names(), "EPUB, PDF, Kindle, FB2, comic book, text, HTML and Markdown");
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
}

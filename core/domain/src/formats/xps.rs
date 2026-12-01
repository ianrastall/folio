//! XPS and OpenXPS, read and drawn by Windows: the XPS Document API opens
//! the package and the XPS rasterization service draws its pages.
//!
//! COM objects stay on the thread that made them, so each open book has a
//! worker thread that owns its package and draws pages on request; the
//! thread ends, releasing the package, when the book is closed. Contents
//! come from the document structure's outline. Search and selection read
//! the pages' glyph runs from the package (`xps_text`).

use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Graphics::Printing::{
    CLSID_XPSRASTERIZER_FACTORY, IXpsRasterizationFactory2, XPSRAS_BACKGROUND_COLOR_OPAQUE,
    XPSRAS_PIXEL_FORMAT_32BPP_PBGRA_UINT_SRGB, XPSRAS_RENDERING_MODE_ANTIALIASED,
};
use windows::Win32::Storage::Xps::{IXpsOMObjectFactory1, IXpsOMPackage1, IXpsOMPageReference, XpsOMObjectFactory};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    IStream,
};
use windows::core::{HSTRING, PWSTR};

use super::xps_text::XpsText;
use crate::book::{Content, Loaded, PageHit, PagePoint, Pages, SearchOptions, Selection};
use crate::text::collapse_whitespace;
use crate::{Error, ErrorKind, Result, TocEntry};

/// XPS measures pages in 1/96 inch.
const UNITS_PER_INCH: f32 = 96.0;

fn damaged(what: &str, error: &windows::core::Error) -> Error {
    Error::new(ErrorKind::Damaged, format!("{what}: {}", error.message()))
}

fn engine_gone() -> Error {
    Error::new(ErrorKind::Engine, "The XPS reader stopped.")
}

struct Opened {
    title: String,
    authors: String,
    /// Page sizes in 1/96 inch.
    sizes: Vec<(f32, f32)>,
    toc: Vec<TocEntry>,
}

struct RenderRequest {
    page: u32,
    width: u32,
    height: u32,
    reply: Sender<Result<Vec<u8>>>,
}

pub fn load(path: &Path) -> Result<Loaded> {
    let (requests, inbox) = mpsc::channel::<RenderRequest>();
    let (opened_tx, opened_rx) = mpsc::channel::<Result<Opened>>();
    let path_for_text = path.to_owned();
    let path = path.to_owned();
    std::thread::Builder::new()
        .name("xps".to_owned())
        .spawn(move || worker(&path, &opened_tx, &inbox))
        .map_err(|e| Error::io("The XPS reader could not start", &e))?;
    let opened = opened_rx.recv().map_err(|_| engine_gone())??;
    let text = XpsText::open(&path_for_text);
    if opened.sizes.is_empty() {
        return Err(Error::new(ErrorKind::Damaged, "The XPS document has no pages."));
    }
    Ok(Loaded {
        title: opened.title,
        authors: opened.authors,
        language: String::new(),
        right_to_left: false,
        pages: opened.sizes.iter().map(|&(w, h)| (w * 72.0 / UNITS_PER_INCH, h * 72.0 / UNITS_PER_INCH)).collect(),
        spine: Vec::new(),
        toc: opened.toc,
        content: Content::Paged(std::sync::Arc::new(XpsBook { requests: Mutex::new(requests), text })),
    })
}

struct XpsBook {
    requests: Mutex<Sender<RenderRequest>>,
    /// The pages' text, when the package could be read for it.
    text: Option<XpsText>,
}

impl Pages for XpsBook {
    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        let (reply, answer) = mpsc::channel();
        super::lock(&self.requests).send(RenderRequest { page, width, height, reply }).map_err(|_| engine_gone())?;
        answer.recv().map_err(|_| engine_gone())?
    }

    fn searchable(&self) -> bool {
        self.text.is_some()
    }

    fn text(&self, page: u32) -> Result<String> {
        Ok(self.text.as_ref().map(|t| t.layout(page).text()).unwrap_or_default())
    }

    fn search(&self, page: u32, query: &str, options: SearchOptions) -> Result<Vec<PageHit>> {
        Ok(self.text.as_ref().map(|t| t.layout(page).search(query, options)).unwrap_or_default())
    }

    fn select(&self, page: u32, from: PagePoint, to: PagePoint, by_word: bool) -> Result<Selection> {
        Ok(self.text.as_ref().map(|t| t.layout(page).select(from, to, by_word)).unwrap_or_default())
    }
}

/// COM for this thread, released when the worker ends.
struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: called once on the worker thread, which has not entered COM.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(Error::new(ErrorKind::Engine, format!("Windows could not start COM: {}", hr.message())));
        }
        Ok(Apartment)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: pairs the CoInitializeEx in `enter` on the same thread.
        unsafe { CoUninitialize() };
    }
}

struct Document {
    _package: IXpsOMPackage1,
    pages: Vec<IXpsOMPageReference>,
    sizes: Vec<(f32, f32)>,
    rasterizers: IXpsRasterizationFactory2,
}

fn worker(path: &Path, opened: &Sender<Result<Opened>>, inbox: &Receiver<RenderRequest>) {
    let apartment = match Apartment::enter() {
        Ok(apartment) => apartment,
        Err(error) => {
            let _ = opened.send(Err(error));
            return;
        }
    };
    let document = match open(path) {
        Ok((document, info)) => {
            let _ = opened.send(Ok(info));
            document
        }
        Err(error) => {
            let _ = opened.send(Err(error));
            return;
        }
    };
    // Until the book is closed and its sender dropped.
    while let Ok(request) = inbox.recv() {
        let result = document.render(request.page, request.width, request.height);
        let _ = request.reply.send(result);
    }
    drop(document);
    drop(apartment);
}

fn open(path: &Path) -> Result<(Document, Opened)> {
    // SAFETY: COM is initialised on this thread; every call below is on it.
    unsafe {
        let factory: IXpsOMObjectFactory1 =
            CoCreateInstance(&XpsOMObjectFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                Error::new(ErrorKind::Engine, format!("The Windows XPS reader is not available: {}", e.message()))
            })?;
        let rasterizers: IXpsRasterizationFactory2 =
            CoCreateInstance(&CLSID_XPSRASTERIZER_FACTORY, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                Error::new(ErrorKind::Engine, format!("The Windows XPS renderer is not available: {}", e.message()))
            })?;
        let package = factory
            .CreatePackageFromFile1(&HSTRING::from(path.as_os_str()), false)
            .map_err(|e| damaged("The XPS document could not be read", &e))?;
        let documents = package
            .GetDocumentSequence()
            .and_then(|s| s.GetDocuments())
            .map_err(|e| damaged("The XPS document could not be read", &e))?;

        let mut pages = Vec::new();
        let mut sizes = Vec::new();
        let mut targets: Vec<(String, u32)> = Vec::new();
        let mut toc = Vec::new();
        for d in 0..documents.GetCount().unwrap_or(0) {
            let Ok(document) = documents.GetAt(d) else { continue };
            let first_page = pages.len() as u32;
            let Ok(references) = document.GetPageReferences() else { continue };
            for p in 0..references.GetCount().unwrap_or(0) {
                let Ok(reference) = references.GetAt(p) else { continue };
                let index = pages.len() as u32;
                if let Ok(names) = reference.CollectLinkTargets() {
                    for n in 0..names.GetCount().unwrap_or(0) {
                        if let Ok(name) = names.GetAt(n) {
                            targets.push((take(name), index));
                        }
                    }
                }
                sizes.push(page_size(&reference)?);
                pages.push(reference);
            }
            if let Ok(xml) = document.GetDocumentStructureResource().and_then(|r| r.GetStream()).map(|s| read_all(&s)) {
                outline(&String::from_utf8_lossy(&xml), &targets, first_page, &mut toc);
            }
        }

        let (mut title, mut authors) = (String::new(), String::new());
        if let Ok(properties) = package.GetCoreProperties() {
            title = properties.GetTitle().map(take).unwrap_or_default();
            authors = properties.GetCreator().map(take).unwrap_or_default();
        }
        if title.trim().is_empty() {
            title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let info = Opened {
            title: collapse_whitespace(&title),
            authors: collapse_whitespace(&authors),
            sizes: sizes.clone(),
            toc,
        };
        Ok((Document { _package: package, pages, sizes, rasterizers }, info))
    }
}

/// The page's size, from the document's advisory size or else from the page itself.
unsafe fn page_size(reference: &IXpsOMPageReference) -> Result<(f32, f32)> {
    // SAFETY: called on the worker thread that owns the reference.
    unsafe {
        if let Ok(size) = reference.GetAdvisoryPageDimensions()
            && size.width > 0.0
            && size.height > 0.0
        {
            return Ok((size.width, size.height));
        }
        let size = reference
            .GetPage()
            .and_then(|page| page.GetPageDimensions())
            .map_err(|e| damaged("A page of the XPS document could not be read", &e))?;
        let _ = reference.DiscardPage();
        Ok((size.width.max(1.0), size.height.max(1.0)))
    }
}

impl Document {
    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        let (Some(reference), Some(&(w, h))) = (self.pages.get(page as usize), self.sizes.get(page as usize)) else {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("The XPS document has no page {}.", page + 1)));
        };
        let (width, height) = (width.max(1), height.max(1));
        let failed =
            |e: windows::core::Error| damaged(&format!("Page {} of the XPS document could not be drawn", page + 1), &e);
        // SAFETY: on the worker thread that owns these objects; the buffer
        // holds exactly width × height pixels at the stride given.
        unsafe {
            let source = reference.GetPage().map_err(failed)?;
            let rasterizer = self
                .rasterizers
                .CreateRasterizer(
                    &source,
                    width as f32 * UNITS_PER_INCH / w,
                    height as f32 * UNITS_PER_INCH / h,
                    XPSRAS_RENDERING_MODE_ANTIALIASED,
                    XPSRAS_RENDERING_MODE_ANTIALIASED,
                    XPSRAS_PIXEL_FORMAT_32BPP_PBGRA_UINT_SRGB,
                    XPSRAS_BACKGROUND_COLOR_OPAQUE,
                )
                .map_err(failed)?;
            let bitmap = rasterizer.RasterizeRect(0, 0, width as i32, height as i32, None).map_err(failed)?;
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            bitmap.CopyPixels(std::ptr::null(), width * 4, &mut pixels).map_err(failed)?;
            drop(rasterizer);
            drop(source);
            // Pages are reloaded when drawn again, so memory stays at one page.
            let _ = reference.DiscardPage();
            Ok(pixels)
        }
    }
}

/// A string Windows allocated, freed once copied.
fn take(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated string from the XPS API, freed here once.
    unsafe {
        let value = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as *const _));
        value
    }
}

fn read_all(stream: &IStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: the buffer is valid for its length and `read` receives the count.
        let hr = unsafe { stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)) };
        if hr.is_err() || read == 0 || bytes.len() > 16 * 1024 * 1024 {
            return bytes;
        }
        bytes.extend_from_slice(&buffer[..read as usize]);
    }
}

/// Outline entries of a DocumentStructure part. A target names a link
/// target on a page (`…fdoc#name`); `#PageN` style numbers are read too.
fn outline(xml: &str, targets: &[(String, u32)], first_page: u32, toc: &mut Vec<TocEntry>) {
    let Ok(document) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else { return };
    for entry in document.descendants().filter(|n| n.has_tag_name("OutlineEntry")) {
        let title = collapse_whitespace(entry.attribute("Description").unwrap_or_default());
        if title.is_empty() {
            continue;
        }
        let depth = entry.attribute("OutlineLevel").and_then(|l| l.trim().parse::<u32>().ok()).unwrap_or(1).max(1) - 1;
        let fragment = entry.attribute("OutlineTarget").and_then(|t| t.split_once('#')).map(|(_, f)| f.trim());
        let page = fragment.and_then(|f| {
            targets.iter().find(|(name, _)| name == f).map(|&(_, page)| page).or_else(|| {
                let digits = f.trim_start_matches(|c: char| !c.is_ascii_digit());
                digits.parse::<u32>().ok().filter(|&n| n >= 1).map(|n| first_page + n - 1)
            })
        });
        toc.push(TocEntry { title, depth, target: page.map(|p| (p, String::new())) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_targets_named_pages() {
        let xml = r##"<DocumentStructure xmlns="http://schemas.microsoft.com/xps/2005/06/documentstructure">
            <DocumentStructure.Outline><DocumentOutline xml:lang="en-US">
              <OutlineEntry OutlineLevel="1" OutlineTarget="../FixedDocument.fdoc#Intro" Description="Introduction"/>
              <OutlineEntry OutlineLevel="2" OutlineTarget="../FixedDocument.fdoc#Page3" Description=" A   part "/>
              <OutlineEntry OutlineLevel="1" Description="Heading only"/>
            </DocumentOutline></DocumentStructure.Outline></DocumentStructure>"##;
        let mut toc = Vec::new();
        outline(xml, &[("Intro".to_owned(), 0)], 0, &mut toc);
        let got: Vec<_> = toc.iter().map(|e| (e.title.as_str(), e.depth, e.target.as_ref().map(|t| t.0))).collect();
        assert_eq!(got, vec![("Introduction", 0, Some(0)), ("A part", 1, Some(2)), ("Heading only", 0, None)]);
    }
}

use super::{PageObject, PdfEngine, TextLayer, c_int, c_uint, c_ulong};
use crate::browse::{Fact, Inspection, center};
use crate::{Error, ErrorKind, Result};

#[repr(C)]
#[derive(Default)]
pub(super) struct ImageMetadata {
    width: c_uint,
    height: c_uint,
    horizontal_dpi: f32,
    vertical_dpi: f32,
    bits_per_pixel: c_uint,
    colorspace: c_int,
    marked_content_id: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Matrix {
    const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    fn point(self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    fn compose(self, child: Self) -> Self {
        let (e, f) = self.point(child.e, child.f);
        Self {
            a: self.a * child.a + self.c * child.b,
            b: self.b * child.a + self.d * child.b,
            c: self.a * child.c + self.c * child.d,
            d: self.b * child.c + self.d * child.d,
            e,
            f,
        }
    }
}

struct Scan {
    dpi: u32,
    native: (f32, f32),
    colour: &'static str,
    compression: String,
}

const KINDS: [&str; 3] = ["Made digitally", "Scanned, with OCR text", "Scanned, no text"];
const SUMMARY_KINDS: [&str; 3] = ["made digitally", "scanned with OCR text", "scanned without text"];

fn kind(text: &TextLayer<'_>, scan: &Option<Scan>) -> usize {
    match (scan.is_some(), text.char_count() > 0) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => 2,
    }
}

impl PdfEngine {
    pub(crate) fn inspect(&self, id: u64, page: u32, file_size: Option<u64>, whole_book: bool) -> Result<Inspection> {
        let document =
            self.documents.get(&id).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, "That PDF is not open."))?;
        let text = self.text_layer(id, page)?;
        let scan = text.scan();
        let mut facts = vec![Fact::new("Page kind", KINDS[kind(&text, &scan)])];
        if let Some(scan) = &scan {
            if scan.dpi > 0 {
                facts.push(Fact::new("Scan resolution", format!("{} dpi", scan.dpi)));
            }
            if !scan.colour.is_empty() {
                facts.push(Fact::new("Scan colour", scan.colour));
            }
            facts.push(Fact::new("Scan compression", &scan.compression));
        }

        if whole_book {
            facts.extend(self.sample_document(id, document.page_count, page, &text, &scan));
        }
        for tag in ["Producer", "Creator"] {
            let value = self.meta(document.handle, tag);
            if !value.is_empty() {
                facts.push(Fact::new(tag, value));
            }
        }
        let mut version = 0;
        // SAFETY: a live document and a writable version.
        if unsafe { (self.api.FPDF_GetFileVersion)(document.handle, &mut version) } != 0 {
            facts.push(Fact::new("PDF version", format!("{}.{}", version / 10, version % 10)));
        }
        let (w, h) = document.sizes[page as usize];
        facts.push(Fact::new("Page size", format!("{:.1} × {:.1} mm", w * 25.4 / 72.0, h * 25.4 / 72.0)));
        if let Some(bytes) = file_size {
            facts.push(Fact::new(
                "Size per page",
                format!("{:.1} KB", bytes as f64 / f64::from(document.page_count) / 1024.0),
            ));
        }
        Ok(Inspection {
            facts,
            native_size: scan.map(|s| s.native).filter(|&(w, h)| w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0),
            center: center(text.rects(0, text.char_count())),
        })
    }

    fn sample_document(
        &self,
        id: u64,
        page_count: u32,
        page: u32,
        text: &TextLayer<'_>,
        scan: &Option<Scan>,
    ) -> Vec<Fact> {
        let mut counts = [0; KINDS.len()];
        let mut resolutions = Vec::new();
        let samples = page_count.min(20);
        for i in 0..samples {
            let index = (u64::from(i) * u64::from(page_count - 1) / u64::from((samples - 1).max(1))) as u32;
            if index == page {
                counts[kind(text, scan)] += 1;
                resolutions.extend(scan.as_ref().filter(|s| s.dpi > 0).map(|s| s.dpi));
            } else if let Ok(other) = self.text_layer(id, index) {
                let other_scan = other.scan();
                counts[kind(&other, &other_scan)] += 1;
                resolutions.extend(other_scan.filter(|s| s.dpi > 0).map(|s| s.dpi));
            }
        }
        let summary = SUMMARY_KINDS
            .iter()
            .zip(counts)
            .filter(|(_, n)| *n > 0)
            .map(|(kind, n)| format!("{n} {kind}"))
            .collect::<Vec<_>>()
            .join(" · ");
        let mut facts = vec![Fact::new(format!("{} pages checked", counts.iter().sum::<u32>()).as_str(), summary)];
        if let (Some(low), Some(high)) = (resolutions.iter().min(), resolutions.iter().max()) {
            let dpi = if low == high { format!("{low} dpi") } else { format!("{low}–{high} dpi") };
            facts.push(Fact::new("Sampled scan resolution", dpi));
        }
        facts
    }
}

impl TextLayer<'_> {
    fn scan(&self) -> Option<Scan> {
        let mut best = None;
        // SAFETY: the text layer keeps the page and its objects alive.
        let count = unsafe { (self.api.FPDFPage_CountObjects)(self.page) };
        for i in 0..count {
            let object = unsafe { (self.api.FPDFPage_GetObject)(self.page, i) };
            self.find_scan(object, Matrix::IDENTITY, 0, &mut best);
        }
        let (_, object, transform) = best?;
        let mut image = ImageMetadata::default();
        // SAFETY: the selected object belongs to this page and the output has PDFium's layout.
        if unsafe { (self.api.FPDFImageObj_GetImageMetadata)(object, self.page, &mut image) } == 0 {
            return None;
        }
        let x_points = transform.a.hypot(transform.b);
        let (a, b) = self.image_axes(transform);
        let (w, h) = if a.0.abs() >= a.1.abs() {
            (image.width as f32 / a.0.abs(), image.height as f32 / b.1.abs())
        } else {
            (image.height as f32 / b.0.abs(), image.width as f32 / a.1.abs())
        };
        let dpi = (image.width as f32 * 72.0 / x_points).round() as u32;
        let colour = match (image.bits_per_pixel, image.colorspace) {
            (1, 0 | 1 | 4) => "Black and white",
            (_, 1 | 4) => "Greyscale",
            (_, 2 | 3 | 5 | 6 | 8..=11) => "Colour",
            (bits, 7) if bits >= 24 => "Colour",
            _ => "",
        };
        let compression = self.image_filters(object);
        Some(Scan { dpi, native: (w, h), colour, compression })
    }

    fn image_axes(&self, matrix: Matrix) -> ((f32, f32), (f32, f32)) {
        let displayed = |x, y| {
            let (x, y) = matrix.point(x, y);
            self.to_fraction(x.into(), y.into())
        };
        let (x, y) = displayed(0.0, 0.0);
        let (ax, ay) = displayed(1.0, 0.0);
        let (bx, by) = displayed(0.0, 1.0);
        ((ax - x, ay - y), (bx - x, by - y))
    }

    fn find_scan(&self, object: PageObject, parent: Matrix, depth: u32, best: &mut Option<(f32, PageObject, Matrix)>) {
        if object.is_null() || depth >= 32 {
            return;
        }
        // SAFETY: every object belongs to the live page or to one of its forms.
        unsafe {
            let kind = (self.api.FPDFPageObj_GetType)(object);
            if !matches!(kind, 3 | 5) {
                return;
            }
            let mut matrix = Matrix::IDENTITY;
            if (self.api.FPDFPageObj_GetMatrix)(object, &mut matrix) == 0 {
                return;
            }
            let matrix = parent.compose(matrix);
            if kind == 5 {
                for i in 0..(self.api.FPDFFormObj_CountObjects)(object) {
                    let child = (self.api.FPDFFormObj_GetObject)(object, i as c_ulong);
                    self.find_scan(child, matrix, depth + 1, best);
                }
                return;
            }
            let ((ax, ay), (bx, by)) = self.image_axes(matrix);
            let (x, y) = self.to_fraction(matrix.e.into(), matrix.f.into());
            let inside = |origin: f32, a: f32, b: f32| {
                (origin + a.max(0.0) + b.max(0.0)).clamp(0.0, 1.0) - (origin + a.min(0.0) + b.min(0.0)).clamp(0.0, 1.0)
            };
            let area = (ax * by - ay * bx).abs().min(inside(x, ax, bx) * inside(y, ay, by));
            if area >= 0.8 && best.is_none_or(|(previous, _, _)| area > previous) {
                *best = Some((area, object, matrix));
            }
        }
    }

    fn image_filters(&self, object: PageObject) -> String {
        // SAFETY: the object belongs to the live page.
        let count = unsafe { (self.api.FPDFImageObj_GetImageFilterCount)(object) };
        let mut names = Vec::new();
        for i in 0..count {
            let mut buffer = [0_u8; 128];
            // SAFETY: the buffer is writable for its supplied length.
            let written = unsafe {
                (self.api.FPDFImageObj_GetImageFilter)(object, i, buffer.as_mut_ptr().cast(), buffer.len() as c_ulong)
            };
            if (2..=buffer.len()).contains(&(written as usize))
                && let Ok(name) = std::str::from_utf8(&buffer[..written as usize - 1])
            {
                names.push(
                    match name {
                        "JBIG2Decode" => "JBIG2",
                        "DCTDecode" => "JPEG",
                        "JPXDecode" => "JPEG 2000",
                        "CCITTFaxDecode" => "Fax",
                        "FlateDecode" => "Flate",
                        name => name,
                    }
                    .to_owned(),
                );
            }
        }
        if count == 0 {
            "Uncompressed".into()
        } else if names.is_empty() {
            "Unknown".into()
        } else {
            names.join(", ")
        }
    }
}

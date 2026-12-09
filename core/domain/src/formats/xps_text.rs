//! The text of XPS and OpenXPS pages, read from the package for search
//! and selection (Windows draws the pages; this reads only their text).
//!
//! Pages are found as Windows' reader finds them: the package's fixed
//! representation (a document sequence), its documents, and their pages.
//! Each `Glyphs` element is a run of text: its Unicode string, origin and
//! size, advance widths from `Indices` where given and from the font's own
//! metrics otherwise, with cluster maps, right-to-left runs, and the
//! transforms of the run and the canvases around it (inline, as property
//! elements or as static resources). Obfuscated fonts are restored first.
//! Characters become words at white space and where runs on one line part,
//! and lines change where the baseline moves.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};

use roxmltree::{Document, Node};
use zip::ZipArchive;

use super::memory::{decode, xml_declared_encoding};
use super::words::WordLayout;
use crate::book::TextRect;

/// Largest part read from the package.
const MAX_PART: u64 = 64 * 1024 * 1024;

/// An affine transform: x' = a x + c y + e, y' = b x + d y + f.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Matrix([f32; 6]);

impl Matrix {
    const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn parse(text: &str) -> Option<Matrix> {
        let values: Vec<f32> =
            text.split([',', ' ']).filter(|v| !v.is_empty()).filter_map(|v| v.parse().ok()).collect();
        <[f32; 6]>::try_from(values).ok().map(Matrix)
    }

    /// `self` applied after `inner`: a point is transformed by `inner`, then by `self`.
    fn then(inner: Matrix, outer: Matrix) -> Matrix {
        let [a, b, c, d, e, f] = inner.0;
        let [p, q, r, s, t, u] = outer.0;
        Matrix([a * p + b * r, a * q + b * s, c * p + d * r, c * q + d * s, e * p + f * r + t, e * q + f * s + u])
    }

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// How much the transform scales lengths, on average.
    fn scale(&self) -> f32 {
        let [a, b, c, d, ..] = self.0;
        (a * d - b * c).abs().sqrt()
    }
}

struct Package {
    zip: ZipArchive<BufReader<File>>,
    /// Lower-cased, percent-decoded part name → archive indices (several for an interleaved part).
    parts: HashMap<String, Vec<usize>>,
}

impl Package {
    fn open(path: &Path) -> Option<Self> {
        let zip = ZipArchive::new(BufReader::new(File::open(path).ok()?)).ok()?;
        let mut pieces: HashMap<String, Vec<(u32, usize)>> = HashMap::new();
        for index in 0..zip.len() {
            let Some(name) = zip.name_for_index(index) else { continue };
            let name = percent_decode(name).to_lowercase();
            // An interleaved part is stored as "<part>/[0].piece" … "<part>/[n].last.piece".
            if let Some((part, piece)) = name.rsplit_once('/')
                && let Some(number) = piece.strip_prefix('[').and_then(|p| p.split_once(']')).map(|(n, _)| n)
                && piece.ends_with(".piece")
                && let Ok(number) = number.parse::<u32>()
            {
                pieces.entry(part.to_owned()).or_default().push((number, index));
                continue;
            }
            pieces.entry(name).or_default().push((0, index));
        }
        let parts = pieces
            .into_iter()
            .map(|(name, mut list)| {
                list.sort();
                (name, list.into_iter().map(|(_, i)| i).collect())
            })
            .collect();
        Some(Self { zip, parts })
    }

    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let indices = self.parts.get(&percent_decode(name.trim_start_matches('/')).to_lowercase())?.clone();
        let mut bytes = Vec::new();
        for index in indices {
            let entry = self.zip.by_index(index).ok()?;
            entry.take(MAX_PART.saturating_sub(bytes.len() as u64)).read_to_end(&mut bytes).ok()?;
        }
        Some(bytes)
    }

    fn text(&mut self, name: &str) -> Option<String> {
        let bytes = self.read(name)?;
        let declared = xml_declared_encoding(&bytes);
        Some(decode(&bytes, declared.as_deref()))
    }
}

fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(value) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A part name from a reference relative to the part `base`.
fn resolve(base: &str, target: &str) -> String {
    let target = target.split('#').next().unwrap_or_default();
    let mut parts: Vec<&str> =
        if target.starts_with('/') { Vec::new() } else { base.trim_start_matches('/').split('/').collect() };
    if !target.starts_with('/') {
        parts.pop();
    }
    for piece in target.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// The text of an XPS document's pages.
pub(super) struct XpsText {
    package: Mutex<Package>,
    pages: Vec<String>,
    fonts: Mutex<HashMap<String, Option<Arc<Vec<u8>>>>>,
    /// The page last laid out, kept for repeated selection while dragging.
    last: Mutex<Option<(u32, Arc<WordLayout>)>>,
}

impl XpsText {
    pub(super) fn open(path: &Path) -> Option<Self> {
        let mut package = Package::open(path)?;
        let rels = package.text("_rels/.rels")?;
        let rels = Document::parse(&rels).ok()?;
        let sequence = rels
            .descendants()
            .filter(|n| n.tag_name().name() == "Relationship")
            .find(|n| attr(*n, "Type").is_some_and(|t| t.ends_with("/fixedrepresentation")))
            .and_then(|n| attr(n, "Target"))
            .map(|t| resolve("", t))?;
        let sequence_xml = package.text(&sequence)?;
        let sequence_doc = Document::parse(&sequence_xml).ok()?;
        let mut pages = Vec::new();
        for reference in sequence_doc.descendants().filter(|n| n.tag_name().name() == "DocumentReference") {
            let Some(document) = attr(reference, "Source").map(|s| resolve(&sequence, s)) else { continue };
            let Some(document_xml) = package.text(&document) else { continue };
            let Ok(document_doc) = Document::parse(&document_xml) else { continue };
            for content in document_doc.descendants().filter(|n| n.tag_name().name() == "PageContent") {
                if let Some(page) = attr(content, "Source") {
                    pages.push(resolve(&document, page));
                }
            }
        }
        (!pages.is_empty()).then(|| Self {
            package: Mutex::new(package),
            pages,
            fonts: Mutex::new(HashMap::new()),
            last: Mutex::new(None),
        })
    }

    /// The words of a page, with boxes as fractions of the page.
    pub(super) fn layout(&self, page: u32) -> Arc<WordLayout> {
        if let Some((cached, layout)) = super::lock(&self.last).as_ref()
            && *cached == page
        {
            return Arc::clone(layout);
        }
        let layout = Arc::new(self.read_page(page).unwrap_or_default());
        *super::lock(&self.last) = Some((page, Arc::clone(&layout)));
        layout
    }

    fn read_page(&self, page: u32) -> Option<WordLayout> {
        let part = self.pages.get(page as usize)?;
        let xml = super::lock(&self.package).text(part)?;
        let document = Document::parse(&xml).ok()?;
        let root = document.root_element();
        let width: f32 = attr(root, "Width").and_then(|w| w.parse().ok()).filter(|w: &f32| *w > 0.0)?;
        let height: f32 = attr(root, "Height").and_then(|h| h.parse().ok()).filter(|h: &f32| *h > 0.0)?;
        let mut page_text = PageText { xps: self, part, resources: HashMap::new(), builder: Builder::default() };
        page_text.collect_resources(root);
        page_text.walk(root, Matrix::IDENTITY);
        Some(page_text.builder.finish(width, height))
    }

    fn font(&self, part: &str) -> Option<Arc<Vec<u8>>> {
        let key = part.to_lowercase();
        if let Some(font) = super::lock(&self.fonts).get(&key) {
            return font.clone();
        }
        let font = super::lock(&self.package).read(part).map(|mut bytes| {
            if part.to_ascii_lowercase().ends_with(".odttf") {
                deobfuscate(part, &mut bytes);
            }
            Arc::new(bytes)
        });
        super::lock(&self.fonts).insert(key, font.clone());
        font
    }
}

/// Restores an obfuscated font: its first 32 bytes are XORed with the GUID
/// that names the font part.
fn deobfuscate(part: &str, bytes: &mut [u8]) {
    let stem = part.rsplit('/').next().unwrap_or(part);
    let stem = stem.split('.').next().unwrap_or(stem);
    let hex: Vec<u8> = stem.bytes().filter(u8::is_ascii_hexdigit).collect();
    if hex.len() != 32 || bytes.len() < 32 {
        return;
    }
    let mut key = [0u8; 16];
    for (i, k) in key.iter_mut().enumerate() {
        *k = u8::from_str_radix(std::str::from_utf8(&hex[i * 2..i * 2 + 2]).unwrap_or("00"), 16).unwrap_or(0);
    }
    for (i, byte) in bytes.iter_mut().take(32).enumerate() {
        *byte ^= key[15 - i % 16];
    }
}

struct PageText<'x> {
    xps: &'x XpsText,
    part: &'x str,
    resources: HashMap<String, Matrix>,
    builder: Builder,
}

impl PageText<'_> {
    /// Transforms named in the page's resource dictionaries, inline or remote.
    fn collect_resources(&mut self, root: Node) {
        for dictionary in root.descendants().filter(|n| n.tag_name().name() == "ResourceDictionary") {
            if let Some(source) = attr(dictionary, "Source") {
                let part = resolve(self.part, source);
                if let Some(xml) = super::lock(&self.xps.package).text(&part)
                    && let Ok(remote) = Document::parse(&xml)
                {
                    self.add_transforms(remote.root_element());
                }
            }
            self.add_transforms(dictionary);
        }
    }

    fn add_transforms(&mut self, dictionary: Node) {
        for transform in dictionary.descendants().filter(|n| n.tag_name().name() == "MatrixTransform") {
            if let (Some(key), Some(matrix)) =
                (attr(transform, "Key"), attr(transform, "Matrix").and_then(Matrix::parse))
            {
                self.resources.insert(key.to_owned(), matrix);
            }
        }
    }

    /// An element's own transform: its RenderTransform attribute (a matrix or
    /// a static resource) or its `.RenderTransform` property element.
    fn local(&self, node: Node) -> Matrix {
        if let Some(value) = attr(node, "RenderTransform") {
            let value = value.trim();
            if let Some(key) = value.strip_prefix("{StaticResource").and_then(|r| r.strip_suffix('}')) {
                return self.resources.get(key.trim()).copied().unwrap_or(Matrix::IDENTITY);
            }
            return Matrix::parse(value).unwrap_or(Matrix::IDENTITY);
        }
        node.children()
            .filter(|c| c.is_element() && c.tag_name().name().ends_with(".RenderTransform"))
            .flat_map(|c| c.descendants())
            .find(|n| n.tag_name().name() == "MatrixTransform")
            .and_then(|m| attr(m, "Matrix"))
            .and_then(Matrix::parse)
            .unwrap_or(Matrix::IDENTITY)
    }

    fn walk(&mut self, node: Node, matrix: Matrix) {
        for child in node.children().filter(Node::is_element) {
            let name = child.tag_name().name();
            // Property elements (resources, brushes, clips) hold no page text.
            if name.contains('.') {
                continue;
            }
            match name {
                "Canvas" => {
                    let inner = Matrix::then(self.local(child), matrix);
                    self.walk(child, inner);
                }
                "Glyphs" => {
                    let inner = Matrix::then(self.local(child), matrix);
                    self.glyphs(child, inner);
                }
                _ => {}
            }
        }
    }

    fn glyphs(&mut self, node: Node, matrix: Matrix) {
        let Some(text) = attr(node, "UnicodeString") else { return };
        let text = text.strip_prefix("{}").unwrap_or(text);
        if text.trim().is_empty() {
            return;
        }
        let em: f32 = attr(node, "FontRenderingEmSize").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let x0: f32 = attr(node, "OriginX").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let y0: f32 = attr(node, "OriginY").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        if em <= 0.0 {
            return;
        }
        let right_to_left = attr(node, "BidiLevel").and_then(|b| b.parse::<u32>().ok()).is_some_and(|b| b % 2 == 1);
        let font_uri = attr(node, "FontUri").unwrap_or_default();
        let face_index = font_uri.split_once('#').and_then(|(_, i)| i.parse().ok()).unwrap_or(0);
        let bytes = (!font_uri.is_empty()).then(|| self.xps.font(&resolve(self.part, font_uri))).flatten();
        let face = bytes.as_deref().and_then(|b| ttf_parser::Face::parse(b, face_index).ok());
        let units = face.as_ref().map_or(1000.0, |f| f32::from(f.units_per_em()));
        let (ascent, descent) = face
            .as_ref()
            .map(|f| (f32::from(f.ascender()) / units, -f32::from(f.descender()) / units))
            .unwrap_or((0.8, 0.2));

        let chars: Vec<char> = text.chars().collect();
        let clusters = clusters(attr(node, "Indices").unwrap_or_default(), &chars);
        // Pen position along the run, in the run's own units.
        let mut pen = x0;
        let mut boxes: Vec<(char, f32, f32)> = Vec::with_capacity(chars.len());
        for cluster in clusters {
            let advance: f32 = cluster
                .glyphs
                .iter()
                .map(|glyph| match glyph.advance {
                    Some(advance) => advance / 100.0 * em,
                    None => {
                        let id = glyph.index.or_else(|| {
                            let c = chars.get(cluster.start).copied()?;
                            face.as_ref().and_then(|f| f.glyph_index(c)).map(|g| g.0)
                        });
                        match (&face, id) {
                            (Some(f), Some(id)) => {
                                f32::from(f.glyph_hor_advance(ttf_parser::GlyphId(id)).unwrap_or(0)) / units * em
                            }
                            _ => 0.5 * em,
                        }
                    }
                })
                .sum();
            let (from, to) = if right_to_left { (pen - advance, pen) } else { (pen, pen + advance) };
            let n = cluster.count.max(1) as f32;
            for k in 0..cluster.count {
                let Some(&c) = chars.get(cluster.start + k) else { break };
                let share = (to - from) / n;
                let (a, b) = if right_to_left {
                    (to - share * (k + 1) as f32, to - share * k as f32)
                } else {
                    (from + share * k as f32, from + share * (k + 1) as f32)
                };
                boxes.push((c, a, b));
            }
            pen = if right_to_left { pen - advance } else { pen + advance };
        }

        let (top, bottom) = (y0 - ascent * em, y0 + descent * em);
        let baseline = matrix.apply(x0, y0);
        self.builder.run(
            baseline,
            em * matrix.scale(),
            boxes.into_iter().map(|(c, a, b)| {
                let corners =
                    [matrix.apply(a, top), matrix.apply(b, top), matrix.apply(a, bottom), matrix.apply(b, bottom)];
                let left = corners.iter().map(|p| p.0).fold(f32::MAX, f32::min);
                let right = corners.iter().map(|p| p.0).fold(f32::MIN, f32::max);
                let top = corners.iter().map(|p| p.1).fold(f32::MAX, f32::min);
                let bottom = corners.iter().map(|p| p.1).fold(f32::MIN, f32::max);
                (c, [left, top, right, bottom])
            }),
        );
    }
}

/// One glyph of an `Indices` entry: its index and advance (1/100 em), where given.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Glyph {
    index: Option<u16>,
    advance: Option<f32>,
}

/// Characters drawn by one or more glyphs together.
#[derive(Debug, Clone, PartialEq)]
struct Cluster {
    start: usize,
    count: usize,
    glyphs: Vec<Glyph>,
}

/// Groups a run's characters with their glyphs from the `Indices`
/// attribute: "[(chars[:glyphs])][index][,advance[,u[,v]]]" entries
/// separated by ";". Characters past the entries get one glyph each.
fn clusters(indices: &str, chars: &[char]) -> Vec<Cluster> {
    let mut entries: Vec<(Option<(usize, usize)>, Glyph)> = Vec::new();
    if !indices.trim().is_empty() {
        for entry in indices.split(';') {
            let mut entry = entry.trim();
            let mut map = None;
            if let Some(rest) = entry.strip_prefix('(')
                && let Some((inside, after)) = rest.split_once(')')
            {
                let (c, g) = inside.split_once(':').unwrap_or((inside, "1"));
                map = Some((c.trim().parse().unwrap_or(1), g.trim().parse().unwrap_or(1)));
                entry = after;
            }
            let mut fields = entry.split(',');
            let index = fields.next().and_then(|f| f.trim().parse().ok());
            let advance = fields.next().and_then(|f| f.trim().parse().ok());
            entries.push((map, Glyph { index, advance }));
        }
    }
    let mut clusters = Vec::new();
    let mut char_at = 0;
    let mut i = 0;
    while i < entries.len() && char_at < chars.len() {
        let (map, glyph) = entries[i];
        let (count, glyph_count) = map.unwrap_or((1, 1));
        let glyph_count = glyph_count.max(1);
        let mut glyphs = vec![glyph];
        glyphs.extend(entries.iter().skip(i + 1).take(glyph_count - 1).map(|(_, g)| *g));
        clusters.push(Cluster { start: char_at, count: count.max(1), glyphs });
        char_at += count.max(1);
        i += glyph_count;
    }
    while char_at < chars.len() {
        clusters.push(Cluster { start: char_at, count: 1, glyphs: vec![Glyph { index: None, advance: None }] });
        char_at += 1;
    }
    // A cluster map may claim more characters than the run has.
    if let Some(last) = clusters.last_mut() {
        last.count = last.count.min(chars.len().saturating_sub(last.start));
    }
    clusters
}

/// A word being built: its text, box (left, top, right, bottom) and each character's left and right edge.
struct Pending {
    text: String,
    rect: [f32; 4],
    spans: Vec<(f32, f32)>,
}

/// Builds words and lines from runs of characters with boxes in page units.
#[derive(Default)]
struct Builder {
    words: Vec<(Pending, usize)>,
    current: Option<Pending>,
    line: usize,
    /// The previous run: its baseline, em size and right edge.
    previous: Option<((f32, f32), f32, f32)>,
}

impl Builder {
    fn run(&mut self, baseline: (f32, f32), em: f32, chars: impl Iterator<Item = (char, [f32; 4])>) {
        let mut chars = chars.peekable();
        let Some(&(_, first)) = chars.peek() else { return };
        if let Some(((_, y), previous_em, right)) = self.previous {
            let tolerance = previous_em.max(em) * 0.5;
            if (baseline.1 - y).abs() > tolerance || first[0] < right - tolerance * 2.0 {
                self.flush();
                self.line += 1;
            } else if first[0] - right > 0.15 * em {
                // A gap between runs on one line separates words.
                self.flush();
            }
        }
        let mut right = first[2];
        for (c, b) in chars {
            right = right.max(b[2]);
            if c.is_whitespace() {
                self.flush();
                continue;
            }
            match &mut self.current {
                Some(word) => {
                    word.text.push(c);
                    word.rect[0] = word.rect[0].min(b[0]);
                    word.rect[1] = word.rect[1].min(b[1]);
                    word.rect[2] = word.rect[2].max(b[2]);
                    word.rect[3] = word.rect[3].max(b[3]);
                    word.spans.push((b[0], b[2]));
                }
                None => self.current = Some(Pending { text: c.to_string(), rect: b, spans: vec![(b[0], b[2])] }),
            }
        }
        self.previous = Some((baseline, em, right));
    }

    fn flush(&mut self) {
        if let Some(word) = self.current.take() {
            self.words.push((word, self.line));
        }
    }

    fn finish(mut self, width: f32, height: f32) -> WordLayout {
        self.flush();
        let mut layout = WordLayout::default();
        let x = |v: f32| (v / width).clamp(0.0, 1.0);
        let y = |v: f32| (v / height).clamp(0.0, 1.0);
        for (word, line) in self.words {
            let [left, top, right, bottom] = word.rect;
            let rect = TextRect { left: x(left), top: y(top), right: x(right), bottom: y(bottom) };
            layout.push_spans(&word.text, rect, line, word.spans.into_iter().map(|(a, b)| (x(a), x(b))).collect());
        }
        layout.finish();
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_characters_with_glyphs() {
        let chars: Vec<char> = "fish".chars().collect();
        // "fi" drawn by one ligature glyph, then two glyphs with advances, then one from the font.
        let got = clusters("(2:1)88,120;72,50;,60", &chars);
        assert_eq!(got.len(), 3);
        assert_eq!(
            (got[0].start, got[0].count, got[0].glyphs[0]),
            (0, 2, Glyph { index: Some(88), advance: Some(120.0) })
        );
        assert_eq!(got[1].glyphs[0], Glyph { index: Some(72), advance: Some(50.0) });
        assert_eq!(got[2].glyphs[0], Glyph { index: None, advance: Some(60.0) });
        assert!(clusters("", &chars).iter().all(|c| c.count == 1 && c.glyphs[0].advance.is_none()));
    }

    #[test]
    fn transforms_compose_inner_first() {
        let scale = Matrix([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        let shift = Matrix([1.0, 0.0, 0.0, 1.0, 10.0, 5.0]);
        // Scaled by the element, then shifted by its canvas.
        assert_eq!(Matrix::then(scale, shift).apply(1.0, 1.0), (12.0, 7.0));
        assert_eq!(Matrix::parse("1,0,0,1,96,48"), Some(Matrix([1.0, 0.0, 0.0, 1.0, 96.0, 48.0])));
        assert_eq!(resolve("Documents/1/Pages/1.fpage", "../Resources/a.odttf"), "Documents/1/Resources/a.odttf");
        assert_eq!(resolve("Documents/1/Pages/1.fpage", "/Resources/b.ttf#1"), "Resources/b.ttf");
    }

    #[test]
    fn restores_obfuscated_fonts() {
        let part = "/Resources/Fonts/0A1B2C3D-4E5F-6071-8293-A4B5C6D7E8F9.odttf";
        let original: Vec<u8> = (0..64u8).collect();
        let mut font = original.clone();
        deobfuscate(part, &mut font);
        assert_ne!(font, original);
        assert_eq!(font[32..], original[32..]);
        // The XOR is its own inverse; the first byte uses the GUID's last byte.
        assert_eq!(font[0], original[0] ^ 0xF9);
        deobfuscate(part, &mut font);
        assert_eq!(font, original);
    }
}

//! TIFF (.tif, .tiff) as a paged book: every page of a multi-page TIFF, such
//! as a scanned book or a fax, in file order. Reduced-resolution images
//! (thumbnails, marked in NewSubfileType) are left out. A page's size comes
//! from its resolution tags, so a 600 dpi scan shows at its paper size; with
//! no resolution, a pixel is 0.75 pt as for comic pages. Pages are decoded
//! with the `tiff` crate (uncompressed, PackBits, LZW, Deflate, CCITT G4 and
//! JPEG) and turned into RGBA here: bilevel, grey, grey with alpha, RGB, RGBA,
//! CMYK, YCbCr and palette images, 8 or 16 bits a sample (1, 2 or 4 for grey
//! and palette), interleaved or planar.
//!
//! The `tiff` crate refuses palette (RGBPalette) images, so Folio finds
//! their directories itself and shows the decoder those pages as grey
//! (BlackIsZero), which gives back the palette indices; the ColorMap is
//! applied here.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use tiff::ColorType;
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use super::comic::{check_size, on_paper, onto_paper};
use crate::book::{Content, Loaded, Pages};
use crate::browse::{Fact, Inspection, Region};
use crate::{Error, ErrorKind, Result};

/// Largest decoded page, in bytes, before conversion.
const MAX_DECODED: usize = 1024 * 1024 * 1024;
/// More pages than any real document has: guards against damaged files.
const MAX_PAGES: usize = 100_000;

/// A decoded page: width, height, RGBA pixels, and whether it is opaque.
struct Rgba {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    opaque: bool,
}

type Source = BufReader<Patched<File>>;

struct Tiff {
    decoder: Mutex<Decoder<Source>>,
    /// The directory (IFD) index of each page.
    ifds: Vec<usize>,
    /// Directories whose photometric interpretation is a palette.
    palettes: HashSet<usize>,
    /// Each page's size in pixels.
    pixels: Vec<(u32, u32)>,
    /// The last page decoded, kept for redrawing it at another size.
    decoded: Mutex<Option<(u32, Arc<Rgba>)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn damaged(error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Damaged, format!("The TIFF file could not be read: {error}"))
}

pub fn load(path: &Path) -> Result<Loaded> {
    let open = || File::open(path).map_err(|e| Error::io("The image could not be opened", &e));
    let (patches, palettes) = palette_directories(&mut BufReader::new(open()?));
    let mut limits = Limits::default();
    limits.decoding_buffer_size = MAX_DECODED;
    let source = BufReader::new(Patched { inner: open()?, position: 0, patches });
    let mut decoder = Decoder::new(source).map_err(damaged)?.with_limits(limits);
    let mut ifds = Vec::new();
    let mut pages = Vec::new();
    let mut pixels = Vec::new();
    let mut index = 0;
    loop {
        let reduced = decoder.find_tag_unsigned::<u32>(Tag::NewSubfileType).ok().flatten().is_some_and(|t| t & 1 != 0);
        if !reduced {
            let (width, height) = decoder.dimensions().map_err(damaged)?;
            let (x_dpi, y_dpi) = resolution(&mut decoder);
            ifds.push(index);
            pixels.push((width, height));
            pages.push((width as f32 * 72.0 / x_dpi, height as f32 * 72.0 / y_dpi));
        }
        if !decoder.more_images() || index + 1 >= MAX_PAGES {
            break;
        }
        // A damaged later directory ends the book rather than refusing it.
        if decoder.next_image().is_err() {
            break;
        }
        index += 1;
    }
    if ifds.is_empty() {
        return Err(Error::new(ErrorKind::Damaged, "The TIFF file has no pages."));
    }
    Ok(Loaded {
        title: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        authors: String::new(),
        language: String::new(),
        right_to_left: false,
        pages,
        spine: Vec::new(),
        toc: Vec::new(),
        content: Content::Paged(Arc::new(Tiff {
            decoder: Mutex::new(decoder),
            ifds,
            palettes,
            pixels,
            decoded: Mutex::new(None),
        })),
    })
}

/// Pixels per inch across and down, from XResolution, YResolution and
/// ResolutionUnit; 96 when they are missing or implausible.
fn resolution(decoder: &mut Decoder<Source>) -> (f32, f32) {
    let unit = decoder.find_tag_unsigned::<u16>(Tag::ResolutionUnit).ok().flatten().unwrap_or(2);
    let per_inch = match unit {
        2 => 1.0,
        3 => 2.54,
        _ => return (96.0, 96.0),
    };
    let mut read = |tag: Tag| {
        decoder
            .find_tag(tag)
            .ok()
            .flatten()
            .and_then(rational)
            .map(|v| (v * per_inch) as f32)
            .filter(|v| (20.0..=10_000.0).contains(v))
    };
    match (read(Tag::XResolution), read(Tag::YResolution)) {
        (Some(x), Some(y)) => (x, y),
        (Some(x), None) => (x, x),
        _ => (96.0, 96.0),
    }
}

/// A resolution value: a rational, as the specification says, or a number.
fn rational(value: tiff::decoder::ifd::Value) -> Option<f64> {
    use tiff::decoder::ifd::Value;
    match value {
        Value::Rational(n, d) if d != 0 => Some(f64::from(n) / f64::from(d)),
        Value::Float(v) => Some(f64::from(v)),
        Value::Double(v) => Some(v),
        Value::Short(v) => Some(f64::from(v)),
        Value::Unsigned(v) => Some(f64::from(v)),
        _ => None,
    }
}

impl Tiff {
    fn decode(&self, page: u32) -> Result<Arc<Rgba>> {
        if let Some((cached, image)) = lock(&self.decoded).as_ref()
            && *cached == page
        {
            return Ok(Arc::clone(image));
        }
        let failed = |e: tiff::TiffError| {
            let unsupported = matches!(e, tiff::TiffError::UnsupportedError(_));
            Error::new(
                if unsupported { ErrorKind::Unsupported } else { ErrorKind::Damaged },
                format!("Page {} could not be read: {e}", page + 1),
            )
        };
        let mut decoder = lock(&self.decoder);
        decoder.seek_to_image(self.ifds[page as usize]).map_err(failed)?;
        let (width, height) = decoder.dimensions().map_err(failed)?;
        let ifd = self.ifds[page as usize];
        let (color, palette) = match decoder.colortype().map_err(failed)? {
            ColorType::Gray(bits) if self.palettes.contains(&ifd) => {
                (ColorType::Palette(bits), decoder.find_tag_unsigned_vec::<u16>(Tag::ColorMap).ok().flatten())
            }
            color => (color, None),
        };
        let planar = decoder.find_tag_unsigned::<u16>(Tag::PlanarConfiguration).ok().flatten() == Some(2);
        let data = decoder.read_image().map_err(failed)?;
        drop(decoder);
        let image = Arc::new(to_rgba(color, width, height, data, planar, palette.as_deref()).map_err(|message| {
            Error::new(ErrorKind::Unsupported, format!("Page {} cannot be shown: {message}", page + 1))
        })?);
        *lock(&self.decoded) = Some((page, Arc::clone(&image)));
        Ok(image)
    }
}

impl Pages for Tiff {
    fn pixel_size(&self, page: u32) -> Option<(u32, u32)> {
        self.pixels.get(page as usize).copied()
    }

    fn inspect(&self, page: u32, _file_size: Option<u64>) -> Result<Inspection> {
        let mut decoder = lock(&self.decoder);
        decoder.seek_to_image(self.ifds[page as usize]).map_err(damaged)?;
        let (w, h) = self.pixels[page as usize];
        let (x, y) = resolution(&mut decoder);
        let dpi = if x == y { format!("{x:.0} dpi") } else { format!("{x:.0} × {y:.0} dpi") };
        let mut facts = vec![Fact::new("Page image", format!("{w} × {h} px")), Fact::new("Image resolution", dpi)];
        if let Ok(Some(bits)) = decoder.find_tag_unsigned_vec::<u16>(Tag::BitsPerSample) {
            let bits = bits.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
            facts.push(Fact::new("Bits per sample", bits));
        }
        let compression = decoder.find_tag_unsigned::<u16>(Tag::Compression).ok().flatten().unwrap_or(1);
        let name = match compression {
            1 => "Uncompressed",
            2..=4 => "Fax",
            5 => "LZW",
            6 | 7 => "JPEG",
            8 | 32946 => "Deflate",
            32773 => "PackBits",
            50000 => "Zstandard",
            _ => "Unknown",
        };
        facts.push(Fact::new("Image compression", name));
        Ok(Inspection { facts, native_size: Some((w as f32, h as f32)), center: None })
    }

    fn render_region(&self, page: u32, region: Region) -> Result<Vec<u8>> {
        let image = self.decode(page)?;
        Ok(onto_paper(region.crop(&image.pixels, (image.width, image.height), image.opaque)?))
    }

    fn render(&self, page: u32, width: u32, height: u32) -> Result<Vec<u8>> {
        if page as usize >= self.ifds.len() {
            return Err(Error::new(ErrorKind::InvalidArgument, format!("The book has no page {}.", page + 1)));
        }
        check_size(width, height)?;
        let image = self.decode(page)?;
        on_paper(&image.pixels, (image.width, image.height), image.opaque, (width, height))
    }
}

/// A file read with some two-byte values replaced.
struct Patched<R> {
    inner: R,
    position: u64,
    patches: Vec<(u64, [u8; 2])>,
}

impl<R: Read> Read for Patched<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        let span = self.position..self.position + read as u64;
        for (offset, bytes) in &self.patches {
            for (i, byte) in bytes.iter().enumerate() {
                let at = offset + i as u64;
                if span.contains(&at) {
                    buf[(at - self.position) as usize] = *byte;
                }
            }
        }
        self.position = span.end;
        Ok(read)
    }
}

impl<R: Seek> Seek for Patched<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.position = self.inner.seek(to)?;
        Ok(self.position)
    }
}

/// Walks a classic TIFF's directories and finds those with a palette
/// photometric interpretation (3): the patch that makes each read as
/// BlackIsZero (1), and their directory indices. BigTIFF files and damaged
/// chains give what was found so far.
fn palette_directories(file: &mut (impl Read + Seek)) -> (Vec<(u64, [u8; 2])>, HashSet<usize>) {
    let (mut patches, mut palettes) = (Vec::new(), HashSet::new());
    let mut header = [0u8; 8];
    if file.read_exact(&mut header).is_err() {
        return (patches, palettes);
    }
    let little = match &header[..4] {
        b"II* " => true,
        b"MM *" => false,
        _ => return (patches, palettes),
    };
    let u16_at = |b: &[u8]| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let u32_at = |b: &[u8]| {
        if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }
    };
    let one = if little { 1u16.to_le_bytes() } else { 1u16.to_be_bytes() };
    let mut offset = u32_at(&header[4..]);
    let mut seen = HashSet::new();
    let mut index = 0;
    while offset != 0 && index < MAX_PAGES && seen.insert(offset) {
        let mut count = [0u8; 2];
        if file.seek(SeekFrom::Start(u64::from(offset))).is_err() || file.read_exact(&mut count).is_err() {
            break;
        }
        let mut entries = vec![0u8; usize::from(u16_at(&count)) * 12 + 4];
        if file.read_exact(&mut entries).is_err() {
            break;
        }
        for (i, entry) in entries.as_chunks::<12>().0.iter().enumerate() {
            // PhotometricInterpretation, one SHORT held in the entry, equal to 3.
            if u16_at(&entry[0..]) == 262
                && u16_at(&entry[2..]) == 3
                && u32_at(&entry[4..]) == 1
                && u16_at(&entry[8..]) == 3
            {
                patches.push((u64::from(offset) + 2 + i as u64 * 12 + 8, one));
                palettes.insert(index);
            }
        }
        offset = u32_at(&entries[entries.len() - 4..]);
        index += 1;
    }
    (patches, palettes)
}

/// Samples of 8 or 16 bits as bytes (16-bit samples keep their high byte).
fn bytes(data: DecodingResult) -> std::result::Result<Vec<u8>, String> {
    match data {
        DecodingResult::U8(v) => Ok(v),
        DecodingResult::U16(v) => Ok(v.into_iter().map(|s| (s >> 8) as u8).collect()),
        _ => Err("its samples are not 8 or 16-bit integers".to_owned()),
    }
}

/// Values of `bits` bits packed in rows (rows start on a byte), unpacked to one byte each.
fn unpack(packed: &[u8], width: u32, height: u32, bits: u8) -> std::result::Result<Vec<u8>, String> {
    let (width, bits) = (width as usize, usize::from(bits));
    let row_bytes = (width * bits).div_ceil(8);
    if packed.len() < row_bytes * height as usize {
        return Err("its pixel data is shorter than the page".to_owned());
    }
    let mask = (1u8 << bits) - 1;
    let mut out = Vec::with_capacity(width * height as usize);
    for row in packed.chunks_exact(row_bytes).take(height as usize) {
        for x in 0..width {
            let bit = x * bits;
            out.push((row[bit / 8] >> (8 - bits - bit % 8)) & mask);
        }
    }
    Ok(out)
}

fn to_rgba(
    color: ColorType,
    width: u32,
    height: u32,
    data: DecodingResult,
    planar: bool,
    palette: Option<&[u16]>,
) -> std::result::Result<Rgba, String> {
    let n = width as usize * height as usize;
    let (samples, depth) = match color {
        ColorType::Gray(b) | ColorType::Palette(b) => (1, b),
        ColorType::GrayA(b) => (2, b),
        ColorType::RGB(b) | ColorType::YCbCr(b) => (3, b),
        ColorType::RGBA(b) | ColorType::CMYK(b) => (4, b),
        other => return Err(format!("its colour format ({other:?}) is not one Folio reads")),
    };
    let packed = matches!(depth, 1 | 2 | 4);
    let values = if packed {
        if samples != 1 {
            return Err(format!("{depth}-bit colour with several samples is not supported"));
        }
        let DecodingResult::U8(raw) = data else { return Err("its pixel data is not in bytes".to_owned()) };
        unpack(&raw, width, height, depth)?
    } else if matches!(depth, 8 | 16) {
        bytes(data)?
    } else {
        return Err(format!("{depth}-bit samples are not supported"));
    };
    if values.len() < n * samples {
        return Err("its pixel data is shorter than the page".to_owned());
    }
    // Planar images hold each sample's plane in turn: interleave them.
    let values = if planar && samples > 1 {
        let mut interleaved = vec![0u8; n * samples];
        for (plane, chunk) in values.chunks_exact(n).take(samples).enumerate() {
            for (i, v) in chunk.iter().enumerate() {
                interleaved[i * samples + plane] = *v;
            }
        }
        interleaved
    } else {
        values
    };

    let mut pixels = Vec::with_capacity(n * 4);
    let mut opaque = true;
    match color {
        ColorType::Gray(_) => {
            let scale = if packed { 255 / ((1u16 << depth) - 1) as u8 } else { 1 };
            for &v in &values[..n] {
                let g = v * scale;
                pixels.extend_from_slice(&[g, g, g, 255]);
            }
        }
        ColorType::Palette(_) => {
            let map = palette.ok_or("its palette (ColorMap) is missing")?;
            let entries = 1usize << depth;
            if map.len() < entries * 3 {
                return Err("its palette (ColorMap) is too short".to_owned());
            }
            for &v in &values[..n] {
                let i = usize::from(v);
                pixels.extend_from_slice(&[
                    (map[i] >> 8) as u8,
                    (map[entries + i] >> 8) as u8,
                    (map[2 * entries + i] >> 8) as u8,
                    255,
                ]);
            }
        }
        ColorType::GrayA(_) => {
            opaque = false;
            for p in values.as_chunks::<2>().0.iter().take(n) {
                pixels.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
        }
        ColorType::RGB(_) => {
            for p in values.as_chunks::<3>().0.iter().take(n) {
                pixels.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        ColorType::RGBA(_) => {
            opaque = false;
            pixels.extend_from_slice(&values[..n * 4]);
        }
        ColorType::CMYK(_) => {
            for p in values.as_chunks::<4>().0.iter().take(n) {
                let k = 255 - u32::from(p[3]);
                let c = |v: u8| ((255 - u32::from(v)) * k / 255) as u8;
                pixels.extend_from_slice(&[c(p[0]), c(p[1]), c(p[2]), 255]);
            }
        }
        ColorType::YCbCr(_) => {
            for p in values.as_chunks::<3>().0.iter().take(n) {
                let (y, cb, cr) = (f32::from(p[0]), f32::from(p[1]) - 128.0, f32::from(p[2]) - 128.0);
                let c = |v: f32| v.round().clamp(0.0, 255.0) as u8;
                pixels.extend_from_slice(&[
                    c(y + 1.402 * cr),
                    c(y - 0.344_136 * cb - 0.714_136 * cr),
                    c(y + 1.772 * cb),
                    255,
                ]);
            }
        }
        _ => unreachable!("refused above"),
    }
    Ok(Rgba { width, height, pixels, opaque })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiff::encoder::{Rational, TiffEncoder, colortype};
    use tiff::tags::ResolutionUnit;

    #[test]
    fn reads_every_page_at_its_resolution_and_skips_thumbnails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Scanned Letter.tif");
        let mut tiff = TiffEncoder::new(File::create(&path).unwrap()).unwrap();
        // Page 1: grey, 300 × 600 pixels at 300 dpi = 72 × 144 pt; dark top half.
        let mut grey = vec![255u8; 300 * 600];
        grey[..300 * 300].fill(0);
        let mut page = tiff.new_image::<colortype::Gray8>(300, 600).unwrap();
        page.resolution(ResolutionUnit::Inch, Rational { n: 300, d: 1 });
        page.write_data(&grey).unwrap();
        // A thumbnail, which is not a page.
        let mut thumb = tiff.new_image::<colortype::Gray8>(10, 20).unwrap();
        thumb.encoder().write_tag(Tag::NewSubfileType, 1u32).unwrap();
        thumb.write_data(&[0u8; 200]).unwrap();
        // Page 2: red RGB without resolution, 40 × 60 pixels = 30 × 45 pt.
        let red: Vec<u8> = [255u8, 0, 0].repeat(40 * 60);
        tiff.write_image::<colortype::RGB8>(40, 60, &red).unwrap();
        drop(tiff);

        assert_eq!(crate::formats::detect(&path).unwrap(), crate::Format::Tiff);
        let book = load(&path).unwrap();
        assert_eq!(book.title, "Scanned Letter");
        assert_eq!(book.pages, [(72.0, 144.0), (30.0, 45.0)]);
        let Content::Paged(pages) = &book.content else { panic!() };
        let first = pages.render(0, 30, 60).unwrap();
        assert_eq!(&first[..4], &[0, 0, 0, 255]);
        assert_eq!(&first[(59 * 30) * 4..][..4], &[255, 255, 255, 255]);
        assert_eq!(&pages.render(1, 20, 30).unwrap()[..4], &[0, 0, 255, 255]);
        assert_eq!(pages.render(2, 20, 30).unwrap_err().kind, ErrorKind::InvalidArgument);
    }

    #[test]
    fn reads_a_palette_page_through_its_color_map() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("palette.tif");
        let mut tiff = TiffEncoder::new(File::create(&path).unwrap()).unwrap();
        let mut page = tiff.new_image::<colortype::Gray8>(2, 1).unwrap();
        // 256 entries: index 1 is blue, the rest black.
        let mut map = vec![0u16; 768];
        map[512 + 1] = 0xFFFF;
        page.encoder().write_tag(Tag::ColorMap, map.as_slice()).unwrap();
        page.write_data(&[0u8, 1]).unwrap();
        drop(tiff);
        // The encoder writes grey (BlackIsZero, 1); make it a palette (3).
        let mut bytes = std::fs::read(&path).unwrap();
        let grey = [0x06, 0x01, 3, 0, 1, 0, 0, 0, 1, 0];
        let at = bytes.windows(grey.len()).position(|w| w == grey).expect("the photometric entry");
        bytes[at + 8] = 3;
        std::fs::write(&path, bytes).unwrap();

        let book = load(&path).unwrap();
        let Content::Paged(pages) = &book.content else { panic!() };
        let pixels = pages.render(0, 2, 1).unwrap();
        assert_eq!(pixels, [0, 0, 0, 255, 255, 0, 0, 255]);
    }

    #[test]
    fn converts_bilevel_palette_cmyk_and_planar_pages() {
        // Bilevel, 1 = white after the decoder's WhiteIsZero handling: 10 pixels, rows padded.
        let bilevel =
            to_rgba(ColorType::Gray(1), 10, 1, DecodingResult::U8(vec![0b1010_0000, 0b0100_0000]), false, None)
                .unwrap();
        let greys: Vec<u8> = bilevel.pixels.chunks(4).map(|p| p[0]).collect();
        assert_eq!(greys, [255, 0, 255, 0, 0, 0, 0, 0, 0, 255]);
        // 2-bit palette: index 1 is green.
        let mut map = vec![0u16; 12];
        map[4 + 1] = 0xFFFF;
        let paletted =
            to_rgba(ColorType::Palette(2), 2, 1, DecodingResult::U8(vec![0b0001_0000]), false, Some(&map)).unwrap();
        assert_eq!(paletted.pixels, [0, 0, 0, 255, 0, 255, 0, 255]);
        // CMYK: pure cyan.
        let cmyk = to_rgba(ColorType::CMYK(8), 1, 1, DecodingResult::U8(vec![255, 0, 0, 0]), false, None).unwrap();
        assert_eq!(cmyk.pixels, [0, 255, 255, 255]);
        // Planar RGB, 16-bit: two pixels, red then blue.
        let planes = DecodingResult::U16(vec![0xFFFF, 0, 0, 0, 0, 0xFFFF]);
        let planar = to_rgba(ColorType::RGB(16), 2, 1, planes, true, None).unwrap();
        assert_eq!(planar.pixels, [255, 0, 0, 255, 0, 0, 255, 255]);
        // Too little data is refused, not a panic.
        assert!(to_rgba(ColorType::RGB(8), 4, 4, DecodingResult::U8(vec![0; 5]), false, None).is_err());
    }
}

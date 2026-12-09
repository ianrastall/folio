//! Kindle books without DRM: MOBI (Mobipocket), AZW, AZW3 (KF8), joint
//! MOBI/KF8 files and PalmDOC (.pdb, .prc), as reflowable books.
//!
//! A Kindle book is a Palm database: numbered records, the first holding the
//! headers. Text records are PalmDOC- or HUFF/CDIC-compressed. A KF8 book
//! keeps its XHTML as skeletons with fragments to insert (described by INDX
//! index records) and refers to its images, stylesheets and positions with
//! `kindle:` links, which are rewritten here. A legacy MOBI book is one HTML
//! stream with `filepos` byte-offset links and `recindex` images, split at
//! its page breaks. Joint files carry both; the KF8 part is used.
//!
//! Every read is bounds-checked: a damaged book is an error, never a panic.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use super::memory::{MemoryBook, STYLESHEET_PATH, decode, escape};
use crate::book::{Content, Loaded};
use crate::drm::Drm;
use crate::{Error, ErrorKind, Result, SpineItem, TocEntry};

const MAX_FILE: u64 = 512 * 1024 * 1024;
const NONE: u32 = 0xFFFF_FFFF;

fn damaged(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Damaged, message)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

// ----------------------------------------------------------------------
// The Palm database

struct Pdb {
    data: Vec<u8>,
    offsets: Vec<usize>,
}

impl Pdb {
    fn parse(data: Vec<u8>) -> Result<Self> {
        let count = u16_at(&data, 76).ok_or_else(|| damaged("The Kindle book is too short to be valid."))? as usize;
        let mut offsets = Vec::with_capacity(count + 1);
        for i in 0..count {
            let offset =
                u32_at(&data, 78 + i * 8).ok_or_else(|| damaged("The Kindle book's record list is damaged."))?;
            offsets.push(offset as usize);
        }
        if offsets.windows(2).any(|w| w[1] < w[0]) || offsets.last().is_some_and(|&o| o > data.len()) {
            return Err(damaged("The Kindle book's record list is damaged."));
        }
        offsets.push(data.len());
        Ok(Self { data, offsets })
    }

    fn count(&self) -> usize {
        self.offsets.len() - 1
    }

    fn record(&self, index: usize) -> Option<&[u8]> {
        let (start, end) = (*self.offsets.get(index)?, *self.offsets.get(index + 1)?);
        self.data.get(start..end)
    }
}

// ----------------------------------------------------------------------
// Headers

struct Header {
    /// The record this section's headers are in (0, or the KF8 boundary).
    start: usize,
    compression: u16,
    text_length: usize,
    text_records: usize,
    encryption: u16,
    utf8: bool,
    version: u32,
    first_resource: u32,
    huff_record: u32,
    huff_count: u32,
    extra_flags: u16,
    ncx_index: u32,
    fragment_index: u32,
    skeleton_index: u32,
    fdst_index: u32,
    full_name: String,
    exth: Exth,
}

#[derive(Default)]
struct Exth {
    values: Vec<(u32, Vec<u8>)>,
}

impl Exth {
    fn parse(data: &[u8]) -> Self {
        let mut values = Vec::new();
        if data.get(0..4) != Some(b"EXTH") {
            return Self { values };
        }
        let count = u32_at(data, 8).unwrap_or(0) as usize;
        let mut at = 12;
        for _ in 0..count.min(4096) {
            let (Some(kind), Some(length)) = (u32_at(data, at), u32_at(data, at + 4)) else { break };
            let length = length as usize;
            if length < 8 {
                break;
            }
            let Some(value) = data.get(at + 8..at + length) else { break };
            values.push((kind, value.to_vec()));
            at += length;
        }
        Self { values }
    }

    fn all(&self, kind: u32) -> impl Iterator<Item = &[u8]> {
        self.values.iter().filter(move |(k, _)| *k == kind).map(|(_, v)| v.as_slice())
    }

    fn text(&self, kind: u32, utf8: bool) -> Option<String> {
        self.all(kind).next().map(|v| text(v, utf8)).map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
    }

    fn number(&self, kind: u32) -> Option<u32> {
        self.all(kind).next().and_then(|v| u32_at(v, 0))
    }
}

fn text(bytes: &[u8], utf8: bool) -> String {
    if utf8 { String::from_utf8_lossy(bytes).into_owned() } else { decode(bytes, Some("windows-1252")) }
}

impl Header {
    fn parse(pdb: &Pdb, start: usize) -> Result<Self> {
        let r = pdb.record(start).ok_or_else(|| damaged("The Kindle book has no header record."))?;
        let field = |at: usize| u32_at(r, at).unwrap_or(NONE);
        let mobi = r.get(16..20) == Some(b"MOBI");
        let length = if mobi { field(20) as usize } else { 0 };
        let utf8 = mobi && field(28) == 65001;
        let version = if mobi { field(36) } else { 0 };
        let has = |at: usize| mobi && at + 4 <= 16 + length;
        let exth = if mobi && field(0x80) != NONE && field(0x80) & 0x40 != 0 {
            Exth::parse(r.get(16 + length..).unwrap_or_default())
        } else {
            Exth::default()
        };
        let full_name = if has(0x58) {
            let (offset, size) = (field(0x54) as usize, field(0x58) as usize);
            r.get(offset..offset.saturating_add(size)).map(|b| text(b, utf8)).unwrap_or_default()
        } else {
            String::new()
        };
        Ok(Self {
            start,
            compression: u16_at(r, 0).unwrap_or(1),
            text_length: field(4) as usize,
            text_records: u16_at(r, 8).unwrap_or(0) as usize,
            encryption: u16_at(r, 12).unwrap_or(0),
            utf8,
            version,
            first_resource: if has(0x6C) { field(0x6C) } else { NONE },
            huff_record: if has(0x70) { field(0x70) } else { NONE },
            huff_count: if has(0x74) { field(0x74) } else { 0 },
            extra_flags: if length >= 0xE4 && version >= 5 { u16_at(r, 0xF2).unwrap_or(0) } else { 0 },
            ncx_index: if has(0xF4) { field(0xF4) } else { NONE },
            fragment_index: if version >= 8 && has(0xF8) { field(0xF8) } else { NONE },
            skeleton_index: if version >= 8 && has(0xFC) { field(0xFC) } else { NONE },
            fdst_index: if version >= 8 && has(0xC0) { field(0xC0) } else { NONE },
            full_name,
            exth,
        })
    }

    /// An index record number, made absolute.
    fn absolute(&self, index: u32) -> Option<usize> {
        (index != NONE).then_some(self.start + index as usize)
    }
}

// ----------------------------------------------------------------------
// Decompression

/// The size of the trailing entries a text record carries after its text.
fn trailing_size(record: &[u8], flags: u16) -> usize {
    let mut size = 0usize;
    let mut bits = flags >> 1;
    while bits != 0 {
        if bits & 1 != 0 {
            // A backward-encoded variable-width number at the end gives the entry's size.
            let end = record.len().saturating_sub(size);
            let mut value = 0usize;
            for &b in &record[end.saturating_sub(4)..end] {
                if b & 0x80 != 0 {
                    value = 0;
                }
                value = (value << 7) | usize::from(b & 0x7F);
            }
            size += value;
        }
        bits >>= 1;
    }
    if flags & 1 != 0 {
        let end = record.len().saturating_sub(size);
        if let Some(&b) = end.checked_sub(1).and_then(|i| record.get(i)) {
            size += usize::from(b & 0x3) + 1;
        }
    }
    size.min(record.len())
}

/// PalmDOC's LZ77 variant.
pub fn palmdoc(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 2);
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        i += 1;
        match c {
            0x01..=0x08 => {
                let end = (i + c as usize).min(data.len());
                out.extend_from_slice(&data[i..end]);
                i = end;
            }
            0x00 | 0x09..=0x7F => out.push(c),
            0x80..=0xBF => {
                let Some(&next) = data.get(i) else { break };
                i += 1;
                let pair = (u16::from(c) << 8) | u16::from(next);
                let distance = usize::from((pair >> 3) & 0x7FF);
                let length = usize::from(pair & 7) + 3;
                if distance == 0 || distance > out.len() {
                    continue;
                }
                let from = out.len() - distance;
                for k in 0..length {
                    out.push(out[from + k]);
                }
            }
            0xC0..=0xFF => {
                out.push(b' ');
                out.push(c ^ 0x80);
            }
        }
    }
    out
}

/// Mobipocket's HUFF/CDIC compression: a Huffman code over a phrase
/// dictionary whose phrases may themselves be compressed.
struct Huffman {
    dict1: Vec<(u32, bool, u32)>,
    min_code: [u64; 33],
    max_code: [u64; 33],
    phrases: Vec<(Vec<u8>, bool)>,
}

impl Huffman {
    fn new(pdb: &Pdb, first: usize, count: usize) -> Result<Self> {
        let bad = || damaged("The Kindle book's compression tables are damaged.");
        let huff = pdb.record(first).ok_or_else(bad)?;
        if huff.get(0..8) != Some(b"HUFF\x00\x00\x00\x18") {
            return Err(bad());
        }
        let (off1, off2) = (u32_at(huff, 8).ok_or_else(bad)? as usize, u32_at(huff, 12).ok_or_else(bad)? as usize);
        let mut dict1 = Vec::with_capacity(256);
        for i in 0..256 {
            let v = u32_at(huff, off1 + i * 4).ok_or_else(bad)?;
            let length = v & 0x1F;
            if length == 0 {
                return Err(bad());
            }
            let max = ((u64::from(v >> 8) + 1) << (32 - length)) - 1;
            dict1.push((length, v & 0x80 != 0, max as u32));
        }
        let mut min_code = [0u64; 33];
        let mut max_code = [0u64; 33];
        for length in 1..=32usize {
            let min = u64::from(u32_at(huff, off2 + (length - 1) * 8).ok_or_else(bad)?);
            let max = u64::from(u32_at(huff, off2 + (length - 1) * 8 + 4).ok_or_else(bad)?);
            min_code[length] = min << (32 - length);
            max_code[length] = ((max + 1) << (32 - length)) - 1;
        }
        let mut phrases = Vec::new();
        for r in first + 1..first + count {
            let cdic = pdb.record(r).ok_or_else(bad)?;
            if cdic.get(0..8) != Some(b"CDIC\x00\x00\x00\x10") {
                return Err(bad());
            }
            let total = u32_at(cdic, 8).ok_or_else(bad)? as usize;
            let bits = u32_at(cdic, 12).ok_or_else(bad)?.min(31);
            let n = (1usize << bits).min(total.saturating_sub(phrases.len()));
            for i in 0..n {
                let offset = usize::from(u16_at(cdic, 16 + i * 2).ok_or_else(bad)?);
                let header = u16_at(cdic, 16 + offset).ok_or_else(bad)?;
                let length = usize::from(header & 0x7FFF);
                let slice = cdic.get(18 + offset..18 + offset + length).ok_or_else(bad)?;
                phrases.push((slice.to_vec(), header & 0x8000 != 0));
            }
        }
        Ok(Self { dict1, min_code, max_code, phrases })
    }

    fn unpack(&mut self, data: &[u8], depth: u32) -> Vec<u8> {
        let mut out = Vec::new();
        if depth > 32 {
            return out;
        }
        let mut padded = data.to_vec();
        padded.extend_from_slice(&[0; 8]);
        let read = |at: usize| u64::from_be_bytes(padded[at..at + 8].try_into().expect("8 bytes"));
        let mut bits_left = data.len() as i64 * 8;
        let mut pos = 0usize;
        let mut x = read(pos);
        let mut n: i64 = 32;
        loop {
            if n <= 0 {
                pos += 4;
                if pos + 8 > padded.len() {
                    break;
                }
                x = read(pos);
                n += 32;
            }
            let code = (x >> n) & 0xFFFF_FFFF;
            let (mut length, term, mut max) = self.dict1[(code >> 24) as usize];
            if !term {
                while length < 32 && code < self.min_code[length as usize] {
                    length += 1;
                }
                max = self.max_code[length as usize] as u32;
            }
            n -= i64::from(length);
            bits_left -= i64::from(length);
            if bits_left < 0 {
                break;
            }
            let index = ((u64::from(max) - code) >> (32 - length)) as usize;
            let Some((phrase, done)) = self.phrases.get(index).cloned() else { break };
            if done {
                out.extend_from_slice(&phrase);
            } else {
                let unpacked = self.unpack(&phrase, depth + 1);
                self.phrases[index] = (unpacked.clone(), true);
                out.extend_from_slice(&unpacked);
            }
        }
        out
    }
}

/// The book's text: its text records decompressed and joined.
fn read_text(pdb: &Pdb, header: &Header) -> Result<Vec<u8>> {
    let mut huffman = match header.compression {
        1 | 2 => None,
        17480 => {
            let first = header
                .absolute(header.huff_record)
                .ok_or_else(|| damaged("The Kindle book's compression tables are missing."))?;
            Some(Huffman::new(pdb, first, header.huff_count as usize)?)
        }
        other => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("The Kindle book uses an unknown compression ({other})."),
            ));
        }
    };
    let mut text = Vec::with_capacity(header.text_length);
    for i in 1..=header.text_records {
        let record =
            pdb.record(header.start + i).ok_or_else(|| damaged("A text record of the Kindle book is missing."))?;
        let record = &record[..record.len() - trailing_size(record, header.extra_flags)];
        match (&mut huffman, header.compression) {
            (Some(h), _) => text.extend(h.unpack(record, 0)),
            (None, 2) => text.extend(palmdoc(record)),
            _ => text.extend_from_slice(record),
        }
    }
    if header.text_length > 0 && text.len() > header.text_length {
        text.truncate(header.text_length);
    }
    Ok(text)
}

// ----------------------------------------------------------------------
// INDX index records

struct IndexEntry {
    label: Vec<u8>,
    tags: HashMap<u8, Vec<u32>>,
}

/// A variable-width number, the high bit marking its last byte.
fn varint(data: &[u8], at: &mut usize) -> Option<u32> {
    let mut value: u32 = 0;
    for _ in 0..5 {
        let b = *data.get(*at)?;
        *at += 1;
        value = (value << 7) | u32::from(b & 0x7F);
        if b & 0x80 != 0 {
            return Some(value);
        }
    }
    None
}

/// Reads an index: its entries, and the strings (CNCX) they point to, by offset.
fn read_index(pdb: &Pdb, record: usize, utf8: bool) -> Result<(Vec<IndexEntry>, HashMap<u32, String>)> {
    let bad = || damaged("An index of the Kindle book is damaged.");
    let primary = pdb.record(record).ok_or_else(bad)?;
    if primary.get(0..4) != Some(b"INDX") {
        return Err(bad());
    }
    let header_length = u32_at(primary, 4).ok_or_else(bad)? as usize;
    let index_records = u32_at(primary, 24).ok_or_else(bad)? as usize;
    let cncx_records = u32_at(primary, 52).ok_or_else(bad)? as usize;
    // TAGX: the tags each entry may carry.
    let tagx = primary.get(header_length..).ok_or_else(bad)?;
    if tagx.get(0..4) != Some(b"TAGX") {
        return Err(bad());
    }
    let tagx_length = u32_at(tagx, 4).ok_or_else(bad)? as usize;
    let control_bytes = u32_at(tagx, 8).ok_or_else(bad)? as usize;
    let mut table = Vec::new();
    let mut at = 12;
    while at + 4 <= tagx_length.min(tagx.len()) {
        table.push((tagx[at], tagx[at + 1], tagx[at + 2], tagx[at + 3]));
        at += 4;
    }

    let mut entries = Vec::new();
    for r in record + 1..=record + index_records {
        let data = pdb.record(r).ok_or_else(bad)?;
        if data.get(0..4) != Some(b"INDX") {
            return Err(bad());
        }
        let idxt = u32_at(data, 20).ok_or_else(bad)? as usize;
        let count = u32_at(data, 24).ok_or_else(bad)? as usize;
        // ORDT tables map label bytes to UTF-16 for non-Latin labels.
        let ordt = ordt_table(data);
        let mut positions = Vec::with_capacity(count + 1);
        for j in 0..count {
            positions.push(usize::from(u16_at(data, idxt + 4 + j * 2).ok_or_else(bad)?));
        }
        positions.push(idxt);
        for j in 0..count {
            let (start, end) = (positions[j], positions[j + 1]);
            let length = usize::from(*data.get(start).ok_or_else(bad)?);
            let raw = data.get(start + 1..start + 1 + length).ok_or_else(bad)?;
            let label = match &ordt {
                Some(map) => {
                    let units: Vec<u16> =
                        raw.iter().map(|&b| map.get(usize::from(b)).copied().unwrap_or(u16::from(b))).collect();
                    String::from_utf16_lossy(&units).into_bytes()
                }
                None => raw.to_vec(),
            };
            let tags = tag_map(data, start + 1 + length, end, control_bytes, &table).ok_or_else(bad)?;
            entries.push(IndexEntry { label, tags });
        }
    }

    let mut strings = HashMap::new();
    for i in 0..cncx_records {
        let data = pdb.record(record + 1 + index_records + i).ok_or_else(bad)?;
        let mut at = 0;
        while at < data.len() {
            let offset = at as u32 + (i as u32) * 0x10000;
            let Some(length) = varint(data, &mut at) else { break };
            if length == 0 && at >= data.len() {
                break;
            }
            let Some(bytes) = data.get(at..at + length as usize) else { break };
            at += length as usize;
            strings.insert(offset, text(bytes, utf8));
        }
    }
    Ok((entries, strings))
}

fn ordt_table(data: &[u8]) -> Option<Vec<u16>> {
    let (count, entries, _, offset) =
        (u32_at(data, 0xA4)?, u32_at(data, 0xA8)?, u32_at(data, 0xAC)?, u32_at(data, 0xB0)? as usize);
    if count == 0 || entries == 0 || data.get(offset..offset + 4) != Some(b"ORDT") {
        return None;
    }
    (0..entries as usize).map(|i| u16_at(data, offset + 4 + i * 2)).collect()
}

fn tag_map(
    data: &[u8],
    start: usize,
    end: usize,
    control_bytes: usize,
    table: &[(u8, u8, u8, u8)],
) -> Option<HashMap<u8, Vec<u32>>> {
    let mut found: Vec<(u8, Option<u32>, Option<u32>, u8)> = Vec::new();
    let mut control_index = 0;
    let mut at = start + control_bytes;
    for &(tag, per_entry, mask, end_flag) in table {
        if end_flag == 1 {
            control_index += 1;
            continue;
        }
        let control = *data.get(start + control_index)?;
        let mut value = control & mask;
        if value == 0 {
            continue;
        }
        if value == mask {
            if mask.count_ones() > 1 {
                // The number of bytes of values follows, as a variable-width number.
                let bytes = varint(data, &mut at)?;
                found.push((tag, None, Some(bytes), per_entry));
            } else {
                found.push((tag, Some(1), None, per_entry));
            }
        } else {
            let mut m = mask;
            while m & 1 == 0 {
                m >>= 1;
                value >>= 1;
            }
            found.push((tag, Some(u32::from(value)), None, per_entry));
        }
    }
    let mut tags = HashMap::new();
    for (tag, count, bytes, per_entry) in found {
        let mut values = Vec::new();
        if let Some(count) = count {
            for _ in 0..count * u32::from(per_entry) {
                values.push(varint(data, &mut at)?);
            }
        } else if let Some(bytes) = bytes {
            let stop = at + bytes as usize;
            while at < stop && at < end {
                values.push(varint(data, &mut at)?);
            }
        }
        tags.insert(tag, values);
    }
    Some(tags)
}

// ----------------------------------------------------------------------
// Resources: images and fonts

/// Resource number (from 1, as `kindle:embed` and `recindex` count) to its
/// path in the book, for every image and font from the first resource on.
fn add_resources(pdb: &Pdb, first: usize, book: &mut MemoryBook) -> BTreeMap<usize, String> {
    let mut paths = BTreeMap::new();
    for (n, record) in (first..pdb.count()).enumerate() {
        let Some(data) = pdb.record(record) else { break };
        if data.starts_with(b"EOF") || data == b"\xE9\x8E\x0D\x0A" {
            break;
        }
        let number = n + 1;
        let (extension, media_type, bytes) = match data {
            [0xFF, 0xD8, ..] => ("jpg", "image/jpeg", data.to_vec()),
            [0x89, b'P', b'N', b'G', ..] => ("png", "image/png", data.to_vec()),
            [b'G', b'I', b'F', b'8', ..] => ("gif", "image/gif", data.to_vec()),
            [b'B', b'M', ..] => ("bmp", "image/bmp", data.to_vec()),
            [b'F', b'O', b'N', b'T', ..] => match font(data) {
                Some(font) if font.starts_with(b"OTTO") => ("otf", "font/otf", font),
                Some(font) => ("ttf", "font/ttf", font),
                None => continue,
            },
            _ => continue,
        };
        let path = format!("resources/{number:05}.{extension}");
        book.add(&path, media_type, bytes);
        paths.insert(number, path);
    }
    paths
}

/// A KF8 font record: zlib-compressed and sometimes XOR-obfuscated.
fn font(data: &[u8]) -> Option<Vec<u8>> {
    let (size, flags, offset) = (u32_at(data, 4)? as usize, u32_at(data, 8)?, u32_at(data, 12)? as usize);
    let (key_length, key_offset) = (u32_at(data, 16)? as usize, u32_at(data, 20)? as usize);
    let mut bytes = data.get(offset..)?.to_vec();
    if flags & 2 != 0 && key_length > 0 {
        let key = data.get(key_offset..key_offset + key_length)?;
        for (i, b) in bytes.iter_mut().take(1040).enumerate() {
            *b ^= key[i % key_length];
        }
    }
    if flags & 1 != 0 {
        let mut out = Vec::with_capacity(size.min(64 * 1024 * 1024));
        flate2::read::ZlibDecoder::new(bytes.as_slice()).take(64 * 1024 * 1024).read_to_end(&mut out).ok()?;
        bytes = out;
    }
    Some(bytes)
}

// ----------------------------------------------------------------------
// Loading

pub fn load(path: &Path) -> Result<Loaded> {
    let length = std::fs::metadata(path).map_err(|e| Error::io("The book could not be opened", &e))?.len();
    if length > MAX_FILE {
        return Err(Error::new(ErrorKind::Unsupported, "Kindle books larger than 512 MB cannot be opened."));
    }
    let data = std::fs::read(path).map_err(|e| Error::io("The book could not be opened", &e))?;
    if data.starts_with(b"TPZ") {
        return Err(Drm::Kindle.error());
    }
    let kind = data.get(60..68).unwrap_or_default().to_vec();
    let pdb = Pdb::parse(data)?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();

    if kind == b"TEXtREAd" {
        // PalmDOC: plain text in PalmDOC compression.
        let header = Header::parse(&pdb, 0)?;
        if header.encryption != 0 {
            return Err(Drm::Kindle.error());
        }
        let text = decode(&read_text(&pdb, &header)?, Some("windows-1252"));
        let title = pdb.data.get(0..32).map(text_until_nul).filter(|t| !t.is_empty()).unwrap_or(stem);
        return Ok(super::plain::from_text(&title, "", "", &text));
    }
    if kind != b"BOOKMOBI" {
        return Err(damaged("The file is not a Kindle (MOBI) book."));
    }
    let first = Header::parse(&pdb, 0)?;
    if first.encryption != 0 {
        return Err(Drm::Kindle.error());
    }
    let title = first
        .exth
        .text(503, first.utf8)
        .or_else(|| Some(first.full_name.trim().to_owned()).filter(|t| !t.is_empty()))
        .unwrap_or(stem);
    let authors: Vec<String> =
        first.exth.all(100).map(|a| text(a, first.utf8).trim().to_owned()).filter(|a| !a.is_empty()).collect();
    let language = first.exth.text(524, first.utf8).unwrap_or_default();

    // A joint file names the record where its KF8 part starts.
    let boundary = first.exth.number(121).filter(|&b| b != NONE && (b as usize) < pdb.count());
    let kf8 = if first.version >= 8 {
        Some(Header::parse(&pdb, 0)?)
    } else if let Some(b) = boundary {
        Some(Header::parse(&pdb, b as usize)?)
    } else {
        None
    };
    // Resources are shared: counted from the first header's first resource,
    // or from a standalone KF8 file's own.
    let resource_start = (first.first_resource != NONE).then_some(first.first_resource as usize);
    let mut book = MemoryBook::new(None);
    let resources = resource_start.map(|r| add_resources(&pdb, r, &mut book)).unwrap_or_default();

    let (spine, toc) = match kf8.filter(|h| h.skeleton_index != NONE && h.fragment_index != NONE) {
        Some(header) => kf8_book(&pdb, &header, &resources, &mut book)?,
        None => {
            let cover =
                first.exth.number(201).filter(|&c| c != NONE).and_then(|c| resources.get(&(c as usize + 1)).cloned());
            mobi7_book(&pdb, &first, &resources, cover.as_deref(), &title, &mut book)?
        }
    };
    Ok(Loaded {
        title,
        authors: authors.join(", "),
        language,
        right_to_left: false,
        pages: Vec::new(),
        spine,
        toc,
        content: Content::Reflowable(Arc::new(book)),
    })
}

fn text_until_nul(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    decode(&bytes[..end], Some("windows-1252")).trim().to_owned()
}

/// Base 32 as Kindle links write it: 0–9 then A–V.
fn base32(text: &[u8]) -> Option<usize> {
    let mut value = 0usize;
    for &c in text {
        let digit = match c {
            b'0'..=b'9' => c - b'0',
            b'A'..=b'V' => c - b'A' + 10,
            b'a'..=b'v' => c - b'a' + 10,
            _ => return None,
        };
        value = value.checked_mul(32)?.checked_add(usize::from(digit))?;
    }
    Some(value)
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

fn rfind(haystack: &[u8], needle: &[u8], before: usize) -> Option<usize> {
    haystack.get(..before.min(haystack.len()))?.windows(needle.len()).rposition(|w| w == needle)
}

// ---------------------------------------------------------------------- KF8

struct Part {
    /// Where the part starts and ends in the text, as insert positions count.
    start: usize,
    end: usize,
    text: Vec<u8>,
}

struct Fragment {
    insert: usize,
}

fn kf8_book(
    pdb: &Pdb,
    header: &Header,
    resources: &BTreeMap<usize, String>,
    book: &mut MemoryBook,
) -> Result<(Vec<SpineItem>, Vec<TocEntry>)> {
    let bad = |what: &str| damaged(format!("The KF8 book's {what} is damaged."));
    let raw = read_text(pdb, header)?;

    // Flows: 0 is the XHTML; the others are stylesheets and SVG.
    let mut flows: Vec<(usize, usize)> = Vec::new();
    if let Some(fdst) = header.absolute(header.fdst_index).and_then(|r| pdb.record(r))
        && fdst.get(0..4) == Some(b"FDST")
    {
        let count = u32_at(fdst, 8).unwrap_or(0) as usize;
        for i in 0..count.min(4096) {
            let (Some(s), Some(e)) = (u32_at(fdst, 12 + i * 8), u32_at(fdst, 16 + i * 8)) else { break };
            flows.push((s as usize, (e as usize).min(raw.len())));
        }
    }
    if flows.is_empty() {
        flows.push((0, raw.len()));
    }

    let (skeletons, _) = read_index(pdb, header.absolute(header.skeleton_index).ok_or_else(|| bad("skeleton"))?, true)?;
    let (fragment_entries, selectors) =
        read_index(pdb, header.absolute(header.fragment_index).ok_or_else(|| bad("fragment table"))?, true)?;
    let fragments: Vec<(Fragment, String, usize)> = fragment_entries
        .iter()
        .map(|e| {
            let insert = std::str::from_utf8(&e.label).ok().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
            let selector =
                e.tags.get(&2).and_then(|v| v.first()).and_then(|o| selectors.get(o)).cloned().unwrap_or_default();
            let length = e.tags.get(&6).and_then(|v| v.get(1)).copied().unwrap_or(0) as usize;
            (Fragment { insert }, selector, length)
        })
        .collect();

    // Assemble each skeleton with its fragments.
    let mut parts = Vec::new();
    let mut next_fragment = 0;
    for skeleton in &skeletons {
        let count = skeleton.tags.get(&1).and_then(|v| v.first()).copied().unwrap_or(0) as usize;
        let (position, length) = match skeleton.tags.get(&6).map(Vec::as_slice) {
            Some([p, l, ..]) => (*p as usize, *l as usize),
            _ => return Err(bad("skeleton")),
        };
        let mut text = raw.get(position..position + length).ok_or_else(|| bad("skeleton"))?.to_vec();
        let mut base = position + length;
        for _ in 0..count {
            let Some((fragment, selector, length)) = fragments.get(next_fragment) else { break };
            next_fragment += 1;
            let slice = raw.get(base..base + length).ok_or_else(|| bad("fragment"))?;
            let mut at = fragment.insert.saturating_sub(position).min(text.len());
            // A badly made file can point inside a tag; insert after the tag the selector names.
            let inside_tag = rfind(&text, b"<", at).zip(rfind(&text, b">", at)).is_some_and(|(lt, gt)| lt > gt)
                || (rfind(&text, b"<", at).is_some() && rfind(&text, b">", at).is_none());
            if inside_tag && let Some(aid) = selector.split('\'').nth(1) {
                let needle = format!("aid=\"{aid}\"");
                if let Some(attr) = find(&text, needle.as_bytes(), 0)
                    && let Some(close) = find(&text, b">", attr)
                {
                    at = close + 1;
                }
            }
            text.splice(at..at, slice.iter().copied());
            base += length;
        }
        parts.push(Part { start: position, end: base, text });
    }
    if parts.is_empty() {
        return Err(bad("skeleton"));
    }

    // Where a kindle:pos link or Contents entry points: (part, element id).
    let locate = |position: usize| -> Option<(usize, String)> {
        let index = parts
            .iter()
            .position(|p| position >= p.start && position < p.end)
            .or_else(|| parts.iter().rposition(|p| p.start <= position))?;
        let part = &parts[index];
        Some((index, anchor_before(&part.text, position.saturating_sub(part.start))))
    };
    let fid = |fragment: usize, offset: usize| fragments.get(fragment).and_then(|f| locate(f.0.insert + offset));

    let part_name = |i: usize| format!("part{i:04}.xhtml");
    let flow_name = |i: usize, svg: bool| format!("flows/{i:04}.{}", if svg { "svg" } else { "css" });

    // Stylesheets and SVG flows.
    for (i, &(s, e)) in flows.iter().enumerate().skip(1) {
        let Some(content) = raw.get(s..e) else { continue };
        let svg = content.starts_with(b"<svg") || content.starts_with(b"<?xml");
        let rewritten = rewrite_kindle_links(content, resources, &|_, _| None, &flow_name, "../");
        book.add(&flow_name(i, svg), if svg { "image/svg+xml" } else { "text/css" }, rewritten);
    }

    let mut spine = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let resolve = |f: usize, o: usize| {
            fid(f, o).map(|(p, id)| if id.is_empty() { part_name(p) } else { format!("{}#{id}", part_name(p)) })
        };
        let mut text = rewrite_kindle_links(&part.text, resources, &resolve, &flow_name, "");
        text = add_aid_ids(&strip_srcset(&text));
        let path = part_name(i);
        let size = text.len().max(1) as u64;
        book.add(&path, "application/xhtml+xml", text);
        spine.push(SpineItem { path, size });
    }

    // Contents from the NCX index.
    let mut toc = Vec::new();
    if let Some(record) = header.absolute(header.ncx_index)
        && let Ok((entries, labels)) = read_index(pdb, record, true)
    {
        for entry in entries {
            let title =
                entry.tags.get(&3).and_then(|v| v.first()).and_then(|o| labels.get(o)).cloned().unwrap_or_default();
            let depth = entry.tags.get(&4).and_then(|v| v.first()).copied().unwrap_or(0);
            let target = match entry.tags.get(&6).map(Vec::as_slice) {
                Some([f, o, ..]) => fid(*f as usize, *o as usize),
                _ => entry.tags.get(&1).and_then(|v| v.first()).and_then(|p| locate(*p as usize)),
            };
            if !title.trim().is_empty() {
                toc.push(TocEntry {
                    title: title.trim().to_owned(),
                    depth: depth.min(16),
                    target: target.map(|(p, id)| (p as u32, id)),
                });
            }
        }
    }
    Ok((spine, toc))
}

/// The id of the nearest element at or before `offset` that has one
/// (`id`, `name`, or a Kindle `aid`, which gets an id below), or "" for the
/// start of the part.
fn anchor_before(text: &[u8], offset: usize) -> String {
    let mut offset = offset.min(text.len());
    // A position inside a tag counts from the end of that tag.
    if let Some(gt) = find(text, b">", offset)
        && find(text, b"<", offset).is_none_or(|lt| gt < lt)
    {
        offset = gt + 1;
    }
    let mut end = offset;
    while let Some(lt) = rfind(text, b"<", end) {
        let close = find(text, b">", lt).unwrap_or(text.len()).min(text.len());
        let tag = &text[lt..close];
        if tag.starts_with(b"<body") {
            return String::new();
        }
        if !tag.starts_with(b"<meta") && !tag.starts_with(b"</") {
            for name in [&b" id"[..], b" name", b" aid"] {
                if let Some(value) = attribute_value(tag, name) {
                    return if name == b" aid" { format!("aid-{value}") } else { value };
                }
            }
        }
        if lt == 0 {
            break;
        }
        end = lt;
    }
    String::new()
}

fn attribute_value(tag: &[u8], name: &[u8]) -> Option<String> {
    let mut from = 0;
    while let Some(at) = find(tag, name, from) {
        let mut i = at + name.len();
        while tag.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if tag.get(i) == Some(&b'=') {
            i += 1;
            while tag.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            let quote = *tag.get(i)?;
            if quote == b'"' || quote == b'\'' {
                let end = find(tag, &[quote], i + 1)?;
                return Some(String::from_utf8_lossy(&tag[i + 1..end]).into_owned());
            }
        }
        from = at + name.len();
    }
    None
}

/// Rewrites `kindle:embed`, `kindle:flow` and `kindle:pos:fid` links to the
/// book's own paths. `prefix` leads from the document to the book's root.
fn rewrite_kindle_links(
    text: &[u8],
    resources: &BTreeMap<usize, String>,
    position: &dyn Fn(usize, usize) -> Option<String>,
    flow: &dyn Fn(usize, bool) -> String,
    prefix: &str,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while let Some(at) = find(text, b"kindle:", i) {
        out.extend_from_slice(&text[i..at]);
        let rest = &text[at..];
        let token_end =
            rest.iter().position(|&c| matches!(c, b'"' | b'\'' | b')' | b' ' | b'>' | b'\n')).unwrap_or(rest.len());
        let token = &rest[..token_end];
        let replacement = if let Some(n) = token.strip_prefix(b"kindle:embed:") {
            let digits: Vec<u8> = n.iter().take_while(|c| c.is_ascii_alphanumeric()).copied().collect();
            base32(&digits).and_then(|n| resources.get(&n)).map(|p| format!("{prefix}{p}"))
        } else if let Some(n) = token.strip_prefix(b"kindle:flow:") {
            let digits: Vec<u8> = n.iter().take_while(|c| c.is_ascii_alphanumeric()).copied().collect();
            let svg = find(token, b"svg", 0).is_some();
            base32(&digits).map(|n| format!("{prefix}{}", flow(n, svg)))
        } else if let Some(n) = token.strip_prefix(b"kindle:pos:fid:") {
            let mut fields = n.split(|&c| c == b':');
            match (fields.next(), fields.next(), fields.next()) {
                (Some(f), Some(b"off"), Some(o)) => {
                    let o: Vec<u8> = o.iter().take_while(|c| c.is_ascii_alphanumeric()).copied().collect();
                    base32(f).zip(base32(&o)).and_then(|(f, o)| position(f, o))
                }
                _ => None,
            }
        } else {
            None
        };
        match replacement {
            Some(r) => out.extend_from_slice(r.as_bytes()),
            None => out.extend_from_slice(token),
        }
        i = at + token_end;
    }
    out.extend_from_slice(&text[i..]);
    out
}

/// Removes `srcset` attributes. Kindle readers ignore them, and converted
/// books keep them pointing at the publisher's original files, which a
/// browser on a high-density display would try first and not find.
fn strip_srcset(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while let Some(at) = find(text, b" srcset=", i) {
        out.extend_from_slice(&text[i..at]);
        let value = at + b" srcset=".len();
        let end = match text.get(value) {
            Some(&q @ (b'"' | b'\'')) => find(text, &[q], value + 1).map_or(text.len(), |e| e + 1),
            _ => text[value..]
                .iter()
                .position(|c| c.is_ascii_whitespace() || *c == b'>')
                .map_or(text.len(), |e| value + e),
        };
        i = end;
    }
    out.extend_from_slice(&text[i..]);
    out
}

/// Gives every element with a Kindle `aid` and no id the id "aid-…", so
/// links resolved to an aid have somewhere to land.
fn add_aid_ids(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + text.len() / 16);
    let mut i = 0;
    while let Some(lt) = find(text, b"<", i) {
        let close = find(text, b">", lt).unwrap_or(text.len());
        let tag = &text[lt..close];
        out.extend_from_slice(&text[i..lt]);
        if attribute_value(tag, b" id").is_none()
            && let Some(aid) = attribute_value(tag, b" aid")
            && let Some(space) = tag.iter().position(u8::is_ascii_whitespace)
        {
            out.extend_from_slice(&tag[..space]);
            out.extend_from_slice(format!(" id=\"aid-{}\"", escape(&aid)).as_bytes());
            out.extend_from_slice(&tag[space..]);
        } else {
            out.extend_from_slice(tag);
        }
        i = close;
    }
    out.extend_from_slice(&text[i..]);
    out
}

// ---------------------------------------------------------------- MOBI 7

fn mobi7_book(
    pdb: &Pdb,
    header: &Header,
    resources: &BTreeMap<usize, String>,
    cover: Option<&str>,
    title: &str,
    book: &mut MemoryBook,
) -> Result<(Vec<SpineItem>, Vec<TocEntry>)> {
    let mut raw = read_text(pdb, header)?;

    // Contents: the NCX index if there is one (positions are byte offsets).
    let mut ncx: Vec<(String, u32, usize)> = Vec::new();
    if let Some(record) = header.absolute(header.ncx_index)
        && let Ok((entries, labels)) = read_index(pdb, record, header.utf8)
    {
        for entry in entries {
            let title =
                entry.tags.get(&3).and_then(|v| v.first()).and_then(|o| labels.get(o)).cloned().unwrap_or_default();
            let depth = entry.tags.get(&4).and_then(|v| v.first()).copied().unwrap_or(0);
            if let Some(&position) = entry.tags.get(&1).and_then(|v| v.first())
                && !title.trim().is_empty()
            {
                ncx.push((title.trim().to_owned(), depth.min(16), position as usize));
            }
        }
    }

    // Every position something links to gets an anchor.
    let mut targets: Vec<usize> = filepos_values(&raw).into_iter().chain(ncx.iter().map(|e| e.2)).collect();
    targets.sort_unstable();
    targets.dedup();
    for &position in targets.iter().rev() {
        let mut at = position.min(raw.len());
        // Never inside a tag.
        if let Some(lt) = rfind(&raw, b"<", at)
            && rfind(&raw, b">", at).is_none_or(|gt| gt < lt)
        {
            at = lt;
        }
        raw.splice(at..at, format!("<a id=\"filepos{position}\"></a>").into_bytes());
    }

    // The guide (in the head) names the table of contents.
    let toc_position = find(&raw, b"type=\"toc\"", 0).and_then(|at| {
        let close = find(&raw, b">", at)?;
        let start = rfind(&raw, b"<", at)?;
        filepos_values(&raw[start..close]).first().copied()
    });

    // Drop the head and body tags; each document gets its own.
    let body = match find_ci(&raw, b"<body", 0) {
        Some(at) => find(&raw, b">", at).map_or(at, |close| close + 1),
        None => 0,
    };
    let end = find_ci(&raw, b"</body", body).unwrap_or(raw.len());
    let content = &raw[body..end];

    // Documents split at page breaks.
    let mut pieces: Vec<&[u8]> = Vec::new();
    let mut from = 0;
    while let Some(at) = find_ci(content, b"<mbp:pagebreak", from) {
        let close = find(content, b">", at).map_or(content.len(), |c| c + 1);
        if at > from {
            pieces.push(&content[from..at]);
        }
        from = close;
    }
    if from < content.len() {
        pieces.push(&content[from..]);
    }
    if pieces.is_empty() {
        pieces.push(b"");
    }
    let name = |i: usize| format!("{i:04}.html");
    let mut homes: HashMap<usize, usize> = HashMap::new();
    for (i, piece) in pieces.iter().enumerate() {
        let mut at = 0;
        while let Some(found) = find(piece, b"id=\"filepos", at) {
            let digits: String =
                piece[found + 11..].iter().take_while(|c| c.is_ascii_digit()).map(|&c| c as char).collect();
            if let Ok(n) = digits.parse() {
                homes.entry(n).or_insert(i);
            }
            at = found + 11;
        }
    }

    let mut spine = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        let mut html = rewrite_mobi7(piece, &homes, resources, &name);
        if i == 0
            && let Some(cover) = cover
        {
            html = format!("<div style=\"text-align:center\"><img src=\"{}\" alt=\"\"/></div>\n{html}", escape(cover));
        }
        let text = if header.utf8 { String::from_utf8_lossy(html.as_bytes()).into_owned() } else { html };
        let document = format!(
            "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{}</title>\
             <link rel=\"stylesheet\" href=\"{STYLESHEET_PATH}\"></head>\n<body>\n{text}\n</body></html>\n",
            escape(title)
        );
        let path = name(i);
        let size = document.len() as u64;
        book.add(&path, "text/html", document.into_bytes());
        spine.push(SpineItem { path, size });
    }

    let target = |position: usize| homes.get(&position).map(|&doc| (doc as u32, format!("filepos{position}")));
    let mut toc: Vec<TocEntry> = ncx
        .iter()
        .map(|(title, depth, position)| TocEntry { title: title.clone(), depth: *depth, target: target(*position) })
        .collect();
    if toc.is_empty()
        && let Some(position) = toc_position
        && let Some(&doc) = homes.get(&position)
    {
        // No NCX: the links on the book's own contents page.
        let page = pieces[doc];
        let start = find(page, format!("id=\"filepos{position}\"").as_bytes(), 0).unwrap_or(0);
        let mut at = start;
        while let Some(link) = find_ci(page, b"<a ", at) {
            let close = find(page, b">", link).unwrap_or(page.len());
            let end = find_ci(page, b"</a>", close).unwrap_or(page.len());
            let label = strip_tags(&page[close.saturating_add(1).min(end)..end], header.utf8);
            if let Some(&position) = filepos_values(&page[link..close]).first()
                && !label.is_empty()
            {
                toc.push(TocEntry { title: label, depth: 0, target: target(position) });
            }
            at = end;
            if toc.len() >= 2000 {
                break;
            }
        }
    }
    Ok((spine, toc))
}

fn find_ci(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack.get(from..)?.windows(needle.len()).position(|w| w.eq_ignore_ascii_case(needle)).map(|p| p + from)
}

/// Every `filepos=NNN` value in the bytes.
fn filepos_values(text: &[u8]) -> Vec<usize> {
    let mut values = Vec::new();
    let mut at = 0;
    while let Some(found) = find_ci(text, b"filepos=", at) {
        let digits: String = text[found + 8..]
            .iter()
            .skip_while(|c| **c == b'"' || **c == b'\'')
            .take_while(|c| c.is_ascii_digit())
            .map(|&c| c as char)
            .collect();
        if let Ok(n) = digits.parse() {
            values.push(n);
        }
        at = found + 8;
    }
    values
}

fn strip_tags(html: &[u8], utf8: bool) -> String {
    let mut out = Vec::new();
    let mut in_tag = false;
    for &c in html {
        match c {
            b'<' => in_tag = true,
            b'>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    crate::text::collapse_whitespace(&text(&out, utf8))
}

/// Rewrites a legacy MOBI document: `filepos` links to anchors in the
/// document that holds them, `recindex` images to the book's resources.
fn rewrite_mobi7(
    piece: &[u8],
    homes: &HashMap<usize, usize>,
    resources: &BTreeMap<usize, String>,
    name: &dyn Fn(usize) -> String,
) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(piece.len() + 256);
    let mut i = 0;
    while i < piece.len() {
        let rest = &piece[i..];
        let attribute = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"filepos=") {
            Some((8, true))
        } else if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case(b"recindex=") {
            Some((9, false))
        } else {
            None
        };
        if let Some((length, is_link)) = attribute {
            let mut j = length;
            let quoted = rest.get(j).is_some_and(|c| *c == b'"' || *c == b'\'');
            if quoted {
                j += 1;
            }
            let digits: String = rest[j..].iter().take_while(|c| c.is_ascii_digit()).map(|&c| c as char).collect();
            j += digits.len();
            if quoted && rest.get(j).is_some_and(|c| *c == b'"' || *c == b'\'') {
                j += 1;
            }
            let replacement = digits.parse::<usize>().ok().and_then(|n| {
                if is_link {
                    homes.get(&n).map(|doc| format!("href=\"{}#filepos{n}\"", name(*doc)))
                } else {
                    resources.get(&n).map(|p| format!("src=\"{p}\""))
                }
            });
            if let Some(r) = replacement {
                out.extend_from_slice(r.as_bytes());
                i += j;
                continue;
            }
        }
        out.push(piece[i]);
        i += 1;
    }
    // Legacy MOBI text is Windows-1252 unless marked UTF-8; the caller decodes.
    match std::str::from_utf8(&out) {
        Ok(s) => s.to_owned(),
        Err(_) => decode(&out, Some("windows-1252")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palmdoc_decompresses() {
        // "abc" + a 3-byte copy from 3 back + " x" as a space pair.
        let mut data = b"abc".to_vec();
        // Distance 3 in the high bits, length 3 (stored as 0) in the low three.
        let pair: u16 = 3 << 3;
        data.extend_from_slice(&[0x80 | (pair >> 8) as u8, pair as u8]);
        data.push(b'x' ^ 0x80);
        data.extend_from_slice(&[0x02, 0xC1, 0x02]);
        assert_eq!(palmdoc(&data), b"abcabc x\xC1\x02");
    }

    #[test]
    fn reads_trailing_entries_and_varints() {
        // A trailing entry of 3 bytes (size byte 0x83), and a multibyte byte (2 bytes).
        let record = [b'h', b'i', 0, 0x01, 0xAA, 0xBB, 0x83];
        assert_eq!(trailing_size(&record, 0b10), 3);
        assert_eq!(trailing_size(&[b'h', b'i', 0x55, 0x01], 0b1), 2);
        let mut at = 0;
        assert_eq!(varint(&[0x01, 0x82], &mut at), Some(130));
        assert_eq!(base32(b"0001"), Some(1));
        assert_eq!(base32(b"000V"), Some(31));
        assert_eq!(base32(b"0010"), Some(32));
    }

    #[test]
    fn finds_anchors_and_rewrites_kindle_links() {
        let text = b"<body><p id=\"a1\">One</p><p aid=\"9\">Two <b>three</b></p></body>";
        assert_eq!(anchor_before(text, 20), "a1");
        assert_eq!(anchor_before(text, 45), "aid-9");
        assert_eq!(anchor_before(text, 3), "");
        let stripped = strip_srcset(b"<img src=\"a.png\" srcset=\"../x-2x.png 2x, ../x.png 1x\"/>");
        assert_eq!(stripped, b"<img src=\"a.png\"/>");
        let with_ids = String::from_utf8(add_aid_ids(text)).unwrap();
        assert!(with_ids.contains("<p id=\"aid-9\" aid=\"9\">"), "{with_ids}");

        let mut resources = BTreeMap::new();
        resources.insert(1, "resources/00001.jpg".to_owned());
        let css = b"<link href=\"kindle:flow:0001?mime=text/css\"/><img src=\"kindle:embed:0001?mime=image/jpeg\"/><a href=\"kindle:pos:fid:0002:off:000000000A\">x</a>";
        let out = rewrite_kindle_links(
            css,
            &resources,
            &|f, o| Some(format!("p.xhtml#{f}-{o}")),
            &|n, svg| format!("flows/{n}.{}", if svg { "svg" } else { "css" }),
            "",
        );
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("href=\"flows/1.css?mime=text/css\"") || out.contains("href=\"flows/1.css\""), "{out}");
        assert!(out.contains("src=\"resources/00001.jpg"), "{out}");
        assert!(out.contains("href=\"p.xhtml#2-10\""), "{out}");
    }

    #[test]
    fn reads_a_legacy_mobi_book() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.mobi");
        crate::fixtures::write_mobi(&path, false).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!((loaded.title.as_str(), loaded.authors.as_str()), ("A Mobi Sample", "Ada Writer"));
        assert_eq!(loaded.spine.len(), 3);
        let toc: Vec<(&str, Option<(u32, String)>)> =
            loaded.toc.iter().map(|e| (e.title.as_str(), e.target.clone())).collect();
        assert_eq!(toc[0].0, "Chapter One");
        assert_eq!(toc[1].0, "Chapter Two");
        assert_eq!(toc[1].1.as_ref().unwrap().0, 2);
        let Content::Reflowable(book) = &loaded.content else { panic!() };
        let first = String::from_utf8(book.read(&loaded.spine[0].path).unwrap().1).unwrap();
        assert!(first.contains("href=\"0002.html#filepos"), "{first}");
        let second = String::from_utf8(book.read(&loaded.spine[1].path).unwrap().1).unwrap();
        assert!(second.contains("src=\"resources/00001.png\"") && second.contains("café"), "{second}");
        assert_eq!(book.read("resources/00001.png").unwrap().0, "image/png");
    }

    #[test]
    fn refuses_kindle_drm() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drm.azw");
        crate::fixtures::write_mobi(&path, true).unwrap();
        let error = load(&path).err().unwrap();
        assert_eq!((error.kind, error.drm), (ErrorKind::Drm, Some(Drm::Kindle)));
    }
}

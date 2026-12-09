//! Small generated books for tests and for trying the app (`folio fixtures <folder>`).
//! Their text is written for Folio and is in the public domain.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpubStyle {
    /// EPUB 3 with a navigation document.
    Epub3,
    /// EPUB 2 with an NCX table of contents.
    Epub2,
    /// Adobe DRM (rights.xml and encrypted content).
    Drm,
    /// Readium LCP.
    Lcp,
    /// Apple FairPlay.
    Apple,
    /// Encrypted content with no known scheme.
    OtherDrm,
    /// Fonts obfuscated, which is not DRM.
    ObfuscatedFonts,
}

const SENTENCES: [&str; 8] = [
    "The lamp on the desk threw a narrow circle of light across the open pages.",
    "Outside, the rain had settled into the steady rhythm that lasts all night.",
    "She turned the page and found a pressed leaf, brown and brittle, marking a passage she did not remember reading.",
    "Every book on the shelf had been read at least twice, and some of them many more times than that.",
    "The clock in the hall struck the hour, and nobody in the house looked up.",
    "There is a particular quiet that belongs to rooms full of books.",
    "He wrote the date in the margin, as he always did, and kept reading.",
    "By morning the river had risen to the second step of the boathouse.",
];

fn paragraphs(seed: usize, count: usize) -> String {
    let mut text = String::new();
    for p in 0..count {
        text.push_str("<p>");
        for s in 0..4 + (seed + p) % 4 {
            text.push_str(SENTENCES[(seed * 3 + p * 5 + s) % SENTENCES.len()]);
            text.push(' ');
        }
        text.push_str("</p>\n");
    }
    text
}

fn xhtml(title: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en" lang="en">
<head><title>{title}</title><link rel="stylesheet" type="text/css" href="../styles/book.css"/></head>
<body>
{body}
</body>
</html>
"#
    )
}

const FIGURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="240" viewBox="0 0 400 240">
<rect x="0" y="0" width="400" height="240" fill="#d8cfc0"/>
<rect x="40" y="60" width="60" height="140" fill="#7a5c3e"/>
<rect x="110" y="40" width="50" height="160" fill="#3e5c7a"/>
<rect x="170" y="80" width="70" height="120" fill="#5c7a3e"/>
<rect x="250" y="50" width="45" height="150" fill="#7a3e5c"/>
<rect x="20" y="200" width="360" height="12" fill="#4a4036"/>
</svg>
"##;

pub fn write_epub(path: &Path, style: EpubStyle) -> std::io::Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let add = |zip: &mut ZipWriter<File>, name: &str, content: &str| -> std::io::Result<()> {
        zip.start_file(name, deflated)?;
        zip.write_all(content.as_bytes())
    };

    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;
    add(
        &mut zip,
        "META-INF/container.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>
"#,
    )?;
    let algorithm = match style {
        EpubStyle::Drm | EpubStyle::Lcp | EpubStyle::OtherDrm => Some("http://www.w3.org/2001/04/xmlenc#aes128-cbc"),
        EpubStyle::Apple => Some("http://itunes.apple.com/dataenc"),
        EpubStyle::ObfuscatedFonts => Some("http://www.idpf.org/2008/embedding"),
        _ => None,
    };
    if let Some(algorithm) = algorithm {
        add(
            &mut zip,
            "META-INF/encryption.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData><enc:EncryptionMethod Algorithm="{algorithm}"/>
  <enc:CipherData><enc:CipherReference URI="OEBPS/text/chapter2.xhtml"/></enc:CipherData></enc:EncryptedData>
</encryption>
"#
            ),
        )?;
    }
    match style {
        EpubStyle::Drm => add(
            &mut zip,
            "META-INF/rights.xml",
            r#"<?xml version="1.0"?><adept:rights xmlns:adept="http://ns.adobe.com/adept"><adept:licenseToken/></adept:rights>"#,
        )?,
        EpubStyle::Lcp => add(&mut zip, "META-INF/license.lcpl", r#"{"id":"sample","encryption":{}}"#)?,
        EpubStyle::Apple => {
            add(&mut zip, "META-INF/sinf.xml", "<fairplay:sinf xmlns:fairplay=\"http://itunes.apple.com/ns/epub\"/>")?
        }
        _ => {}
    }

    let epub3 = style != EpubStyle::Epub2;
    let nav_item = if epub3 {
        r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#
    } else {
        ""
    };
    add(
        &mut zip,
        "OEBPS/content.opf",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="{version}" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:uuid:5b1f0a8e-6d3c-4f8e-9a51-0c0f0f0f0f01</dc:identifier>
    <dc:title>A Sample Book</dc:title>
    <dc:creator>Ada Writer</dc:creator>
    <dc:creator>Ben Writer</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    {nav_item}
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="css" href="styles/book.css" media-type="text/css"/>
    <item id="figure" href="images/figure.svg" media-type="image/svg+xml"/>
    <item id="ch1" href="text/chapter%201.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/chapter2.xhtml" media-type="application/xhtml+xml"/>
    <item id="notes" href="text/notes.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="ch1"/>
    <itemref idref="notes" linear="no"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#,
            version = if epub3 { "3.0" } else { "2.0" }
        ),
    )?;
    add(
        &mut zip,
        "OEBPS/styles/book.css",
        "body { font-family: serif; }\nh1 { text-align: center; }\np { text-indent: 1.5em; margin: 0; }\nfigure { text-align: center; }\n",
    )?;
    add(&mut zip, "OEBPS/images/figure.svg", FIGURE)?;
    if epub3 {
        add(
            &mut zip,
            "OEBPS/nav.xhtml",
            &xhtml(
                "Contents",
                r#"<nav epub:type="landmarks"><ol><li><a epub:type="bodymatter" href="text/chapter%201.xhtml">Start</a></li></ol></nav>
<nav epub:type="toc"><h1>Contents</h1><ol>
  <li><a href="text/chapter%201.xhtml">Chapter <em>One</em></a>
    <ol><li><a href="text/chapter%201.xhtml#section">A section</a></li></ol></li>
  <li><a href="text/chapter2.xhtml">Chapter Two</a></li>
</ol></nav>"#,
            ),
        )?;
    }
    add(
        &mut zip,
        "OEBPS/toc.ncx",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head/><docTitle><text>A Sample Book</text></docTitle>
  <navMap>
    <navPoint id="p1" playOrder="1"><navLabel><text>Chapter One</text></navLabel><content src="text/chapter%201.xhtml"/>
      <navPoint id="p2" playOrder="2"><navLabel><text>A section</text></navLabel><content src="text/chapter%201.xhtml#section"/></navPoint>
    </navPoint>
    <navPoint id="p3" playOrder="3"><navLabel><text>Chapter Two</text></navLabel><content src="text/chapter2.xhtml"/></navPoint>
  </navMap>
</ncx>
"#,
    )?;
    add(
        &mut zip,
        "OEBPS/text/chapter 1.xhtml",
        &xhtml(
            "Chapter One",
            &format!(
                "<h1>Chapter One</h1>\n{}<h2 id=\"section\">A section</h2>\n<p>See the <a href=\"notes.xhtml#n1\">note</a>, or <a href=\"https://example.com/\">a web page</a>.</p>\n{}",
                paragraphs(1, 14),
                paragraphs(2, 18)
            ),
        ),
    )?;
    add(
        &mut zip,
        "OEBPS/text/chapter2.xhtml",
        &xhtml(
            "Chapter Two",
            &format!(
                "<h1>Chapter Two</h1>\n{}<figure><img src=\"../images/figure.svg\" alt=\"Books on a shelf\"/></figure>\n{}",
                paragraphs(3, 10),
                paragraphs(4, 22)
            ),
        ),
    )?;
    add(
        &mut zip,
        "OEBPS/text/notes.xhtml",
        &xhtml("Notes", "<h1>Notes</h1>\n<p id=\"n1\">1. This note is outside the linear reading order.</p>"),
    )?;
    zip.finish()?;
    Ok(())
}

struct PdfPage {
    width: u32,
    height: u32,
    heading: String,
    lines: usize,
}

/// A three-page PDF: two US Letter pages and one landscape page, with an
/// outline (one direct destination, one GoTo action) and title and author.
pub fn write_pdf(path: &Path) -> std::io::Result<()> {
    let pages = vec![
        PdfPage { width: 612, height: 792, heading: "Page one".into(), lines: 20 },
        PdfPage { width: 612, height: 792, heading: "Page two".into(), lines: 20 },
        PdfPage { width: 792, height: 612, heading: "Page three".into(), lines: 12 },
    ];
    write_pdf_pages(path, &pages, &[("Page one", 0, false), ("Page three", 2, true)])
}

/// The three-page PDF with an Adobe DRM (EBX_HANDLER) encryption dictionary,
/// which PDFium cannot open.
pub fn write_adept_pdf(path: &Path) -> std::io::Result<()> {
    write_pdf(path)?;
    let text = std::fs::read_to_string(path)?;
    let protected = text.replace(
        "/Root 1 0 R /Info 4 0 R >>",
        "/Root 1 0 R /Info 4 0 R /Encrypt << /Filter /EBX_HANDLER /V 4 /R 4 /Length 128 /ADEPT_LICENSE (x) >> /ID [<00> <00>] >>",
    );
    std::fs::write(path, protected)
}

/// A 1 × 1 PNG.
const PNG: [u8; 67] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// A legacy (MOBI 6) Kindle book: three documents split at page breaks, a
/// contents page named by the guide with `filepos` links, a `recindex`
/// image and Windows-1252 text. With `drm`, the encryption field is set.
pub fn write_mobi(path: &Path, drm: bool) -> std::io::Result<()> {
    // Positions are filled in after the text is laid out, at fixed width.
    let template = "<html><head><guide><reference type=\"toc\" title=\"Contents\" filepos=@TOC@ /></guide></head><body>\
        @@TOC<p>Contents</p><p><a filepos=@ONE@>Chapter One</a></p><p><a filepos=@TWO@>Chapter Two</a></p>\
        <mbp:pagebreak/>@@ONE<h1>Chapter One</h1><p>A caf\u{e9} by the river.</p><p><img recindex=\"00001\" /></p>\
        <mbp:pagebreak/>@@TWO<h2>Chapter Two</h2><p>The end.</p></body></html>";
    let marker_at = |marker: &str| {
        let shown =
            template.replace("@TOC@", "0000000000").replace("@ONE@", "0000000000").replace("@TWO@", "0000000000");
        let before = &shown[..shown.find(marker).expect("marker")];
        // Earlier markers are removed from the final text.
        let earlier = ["@@TOC", "@@ONE", "@@TWO"].iter().filter(|m| before.contains(**m)).count() * 5;
        before.len() - earlier
    };
    let text = template
        .replace("@TOC@", &format!("{:010}", marker_at("@@TOC")))
        .replace("@ONE@", &format!("{:010}", marker_at("@@ONE")))
        .replace("@TWO@", &format!("{:010}", marker_at("@@TWO")))
        .replace("@@TOC", "")
        .replace("@@ONE", "")
        .replace("@@TWO", "");
    let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode(&text);
    let text: Vec<u8> = bytes.into_owned();
    let text_records: Vec<&[u8]> = text.chunks(4096).collect();

    let mut exth = Vec::new();
    let mut exth_records = 0u32;
    for (kind, value) in [(100u32, "Ada Writer"), (503, "A Mobi Sample")] {
        exth.extend_from_slice(&kind.to_be_bytes());
        exth.extend_from_slice(&(value.len() as u32 + 8).to_be_bytes());
        exth.extend_from_slice(value.as_bytes());
        exth_records += 1;
    }
    let mut exth_block = b"EXTH".to_vec();
    exth_block.extend_from_slice(&(exth.len() as u32 + 12).to_be_bytes());
    exth_block.extend_from_slice(&exth_records.to_be_bytes());
    exth_block.extend_from_slice(&exth);
    while !exth_block.len().is_multiple_of(4) {
        exth_block.push(0);
    }

    let name = b"A Mobi Sample";
    let mut record0 = vec![0u8; 16 + 0xE8];
    let put16 = |r: &mut Vec<u8>, at: usize, v: u16| r[at..at + 2].copy_from_slice(&v.to_be_bytes());
    let put32 = |r: &mut Vec<u8>, at: usize, v: u32| r[at..at + 4].copy_from_slice(&v.to_be_bytes());
    put16(&mut record0, 0, 1); // no compression
    put32(&mut record0, 4, text.len() as u32);
    put16(&mut record0, 8, text_records.len() as u16);
    put16(&mut record0, 10, 4096);
    put16(&mut record0, 12, if drm { 2 } else { 0 });
    record0[16..20].copy_from_slice(b"MOBI");
    put32(&mut record0, 20, 0xE8);
    put32(&mut record0, 24, 2);
    put32(&mut record0, 28, 1252);
    put32(&mut record0, 36, 6);
    for at in (40..0x50).step_by(4).chain([0x50, 0xF4, 0x70]) {
        put32(&mut record0, at, 0xFFFF_FFFF);
    }
    let name_offset = 16 + 0xE8 + exth_block.len();
    put32(&mut record0, 0x54, name_offset as u32);
    put32(&mut record0, 0x58, name.len() as u32);
    put32(&mut record0, 0x6C, 1 + text_records.len() as u32);
    put32(&mut record0, 0x74, 0);
    put32(&mut record0, 0x80, 0x40);
    record0.extend_from_slice(&exth_block);
    record0.extend_from_slice(name);
    record0.extend_from_slice(&[0, 0, 0, 0]);

    let mut records: Vec<Vec<u8>> = vec![record0];
    records.extend(text_records.iter().map(|r| r.to_vec()));
    records.push(PNG.to_vec());
    records.push(b"\xE9\x8E\x0D\x0A".to_vec());

    let mut out = vec![0u8; 78];
    out[..name.len()].copy_from_slice(name);
    out[60..68].copy_from_slice(b"BOOKMOBI");
    out[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    let mut offset = 78 + records.len() * 8 + 2;
    for (i, record) in records.iter().enumerate() {
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&[0, 0, 0, i as u8]);
        offset += record.len();
    }
    out.extend_from_slice(&[0, 0]);
    for record in &records {
        out.extend_from_slice(record);
    }
    std::fs::write(path, out)
}

/// A long PDF of `count` US Letter pages with an outline entry every ten pages.
pub fn write_long_pdf(path: &Path, count: usize) -> std::io::Result<()> {
    let pages: Vec<PdfPage> = (0..count)
        .map(|i| PdfPage { width: 612, height: 792, heading: format!("Page {}", i + 1), lines: 30 })
        .collect();
    let titles: Vec<String> =
        (0..count).step_by(10).map(|i| format!("Pages {}-{}", i + 1, (i + 10).min(count))).collect();
    let outline: Vec<(&str, usize, bool)> =
        titles.iter().enumerate().map(|(n, t)| (t.as_str(), n * 10, false)).collect();
    write_pdf_pages(path, &pages, &outline)
}

fn write_pdf_pages(path: &Path, pages: &[PdfPage], outline: &[(&str, usize, bool)]) -> std::io::Result<()> {
    // Object numbers: 1 catalog, 2 pages, 3 font, 4 info, 5 outlines, then
    // the outline items, then a page and its content stream for each page.
    let first_item = 6;
    let first_page = first_item + outline.len();
    let page_object = |i: usize| first_page + i * 2;
    let mut objects: Vec<String> = Vec::new();
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", page_object(i))).collect();
    objects.push("<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R /PageMode /UseOutlines >>".into());
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    objects.push("<< /Title (Sample PDF) /Author (Ada Writer) /Producer (Folio fixtures) >>".into());
    if outline.is_empty() {
        objects.push("<< /Type /Outlines /Count 0 >>".into());
    } else {
        objects.push(format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            first_item,
            first_item + outline.len() - 1,
            outline.len()
        ));
    }
    for (n, (title, page, action)) in outline.iter().enumerate() {
        let mut item = format!("<< /Title ({title}) /Parent 5 0 R");
        if n > 0 {
            let _ = write!(item, " /Prev {} 0 R", first_item + n - 1);
        }
        if n + 1 < outline.len() {
            let _ = write!(item, " /Next {} 0 R", first_item + n + 1);
        }
        let destination = format!("[{} 0 R /Fit]", page_object(*page));
        if *action {
            let _ = write!(item, " /A << /S /GoTo /D {destination} >> >>");
        } else {
            let _ = write!(item, " /Dest {destination} >>");
        }
        objects.push(item);
    }
    for (i, page) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            page.width,
            page.height,
            page_object(i) + 1
        ));
        let mut content = format!(
            "0.2 0.2 0.2 rg 54 {} {} 4 re f\nBT /F1 36 Tf 0 0 0 rg 54 {} Td ({}) Tj ET\n",
            page.height - 100,
            page.width - 108,
            page.height - 90,
            page.heading
        );
        for line in 0..page.lines {
            let sentence = SENTENCES[(i + line) % SENTENCES.len()];
            let sentence: String = sentence.chars().take(70).collect();
            let y = page.height as usize - 140 - line * 22;
            let _ = writeln!(content, "BT /F1 12 Tf 54 {y} Td ({sentence}) Tj ET");
        }
        objects.push(format!("<< /Length {} >>\nstream\n{}endstream", content.len(), content));
    }

    let mut out = String::from("%PDF-1.7\n");
    let mut offsets = Vec::with_capacity(objects.len());
    for (n, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        let _ = write!(out, "{} 0 obj\n{}\nendobj\n", n + 1, object);
    }
    let xref = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in offsets {
        let _ = writeln!(out, "{offset:010} 00000 n ");
    }
    let _ =
        write!(out, "trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
    std::fs::write(path, out)
}

/// A two-page DjVu book with a title, an author, bookmarks to each page and
/// a text layer of words with boxes: page 1 reads "Folio reads DjVu" on one
/// line and "scanned books" on the next; page 2 reads "Second page".
pub fn write_djvu(path: &Path) -> std::io::Result<()> {
    use djvu_rs::djvu_encode::PageEncoder;
    use djvu_rs::djvu_mut::DjVuDocumentMut;
    use djvu_rs::metadata::DjVuMetadata;
    use djvu_rs::text::Rect;
    use djvu_rs::{Bitmap, DjVuBookmark, TextLayer, TextZone, TextZoneKind};

    const W: u32 = 600;
    const H: u32 = 800;
    fn other<E: std::error::Error + Send + Sync + 'static>(error: E) -> std::io::Error {
        std::io::Error::other(error)
    }

    fn zone(
        kind: TextZoneKind,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        text: &str,
        children: Vec<TextZone>,
    ) -> TextZone {
        TextZone { kind, rect: Rect { x, y, width, height }, text: text.to_owned(), children }
    }
    // Each word is a black bar 10 pixels per character, so the drawn page
    // and its text layer line up.
    let page = |lines: &[&[&str]]| -> std::io::Result<Vec<u8>> {
        let mut bitmap = Bitmap::new(W, H);
        let mut line_zones = Vec::new();
        let mut text = String::new();
        for (n, words) in lines.iter().enumerate() {
            let y = 100 + n as u32 * 40;
            let mut x = 60;
            let mut word_zones = Vec::new();
            for word in words.iter() {
                let width = word.chars().count() as u32 * 10;
                for py in y..y + 20 {
                    for px in x..x + width {
                        bitmap.set(px, py, true);
                    }
                }
                word_zones.push(zone(TextZoneKind::Word, x, y, width, 20, word, Vec::new()));
                x += width + 10;
            }
            let line_text = words.join(" ");
            text.push_str(&line_text);
            text.push('\n');
            line_zones.push(zone(TextZoneKind::Line, 60, y, x - 70, 20, &line_text, word_zones));
        }
        let layer =
            TextLayer { text: text.clone(), zones: vec![zone(TextZoneKind::Page, 0, 0, W, H, &text, line_zones)] };
        PageEncoder::from_bitmap(&bitmap).with_dpi(100).with_text_layer(layer).encode().map_err(other)
    };
    let first = page(&[&["Folio", "reads", "DjVu"], &["scanned", "books"]])?;
    let second = page(&[&["Second", "page"]])?;
    let bundle = djvu_rs::djvm::merge(&[&first, &second]).map_err(other)?;
    let mut document = DjVuDocumentMut::from_bytes(&bundle).map_err(other)?;
    let mark =
        |title: &str, url: &str| DjVuBookmark { title: title.to_owned(), url: url.to_owned(), children: Vec::new() };
    document.set_bookmarks(&[mark("Opening", "#1"), mark("Second page", "#2")]).map_err(other)?;
    let metadata = DjVuMetadata {
        title: Some("A Folio DjVu Sample".to_owned()),
        author: Some("Folio".to_owned()),
        ..DjVuMetadata::default()
    };
    document.set_metadata(&metadata).map_err(other)?;
    std::fs::write(path, document.try_into_bytes().map_err(other)?)
}

/// A two-page XPS document, 8.5 × 11 inches, with a title, an author and
/// an outline to both pages. Each page is white with a black bar near its
/// top left (96, 96 to 480, 144, in 1/96 inch); the second also has a bar
/// along its foot. The first page has two lines of text in a Windows font
/// (Arial, else Segoe UI or Times New Roman), embedded: "Folio reads XPS"
/// at 24 px from (96, 300), its widths from the font, and "search text" at
/// 24 px from (96, 400), each character 0.5 em wide by its `Indices`, in a
/// canvas moved down 100 px.
pub fn write_xps(path: &Path) -> std::io::Result<()> {
    const XPS: &str = "http://schemas.microsoft.com/xps/2005/06";
    let mut zip = ZipWriter::new(File::create(path)?);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut add = |name: &str, text: String| -> std::io::Result<()> {
        zip.start_file(name, deflated)?;
        zip.write_all(text.as_bytes())
    };
    add(
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="fdseq" ContentType="application/vnd.ms-package.xps-fixeddocumentsequence+xml"/>
  <Default Extension="fdoc" ContentType="application/vnd.ms-package.xps-fixeddocument+xml"/>
  <Default Extension="fpage" ContentType="application/vnd.ms-package.xps-fixedpage+xml"/>
  <Default Extension="struct" ContentType="application/vnd.ms-package.xps-documentstructure+xml"/>
  <Default Extension="ttf" ContentType="application/vnd.ms-opentype"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
</Types>"#
            .to_owned(),
    )?;
    add(
        "_rels/.rels",
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="R0" Type="{XPS}/fixedrepresentation" Target="/FixedDocumentSequence.fdseq"/>
  <Relationship Id="R1" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="/docProps/core.xml"/>
</Relationships>"#
        ),
    )?;
    add(
        "docProps/core.xml",
        r#"<?xml version="1.0" encoding="utf-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>A Folio XPS Sample</dc:title>
  <dc:creator>Folio</dc:creator>
</cp:coreProperties>"#
            .to_owned(),
    )?;
    add(
        "FixedDocumentSequence.fdseq",
        format!(
            r#"<FixedDocumentSequence xmlns="{XPS}"><DocumentReference Source="/Documents/1/FixedDocument.fdoc"/></FixedDocumentSequence>"#
        ),
    )?;
    add(
        "Documents/1/FixedDocument.fdoc",
        format!(
            r#"<FixedDocument xmlns="{XPS}">
  <PageContent Source="Pages/1.fpage" Width="816" Height="1056"><PageContent.LinkTargets><LinkTarget Name="Opening"/></PageContent.LinkTargets></PageContent>
  <PageContent Source="Pages/2.fpage" Width="816" Height="1056"><PageContent.LinkTargets><LinkTarget Name="Closing"/></PageContent.LinkTargets></PageContent>
</FixedDocument>"#
        ),
    )?;
    add(
        "Documents/1/_rels/FixedDocument.fdoc.rels",
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="S0" Type="{XPS}/documentstructure" Target="Structure/DocStructure.struct"/>
</Relationships>"#
        ),
    )?;
    add(
        "Documents/1/Structure/DocStructure.struct",
        format!(
            r#"<DocumentStructure xmlns="{XPS}/documentstructure">
  <DocumentStructure.Outline><DocumentOutline xml:lang="en-US">
    <OutlineEntry OutlineLevel="1" OutlineTarget="../FixedDocument.fdoc#Opening" Description="Opening"/>
    <OutlineEntry OutlineLevel="2" OutlineTarget="../FixedDocument.fdoc#Closing" Description="Closing"/>
  </DocumentOutline></DocumentStructure.Outline>
</DocumentStructure>"#
        ),
    )?;
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_owned());
    let font = ["arial.ttf", "segoeui.ttf", "times.ttf"]
        .iter()
        .find_map(|f| std::fs::read(Path::new(&windows).join("Fonts").join(f)).ok())
        .ok_or_else(|| std::io::Error::other("No Windows font was found for the XPS sample's text."))?;
    let advances = [",50"; 11].join(";");
    let text = format!(
        r##"<Glyphs FontUri="/Resources/Fonts/text.ttf" FontRenderingEmSize="24" OriginX="96" OriginY="300" UnicodeString="Folio reads XPS" Fill="#FF000000"/><Canvas RenderTransform="1,0,0,1,0,100"><Glyphs FontUri="/Resources/Fonts/text.ttf" FontRenderingEmSize="24" OriginX="96" OriginY="300" UnicodeString="search text" Indices="{advances}" Fill="#FF000000"/></Canvas>"##
    );
    add(
        "Documents/1/Pages/_rels/1.fpage.rels",
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="F0" Type="{XPS}/required-resource" Target="/Resources/Fonts/text.ttf"/>
</Relationships>"#
        ),
    )?;
    for (page, name, extra) in [
        (1, "Opening", text.as_str()),
        (2, "Closing", r##"<Path Data="M 96,960 L 720,960 720,1008 96,1008 Z" Fill="#FF000000"/>"##),
    ] {
        add(
            &format!("Documents/1/Pages/{page}.fpage"),
            format!(
                r##"<FixedPage xmlns="{XPS}" Width="816" Height="1056" xml:lang="en-US">
  <Canvas Name="{name}"><Path Data="M 96,96 L 480,96 480,144 96,144 Z" Fill="#FF000000"/>{extra}</Canvas>
</FixedPage>"##
            ),
        )?;
    }
    zip.start_file("Resources/Fonts/text.ttf", deflated)?;
    zip.write_all(&font)?;
    zip.finish()?;
    Ok(())
}

/// A two-pixel PNG, for documents with a picture.
pub fn png_dot() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 30, 30, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).expect("PNG in memory");
    bytes.into_inner()
}

const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELS_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A Word document: a Title paragraph and a front paragraph, then
/// "Opening" (Heading 1, with formatting, a bulleted and a numbered list, a
/// table with a merged cell, a picture, an external link, a link to the
/// bookmark "End", a footnote and a tracked deletion), "A detail"
/// (Heading 2) and "Closing" (Heading 1, holding the bookmark).
pub fn write_docx(path: &Path) -> std::io::Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut add = |name: &str, bytes: &[u8]| -> std::io::Result<()> {
        zip.start_file(name, deflated)?;
        zip.write_all(bytes)
    };
    add(
        "[Content_Types].xml",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Default Extension="png" ContentType="image/png"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
    )?;
    add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#,
    )?;
    add(
        "docProps/core.xml",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>A Folio Word Sample</dc:title><dc:creator>Folio</dc:creator><dc:language>en-GB</dc:language>
</cp:coreProperties>"#,
    )?;
    add(
        "word/_rels/document.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>
<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/dot.png"/>
<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/>
</Relationships>"#,
    )?;
    add(
        "word/styles.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="{WORD_NS}">
<w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>
</w:styles>"#
        )
        .as_bytes(),
    )?;
    add(
        "word/numbering.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="{WORD_NS}">
<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>"#
        )
        .as_bytes(),
    )?;
    add(
        "word/footnotes.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="{WORD_NS}">
<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> A footnote.</w:t></w:r></w:p></w:footnote>
</w:footnotes>"#
        )
        .as_bytes(),
    )?;
    add("word/media/dot.png", &png_dot())?;
    let p = |style: &str, runs: &str| {
        let style =
            if style.is_empty() { String::new() } else { format!("<w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>") };
        format!("<w:p>{style}{runs}</w:p>")
    };
    let t = |text: &str| format!("<w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r>");
    let item = |num: u32, text: &str| {
        format!(
            "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{num}\"/></w:numPr></w:pPr>{}</w:p>",
            t(text)
        )
    };
    let picture = r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1" descr="A dot"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="rId4"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let body = [
        p("Title", &t("A Folio Word Sample")),
        p("", &t("Front matter.")),
        p("Heading1", &t("Opening")),
        p(
            "",
            &format!(
                "{}<w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r>{}<w:r><w:rPr><w:i/></w:rPr><w:t>italic</w:t></w:r>{}",
                t("Some "),
                t(" and "),
                t(" text")
            ),
        ),
        item(1, "First point"),
        item(1, "Second point"),
        item(2, "Step"),
        format!(
            "<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>{}</w:tc></w:tr><w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr></w:tbl>",
            p("", &t("Wide")),
            p("", &t("Left")),
            p("", &t("Right"))
        ),
        p("", picture),
        p(
            "",
            &format!(
                "{}<w:hyperlink r:id=\"rId5\">{}</w:hyperlink>{}<w:hyperlink w:anchor=\"End\">{}</w:hyperlink><w:r><w:footnoteReference w:id=\"1\"/></w:r><w:del><w:r><w:delText>deleted</w:delText></w:r></w:del>",
                t("See "),
                t("a link"),
                t(" and "),
                t("the end")
            ),
        ),
        p("Heading2", &t("A detail")),
        p("", &t("Detail text.")),
        p("Heading1", &t("Closing")),
        p("", &format!("<w:bookmarkStart w:id=\"0\" w:name=\"End\"/>{}<w:bookmarkEnd w:id=\"0\"/>", t("The end."))),
    ]
    .concat();
    add(
        "word/document.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="{WORD_NS}" xmlns:r="{RELS_NS}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
        )
        .as_bytes(),
    )?;
    zip.finish()?;
    Ok(())
}

const ODF_NAMESPACES: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" office:version="1.3""#;

fn write_odf_package(path: &Path, files: &[(&str, Vec<u8>)]) -> std::io::Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/vnd.oasis.opendocument.text")?;
    for (name, bytes) in files {
        zip.start_file(*name, deflated)?;
        zip.write_all(bytes)?;
    }
    zip.finish()?;
    Ok(())
}

/// An OpenDocument text: "Opening" (level 1, with styled spans and spaces,
/// a centred paragraph, a bulleted and a numbered list, a table with a
/// spanned cell, a picture, an external link, a link to the bookmark "End"
/// and a footnote), "A detail" (level 2) and "Closing" (level 1, holding the
/// bookmark).
pub fn write_odt(path: &Path) -> std::io::Result<()> {
    let content = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content {ODF_NAMESPACES}>
<office:automatic-styles>
<style:style style:name="P1" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>
<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
<style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>
<text:list-style style:name="L1"><text:list-level-style-bullet text:level="1" text:bullet-char="•"/></text:list-style>
<text:list-style style:name="L2"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style>
</office:automatic-styles>
<office:body><office:text>
<text:h text:outline-level="1">Opening</text:h>
<text:p>Some <text:span text:style-name="T1">bold</text:span> and <text:span text:style-name="T2">italic</text:span> text,<text:s text:c="2"/>spaced</text:p>
<text:p text:style-name="P1">Centred</text:p>
<text:list text:style-name="L1"><text:list-item><text:p>First point</text:p></text:list-item><text:list-item><text:p>Second point</text:p></text:list-item></text:list>
<text:list text:style-name="L2"><text:list-item><text:p>Step</text:p></text:list-item></text:list>
<table:table><table:table-column table:number-columns-repeated="2"/>
<table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>Wide</text:p></table:table-cell><table:covered-table-cell/></table:table-row>
<table:table-row><table:table-cell><text:p>Left</text:p></table:table-cell><table:table-cell><text:p>Right</text:p></table:table-cell></table:table-row>
</table:table>
<text:p><draw:frame draw:name="Dot" svg:width="1in" svg:height="1in"><draw:image xlink:href="Pictures/dot.png" xlink:type="simple"/><svg:desc>A dot</svg:desc></draw:frame></text:p>
<text:p>See <text:a xlink:type="simple" xlink:href="https://example.com/">a link</text:a> and <text:a xlink:type="simple" xlink:href="#End">the end</text:a><text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>A footnote.</text:p></text:note-body></text:note></text:p>
<text:h text:outline-level="2">A detail</text:h>
<text:p>Detail text.</text:p>
<text:h text:outline-level="1">Closing</text:h>
<text:p><text:bookmark text:name="End"/>The end.</text:p>
</office:text></office:body>
</office:document-content>"##
    );
    let meta = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-meta {ODF_NAMESPACES}><office:meta><dc:title>A Folio OpenDocument Sample</dc:title><dc:creator>Folio</dc:creator><dc:language>en-GB</dc:language></office:meta></office:document-meta>"#
    );
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">
<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
<manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>
<manifest:file-entry manifest:full-path="Pictures/dot.png" manifest:media-type="image/png"/>
</manifest:manifest>"#;
    write_odf_package(
        path,
        &[
            ("META-INF/manifest.xml", manifest.to_vec()),
            ("content.xml", content.into_bytes()),
            ("meta.xml", meta.into_bytes()),
            ("Pictures/dot.png", png_dot()),
        ],
    )
}

/// An OpenDocument text whose manifest marks its content as encrypted with a password.
pub fn write_locked_odt(path: &Path) -> std::io::Result<()> {
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">
<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size="1200"><manifest:encryption-data manifest:checksum-type="SHA1/1K" manifest:checksum="AAAA"><manifest:algorithm manifest:algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" manifest:initialisation-vector="AAAA"/></manifest:encryption-data></manifest:file-entry>
</manifest:manifest>"#;
    write_odf_package(path, &[("META-INF/manifest.xml", manifest.to_vec()), ("content.xml", vec![0x8f; 64])])
}

/// A Rich Text Format document: "Opening" (heading 1 by outline level,
/// with formatting, Windows-1252 and Cyrillic text, a `\u` character outside
/// the BMP, hidden text, a centred paragraph, a table, a PNG picture, a
/// link, a link to the bookmark "End", a footnote and superscript), "A
/// detail" (a style named "heading 2") and "Closing" (holding the
/// bookmark). A header is left out.
pub fn write_rtf(path: &Path) -> std::io::Result<()> {
    let hex: String = png_dot().iter().map(|b| format!("{b:02x}")).collect();
    let rtf = format!(
        r#"{{\rtf1\ansi\ansicpg1252\deff0\uc1
{{\fonttbl{{\f0\froman Times New Roman;}}{{\f1\fswiss\fcharset204 Arial;}}{{\f2\fnil\fcharset2 Symbol;}}}}
{{\colortbl;\red0\green0\blue0;}}
{{\stylesheet{{\s0 Normal;}}{{\s1\outlinelevel0 heading 1;}}{{\s2 heading 2;}}}}
{{\info{{\title A Folio RTF Sample}}{{\author Folio}}}}
{{\header\pard Header text\par}}
\pard\s1 Opening\par
\pard Some {{\b bold}} and {{\i italic}} text \emdash  caf\'e9 \ldblquote quoted\rdblquote  {{\f1 \'ef\'f0\'e8\'e2\'e5\'f2}} \u-10179?\u-8704?\par
\pard\qc Centred{{\v  Hidden}}\par
\trowd\cellx3000\cellx6000\pard\intbl Left\cell Right\cell\row
\pard {{\*\shppict{{\pict\pngblip\picw2\pich2\picwgoal1440\pichgoal1440
{hex}
}}}}{{\nonshppict{{\pict\wmetafile8\picw2\pich2 0100}}}}\par
\pard See {{\field{{\*\fldinst{{HYPERLINK "https://example.com/"}}}}{{\fldrslt{{a link}}}}}} and {{\field{{\*\fldinst{{HYPERLINK \\l "End"}}}}{{\fldrslt{{the end}}}}}}{{\super\chftn}}{{\footnote\pard\plain{{\super\chftn}} A footnote.}}\par
\pard E = mc{{\super 2}}\par
\pard\s2 A detail\par
\pard Detail text.\par
\pard\s1 Closing\par
\pard{{\*\bkmkstart End}}The end.{{\*\bkmkend End}}\par
}}"#
    );
    std::fs::write(path, rtf)
}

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

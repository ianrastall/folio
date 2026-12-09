//! A document as a Word file (Office Open XML, transitional). Headings use
//! Word's built-in Heading styles, so they appear in Word's navigation pane;
//! lists use Word numbering, tables a plain grid, and pictures are embedded
//! at their own size up to the page's width. WebP pictures are stored as PNG
//! for older Word versions; SVG and unknown pictures are left out.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::{Block, Document, Inline, Style};
use crate::{Error, ErrorKind, Result};

/// English Metric Units per pixel at 96 dpi.
const EMU_PER_PIXEL: u64 = 9525;
/// The text width of a Letter page with 1-inch margins, and the most height a picture takes.
const MAX_WIDTH_EMU: u64 = 6 * 914_400;
const MAX_HEIGHT_EMU: u64 = 8 * 914_400;

struct Media {
    /// Relationship id and file name in word/media.
    id: String,
    file: String,
    width: u64,
    height: u64,
}

struct Writer<'d> {
    document: &'d Document,
    body: String,
    /// Relationships after styles (rId1), numbering (rId2) and settings (rId3).
    relationships: Vec<String>,
    media: HashMap<usize, Option<Media>>,
    media_files: Vec<(String, Vec<u8>)>,
    links: HashMap<String, String>,
    /// Numbering instances for numbered lists after the shared bullet (1) and numbered (2) ones.
    numbers: Vec<u32>,
    current_number: Option<u32>,
    drawing: u32,
}

pub(super) fn write(document: &Document) -> Result<Vec<u8>> {
    let mut writer = Writer {
        document,
        body: String::new(),
        relationships: Vec::new(),
        media: HashMap::new(),
        media_files: Vec::new(),
        links: HashMap::new(),
        numbers: Vec::new(),
        current_number: None,
        drawing: 0,
    };
    for block in &document.blocks {
        writer.block(block);
    }
    writer.package()
}

impl Writer<'_> {
    fn block(&mut self, block: &Block) {
        if !matches!(block, Block::ListItem { .. }) {
            self.current_number = None;
        }
        match block {
            Block::Heading(level, content) => {
                let style = format!("Heading{}", level.clamp(&1, &6));
                self.paragraph(Some(&style), "", content);
            }
            Block::Paragraph(content) => self.paragraph(None, "", content),
            Block::Quote(content) => self.paragraph(Some("Quote"), "", content),
            Block::ListItem { depth, number, content } => {
                let level = (*depth).min(8);
                let id = match number {
                    None => 1,
                    Some(start) => match self.current_number {
                        Some(id) if level > 0 || *start != 1 => id,
                        _ => {
                            // A new numbered list: its own instance, starting where the list does.
                            self.numbers.push(*start);
                            let id = 2 + self.numbers.len() as u32;
                            self.current_number = Some(id);
                            id
                        }
                    },
                };
                let properties = format!("<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>");
                self.paragraph(Some("ListParagraph"), &properties, content);
            }
            Block::Preformatted(text) => {
                self.body.push_str("<w:p><w:pPr><w:pStyle w:val=\"SourceCode\"/></w:pPr>");
                for (i, line) in text.lines().enumerate() {
                    if i > 0 {
                        self.body.push_str("<w:r><w:br/></w:r>");
                    }
                    self.run(line, Style::default());
                }
                self.body.push_str("</w:p>");
            }
            Block::Table { rows, header } => self.table(rows, *header),
            Block::Rule => self.body.push_str(
                "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"auto\"/></w:pBdr></w:pPr></w:p>",
            ),
        }
    }

    fn paragraph(&mut self, style: Option<&str>, properties: &str, content: &[Inline]) {
        self.body.push_str("<w:p>");
        if style.is_some() || !properties.is_empty() {
            self.body.push_str("<w:pPr>");
            if let Some(style) = style {
                let _ = write!(self.body, "<w:pStyle w:val=\"{style}\"/>");
            }
            self.body.push_str(properties);
            self.body.push_str("</w:pPr>");
        }
        self.inline(content);
        self.body.push_str("</w:p>");
    }

    fn inline(&mut self, content: &[Inline]) {
        let mut i = 0;
        while i < content.len() {
            match &content[i] {
                Inline::Break => self.body.push_str("<w:r><w:br/></w:r>"),
                Inline::Image(index) => self.picture(*index),
                Inline::Text { link: Some(href), .. } => {
                    let id = self.link(href);
                    let _ = write!(self.body, "<w:hyperlink r:id=\"{id}\" w:history=\"1\">");
                    while let Some(Inline::Text { text, style, link: Some(h) }) = content.get(i)
                        && h == href
                    {
                        self.styled_run(text, *style, true);
                        i += 1;
                    }
                    self.body.push_str("</w:hyperlink>");
                    continue;
                }
                Inline::Text { text, style, link: None } => self.run(text, *style),
            }
            i += 1;
        }
    }

    fn run(&mut self, text: &str, style: Style) {
        self.styled_run(text, style, false);
    }

    fn styled_run(&mut self, text: &str, style: Style, hyperlink: bool) {
        if text.is_empty() {
            return;
        }
        self.body.push_str("<w:r>");
        let mut properties = String::new();
        if hyperlink {
            properties.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
        }
        if style.code {
            properties.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/>");
        }
        if style.bold {
            properties.push_str("<w:b/>");
        }
        if style.italic {
            properties.push_str("<w:i/>");
        }
        if style.strike {
            properties.push_str("<w:strike/>");
        }
        if style.underline {
            properties.push_str("<w:u w:val=\"single\"/>");
        }
        if style.superscript {
            properties.push_str("<w:vertAlign w:val=\"superscript\"/>");
        } else if style.subscript {
            properties.push_str("<w:vertAlign w:val=\"subscript\"/>");
        }
        if !properties.is_empty() {
            let _ = write!(self.body, "<w:rPr>{properties}</w:rPr>");
        }
        for (i, piece) in text.split('\t').enumerate() {
            if i > 0 {
                self.body.push_str("<w:tab/>");
            }
            if !piece.is_empty() {
                let _ = write!(self.body, "<w:t xml:space=\"preserve\">{}</w:t>", xml(piece));
            }
        }
        self.body.push_str("</w:r>");
    }

    fn link(&mut self, href: &str) -> String {
        if let Some(id) = self.links.get(href) {
            return id.clone();
        }
        let id = format!("rId{}", 4 + self.relationships.len());
        self.relationships.push(format!(
            "<Relationship Id=\"{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
            xml(href)
        ));
        self.links.insert(href.to_owned(), id.clone());
        id
    }

    fn picture(&mut self, index: usize) {
        if !self.media.contains_key(&index) {
            let media = self.embed(index);
            self.media.insert(index, media);
        }
        let Some(Some(media)) = self.media.get(&index) else {
            // A picture Word cannot show: its description, if any, stands in.
            let alt = self.document.images.get(index).map(|i| i.alt.clone()).unwrap_or_default();
            if !alt.is_empty() {
                self.run(&format!("[{alt}]"), Style::default());
            }
            return;
        };
        let (id, file) = (media.id.clone(), media.file.clone());
        let mut width = media.width * EMU_PER_PIXEL;
        let mut height = media.height * EMU_PER_PIXEL;
        if width > MAX_WIDTH_EMU {
            height = height * MAX_WIDTH_EMU / width;
            width = MAX_WIDTH_EMU;
        }
        if height > MAX_HEIGHT_EMU {
            width = width * MAX_HEIGHT_EMU / height;
            height = MAX_HEIGHT_EMU;
        }
        self.drawing += 1;
        let n = self.drawing;
        let alt = xml(&self.document.images[index].alt);
        let _ = write!(
            self.body,
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{width}\" cy=\"{height}\"/>\
             <wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{alt}\"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr>\
             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic>\
             <pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"{file}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
             </pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
        );
    }

    /// Adds a picture to the package, or None when Word cannot show it.
    fn embed(&mut self, index: usize) -> Option<Media> {
        let image = self.document.images.get(index)?;
        let media_type = image.media_type.split(';').next().unwrap_or_default().trim();
        let (extension, data) = match media_type {
            "image/png" => ("png", image.data.clone()),
            "image/jpeg" => ("jpeg", image.data.clone()),
            "image/gif" => ("gif", image.data.clone()),
            "image/bmp" => ("bmp", image.data.clone()),
            "image/webp" => {
                let decoded = image::load_from_memory(&image.data).ok()?;
                let mut png = Vec::new();
                decoded.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
                ("png", png)
            }
            _ => return None,
        };
        let (width, height) =
            image::ImageReader::new(Cursor::new(&data)).with_guessed_format().ok()?.into_dimensions().ok()?;
        let file = format!("image{}.{extension}", self.media_files.len() + 1);
        let id = format!("rId{}", 4 + self.relationships.len());
        self.relationships.push(format!(
            "<Relationship Id=\"{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/{file}\"/>"
        ));
        self.media_files.push((file.clone(), data));
        Some(Media { id, file, width: u64::from(width.max(1)), height: u64::from(height.max(1)) })
    }

    fn table(&mut self, rows: &[Vec<Vec<Inline>>], header: bool) {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let width = 9360 / columns;
        self.body.push_str(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>",
        );
        for _ in 0..columns {
            let _ = write!(self.body, "<w:gridCol w:w=\"{width}\"/>");
        }
        self.body.push_str("</w:tblGrid>");
        for (r, row) in rows.iter().enumerate() {
            self.body.push_str("<w:tr>");
            let is_header = header && r == 0;
            if is_header {
                self.body.push_str("<w:trPr><w:tblHeader/></w:trPr>");
            }
            for c in 0..columns {
                let _ = write!(self.body, "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/></w:tcPr><w:p>");
                if let Some(cell) = row.get(c) {
                    if is_header {
                        let bold: Vec<Inline> = cell
                            .iter()
                            .map(|i| match i {
                                Inline::Text { text, style, link } => Inline::Text {
                                    text: text.clone(),
                                    style: Style { bold: true, ..*style },
                                    link: link.clone(),
                                },
                                other => other.clone(),
                            })
                            .collect();
                        self.inline(&bold);
                    } else {
                        self.inline(cell);
                    }
                }
                self.body.push_str("</w:p></w:tc>");
            }
            self.body.push_str("</w:tr>");
        }
        // Word wants a paragraph between a table and what follows it.
        self.body.push_str("</w:tbl><w:p/>");
    }

    fn package(self) -> Result<Vec<u8>> {
        let failed = |e: &dyn std::fmt::Display| {
            Error::new(ErrorKind::Internal, format!("The Word file could not be made: {e}."))
        };
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let add = |zip: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, bytes: &[u8], options| -> Result<()> {
            zip.start_file(name, options).map_err(|e| failed(&e))?;
            zip.write_all(bytes).map_err(|e| failed(&e))
        };
        add(&mut zip, "[Content_Types].xml", CONTENT_TYPES.as_bytes(), options)?;
        add(&mut zip, "_rels/.rels", ROOT_RELATIONSHIPS.as_bytes(), options)?;
        add(&mut zip, "docProps/core.xml", core_properties(self.document).as_bytes(), options)?;
        let document = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document {NAMESPACES}><w:body>{}\
             <w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>\
             </w:body></w:document>",
            self.body
        );
        add(&mut zip, "word/document.xml", document.as_bytes(), options)?;
        add(&mut zip, "word/styles.xml", styles(&self.document.language).as_bytes(), options)?;
        add(&mut zip, "word/numbering.xml", numbering(&self.numbers).as_bytes(), options)?;
        add(&mut zip, "word/settings.xml", SETTINGS.as_bytes(), options)?;
        let relationships = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
             <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>\
             <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>\
             {}</Relationships>",
            self.relationships.concat()
        );
        add(&mut zip, "word/_rels/document.xml.rels", relationships.as_bytes(), options)?;
        for (file, data) in &self.media_files {
            // Pictures are already compressed.
            add(&mut zip, &format!("word/media/{file}"), data, stored)?;
        }
        Ok(zip.finish().map_err(|e| failed(&e))?.into_inner())
    }
}

/// Text for XML: markup characters escaped, characters XML cannot hold dropped.
fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

const NAMESPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Default Extension=\"png\" ContentType=\"image/png\"/>\
<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>\
<Default Extension=\"gif\" ContentType=\"image/gif\"/>\
<Default Extension=\"bmp\" ContentType=\"image/bmp\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
<Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
</Types>";

const ROOT_RELATIONSHIPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
</Relationships>";

const SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:defaultTabStop w:val=\"720\"/><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>";

fn core_properties(document: &Document) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">",
    );
    if !document.title.is_empty() {
        let _ = write!(out, "<dc:title>{}</dc:title>", xml(&document.title));
    }
    if !document.authors.is_empty() {
        let _ = write!(out, "<dc:creator>{}</dc:creator>", xml(&document.authors));
    }
    if !document.language.is_empty() {
        let _ = write!(out, "<dc:language>{}</dc:language>", xml(&document.language));
    }
    out.push_str("</cp:coreProperties>");
    out
}

fn styles(language: &str) -> String {
    let language = if language.is_empty() { "en-US".to_owned() } else { xml(language) };
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
         <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme=\"minorHAnsi\" w:hAnsiTheme=\"minorHAnsi\" w:eastAsiaTheme=\"minorEastAsia\" w:cstheme=\"minorBidi\"/>\
         <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"{language}\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>"
    );
    let sizes = [32, 26, 24, 22, 22, 22];
    for (i, size) in sizes.iter().enumerate() {
        let level = i + 1;
        let italic = if level >= 5 { "<w:i/>" } else { "" };
        let _ = write!(
            out,
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\"><w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
             <w:uiPriority w:val=\"9\"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{}\" w:after=\"80\"/><w:outlineLvl w:val=\"{i}\"/></w:pPr>\
             <w:rPr><w:rFonts w:asciiTheme=\"majorHAnsi\" w:hAnsiTheme=\"majorHAnsi\" w:eastAsiaTheme=\"majorEastAsia\" w:cstheme=\"majorBidi\"/><w:b/>{italic}<w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            if level <= 2 { 360 } else { 160 }
        );
    }
    out.push_str(
        "<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:ind w:left=\"720\" w:right=\"720\"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:spacing w:after=\"60\"/><w:ind w:left=\"720\"/><w:contextualSpacing/></w:pPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"SourceCode\"><w:name w:val=\"Source Code\"/><w:basedOn w:val=\"Normal\"/>\
         <w:pPr><w:spacing w:after=\"160\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:sz w:val=\"20\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
         <w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/>\
         <w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\
         <w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>\
         <w:tblPr><w:tblBorders><w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
         <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
         <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/><w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/></w:tblBorders></w:tblPr></w:style>\
         </w:styles>",
    );
    out
}

/// Bullets (numId 1), numbers (numId 2), and one numbering instance per
/// numbered list after them, each starting at its list's first number.
fn numbering(starts: &[u32]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
    );
    let bullets = ["\u{2022}", "\u{25e6}", "\u{25aa}"];
    out.push_str("<w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
    for level in 0..9 {
        let _ = write!(
            out,
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/>\
             <w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            bullets[level % 3],
            720 + 720 * level
        );
    }
    out.push_str("</w:abstractNum><w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
    let formats = ["decimal", "lowerLetter", "lowerRoman"];
    for level in 0..9 {
        let _ = write!(
            out,
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{}\"/><w:lvlText w:val=\"%{}.\"/><w:lvlJc w:val=\"left\"/>\
             <w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            formats[level % 3],
            level + 1,
            720 + 720 * level
        );
    }
    out.push_str("</w:abstractNum>");
    out.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num><w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>");
    for (i, start) in starts.iter().enumerate() {
        let _ = write!(
            out,
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>",
            3 + i
        );
    }
    out.push_str("</w:numbering>");
    out
}

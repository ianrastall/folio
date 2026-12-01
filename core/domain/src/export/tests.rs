use std::io::Read;
use std::path::Path;

use super::*;
use crate::{Core, Format, fixtures};

fn core(dir: &Path) -> Core {
    Core::new(dir, &dir.join("absent-pdfium.dll"))
}

/// The fixture Word document exported to `format`, and the open core.
fn export_docx_fixture(dir: &Path, format: ExportFormat) -> std::path::PathBuf {
    let source = dir.join("sample.docx");
    fixtures::write_docx(&source).unwrap();
    let core = core(dir);
    let info = core.open_book(&source).unwrap();
    let out = dir.join(format!("out.{}", format.extension()));
    core.export_book(info.id, format, &out).unwrap();
    out
}

#[test]
fn markdown_keeps_headings_emphasis_lists_tables_pictures_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let out = export_docx_fixture(dir.path(), ExportFormat::Markdown);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("---\ntitle: \"A Folio Word Sample\"\nauthor: \"Folio\"\n"), "{text}");
    assert!(text.contains("\n# Opening\n"), "{text}");
    assert!(text.contains("Some **bold** and *italic* text"), "{text}");
    assert!(text.contains("\n- First point\n- Second point\n"), "{text}");
    assert!(text.contains("\n1. Step\n"), "{text}");
    assert!(text.contains("| --- |"), "{text}");
    assert!(text.contains("](<https://example.com/>)"), "{text}");
    let picture = text.find("![A dot](out_files/image0001.png)").map(|_| ());
    assert!(picture.is_some(), "{text}");
    assert!(dir.path().join("out_files/image0001.png").is_file());

    // Folio reads its own Markdown back, headings and all.
    let again = core(dir.path()).open_book(&out).unwrap();
    assert_eq!(again.format, Format::Markdown);
    assert!(again.toc.iter().any(|e| e.title == "Opening"), "{:?}", again.toc);
}

#[test]
fn word_files_are_well_formed_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let out = export_docx_fixture(dir.path(), ExportFormat::Word);
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    for name in [
        "word/document.xml",
        "word/styles.xml",
        "word/numbering.xml",
        "word/_rels/document.xml.rels",
        "docProps/core.xml",
        "[Content_Types].xml",
    ] {
        let mut xml = String::new();
        archive.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
        roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    assert!(archive.by_name("word/media/image1.png").is_ok());
    let mut document = String::new();
    archive.by_name("word/document.xml").unwrap().read_to_string(&mut document).unwrap();
    assert!(document.contains("<w:pStyle w:val=\"Heading1\"/>"));
    assert!(document.contains("<w:numId w:val=\"1\"/>"));
    assert!(document.contains("<w:tbl>"));
    assert!(document.contains("<w:hyperlink r:id=\"rId"));

    // Folio's own Word reader opens the export with its headings, list and picture.
    let core = core(dir.path());
    let again = core.open_book(&out).unwrap();
    assert_eq!(again.format, Format::Word);
    assert_eq!(again.title, "A Folio Word Sample");
    assert!(again.toc.iter().any(|e| e.title == "Opening"), "{:?}", again.toc);
    let html: String = again
        .spine
        .iter()
        .map(|item| String::from_utf8_lossy(&core.read_resource(again.id, &item.path).unwrap().1).into_owned())
        .collect();
    assert!(html.contains("<b>bold</b>") && html.contains("<i>italic</i>"), "{html}");
    assert!(html.contains("<img"), "{html}");
}

#[test]
fn plain_text_has_crlf_lines_and_link_addresses() {
    let dir = tempfile::tempdir().unwrap();
    let out = export_docx_fixture(dir.path(), ExportFormat::Text);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("A Folio Word Sample\r\nFolio\r\n"), "{text}");
    assert!(text.contains("Opening\r\n=======\r\n"), "{text}");
    assert!(text.contains("• First point\r\n"), "{text}");
    assert!(text.contains("<https://example.com/>"), "{text}");
    assert!(!text.contains("**"), "{text}");
}

#[test]
fn an_epub_exports_in_reading_order() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("book.epub");
    fixtures::write_epub(&source, fixtures::EpubStyle::Epub3).unwrap();
    let core = core(dir.path());
    let info = core.open_book(&source).unwrap();
    let out = dir.path().join("book.md");
    core.export_book(info.id, ExportFormat::Markdown, &out).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("title: \"A Sample Book\""), "{text}");
    assert!(text.contains("A section"), "{text}");
}

#[test]
fn a_book_without_text_is_refused_and_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("empty.md");
    let document = Document { title: "Pictures".into(), ..Document::default() };
    let error = write(&document, ExportFormat::Markdown, &out).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(!out.exists());
}

#[test]
fn html_is_read_forgivingly() {
    let mut document = Document::default();
    struct None_;
    impl crate::book::Resources for None_ {
        fn read(&self, _: &str) -> Result<(String, Vec<u8>)> {
            Err(Error::new(ErrorKind::NotFound, "none"))
        }
    }
    let markup = "<html><head><title>T</title><style>p{}</style></head><body>\
        <h2>Head &amp; more</h2><p>One <b>two <i>three</b> four<p>Next\
        <ol start=3><li>a<li>b<ul><li>inner</ul></ol><pre>  code\n   kept</pre>\
        <table><tr><th>H<th>I<tr><td>1<td>2</table><script>no()</script><blockquote>Said.</blockquote></body>";
    html::Reader::new(&mut document).read(markup, "x.html", &None_);
    let blocks = &document.blocks;
    assert_eq!(
        blocks[0],
        Block::Heading(2, vec![Inline::Text { text: "Head & more".into(), style: Style::default(), link: None }])
    );
    let Block::Paragraph(p) = &blocks[1] else { panic!("{blocks:?}") };
    assert_eq!(plain_text(p, &[]), "One two three four");
    assert!(matches!(&p[2], Inline::Text { style: Style { bold: true, italic: true, .. }, .. }), "{p:?}");
    assert!(matches!(blocks[2], Block::Paragraph(_)));
    assert!(matches!(blocks[3], Block::ListItem { depth: 0, number: Some(3), .. }));
    assert!(matches!(blocks[4], Block::ListItem { depth: 0, number: Some(4), .. }));
    assert!(matches!(blocks[5], Block::ListItem { depth: 1, number: None, .. }));
    assert_eq!(blocks[6], Block::Preformatted("  code\n   kept".into()));
    let Block::Table { rows, header } = &blocks[7] else { panic!("{blocks:?}") };
    assert!(*header && rows.len() == 2 && rows[1].len() == 2);
    assert!(matches!(blocks[8], Block::Quote(_)));
    assert_eq!(blocks.len(), 9, "{blocks:?}");
}

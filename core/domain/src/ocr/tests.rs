use super::*;

fn word(text: &str, left: f32, top: f32, confidence: f32, line: (u32, u32, u32)) -> RawWord {
    RawWord { text: text.into(), left, top, right: left + 40.0, bottom: top + 12.0, confidence, line }
}

#[test]
fn words_both_engines_read_alike_are_settled_and_the_rest_disputed() {
    let windows = vec![
        word("The", 10.0, 10.0, -1.0, (0, 0, 0)),
        word("qnick", 60.0, 10.0, -1.0, (0, 0, 0)),
        word("fox", 10.0, 40.0, -1.0, (0, 0, 1)),
    ];
    let tesseract = vec![
        word("The", 11.0, 10.0, 95.0, (1, 1, 1)),
        word("quick", 61.0, 11.0, 70.0, (1, 1, 1)),
        word("brown", 110.0, 10.0, 40.0, (1, 1, 1)),
    ];
    let cascade = Cascade::new(windows, tesseract, true, true);
    assert_eq!(cascade.agreed, 1);
    let disputed: Vec<&str> = cascade.disputes.iter().map(|&i| cascade.slots[i].word.text.as_str()).collect();
    assert_eq!(disputed, ["quick", "brown", "fox"]);
    // "fox", which only Windows found, sits below Tesseract's line, so it has a line of its own.
    assert_eq!(cascade.slots[3].word.line.0, u32::MAX);
}

#[test]
fn a_rereading_that_matches_either_engine_wins_otherwise_the_surest_reading_does() {
    let windows = vec![word("qnick", 60.0, 10.0, -1.0, (0, 0, 0)), word("rn", 10.0, 40.0, -1.0, (0, 0, 1))];
    let tesseract = vec![word("quick", 61.0, 11.0, 70.0, (1, 1, 1)), word("m", 11.0, 40.0, 30.0, (1, 1, 2))];
    let mut cascade = Cascade::new(windows, tesseract, true, true);
    // The re-reading agrees with Tesseract.
    cascade.resolve(0, Some(("quick".into(), 91.0)));
    assert_eq!((cascade.slots[0].word.text.as_str(), cascade.slots[0].word.confidence), ("quick", 91.0));
    // Nobody agrees: Windows' prior (60) beats Tesseract (30) and a re-reading at 45.
    cascade.resolve(1, Some(("nn".into(), 45.0)));
    assert_eq!(cascade.slots[1].word.text, "rn");
}

#[test]
fn a_speck_only_tesseract_saw_is_dropped_when_rereading_finds_nothing() {
    let tesseract = vec![word("The", 10.0, 10.0, 96.0, (1, 1, 1)), word("~", 300.0, 300.0, 20.0, (1, 2, 1))];
    let mut cascade = Cascade::new(Vec::new(), tesseract, true, false);
    // Tesseract alone: the sure word is settled, the unsure one disputed.
    assert_eq!(cascade.disputes, [1]);
    cascade.resolve(1, None);
    let page = cascade.finish(1000.0, 1000.0);
    let texts: Vec<&str> = page.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(texts, ["The"]);
}

#[test]
fn words_come_out_in_reading_order_with_fractional_boxes() {
    let windows = vec![word("middle", 10.0, 50.0, -1.0, (0, 0, 7))];
    let tesseract = vec![
        word("second", 60.0, 10.0, 90.0, (1, 1, 1)),
        word("first", 10.0, 10.0, 90.0, (1, 1, 1)),
        word("last", 10.0, 90.0, 90.0, (1, 1, 2)),
    ];
    let mut cascade = Cascade::new(windows, tesseract, true, true);
    for i in cascade.disputes.clone() {
        let text = cascade.slots[i].word.text.clone();
        cascade.resolve(i, Some((text, 90.0)));
    }
    let page = cascade.finish(200.0, 100.0);
    let texts: Vec<&str> = page.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(texts, ["first", "second", "middle", "last"]);
    assert_eq!(page.words[0].rect, [0.05, 0.1, 0.25, 0.22]);
    assert_eq!(page.layout().text(), "first second\nmiddle\nlast");
    let lines = page.lines(1000.0);
    assert_eq!(lines[0].text, "first second");
    assert!((lines[0].size - 120.0).abs() < 0.01, "{lines:?}");
}

#[test]
fn readings_are_kept_and_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let page = OcrPage {
        words: vec![OcrWord { text: "Hello".into(), rect: [0.1, 0.1, 0.2, 0.12], line: 0, confidence: 93.0 }],
        agreed: 1,
        reread: 0,
    };
    store::save(dir.path(), "abc-12", 3, &page);
    assert_eq!(store::load(dir.path(), "abc-12", 3), Some(page));
    assert_eq!(store::load(dir.path(), "abc-12", 4), None);
    // A key that could leave the store is refused.
    assert_eq!(store::load(dir.path(), "../x", 3), None);
}

/// Runs where PDFium and the bundled Tesseract are available:
/// FOLIO_TEST_PDFIUM names pdfium.dll, FOLIO_TEST_TESSERACT the Tesseract folder.
#[test]
fn a_picture_of_a_page_is_read_and_searched() {
    let (Some(pdfium), Some(tesseract)) =
        (std::env::var_os("FOLIO_TEST_PDFIUM"), std::env::var_os("FOLIO_TEST_TESSERACT"))
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("book.pdf");
    crate::fixtures::write_pdf(&pdf).unwrap();
    let core = crate::Core::with_ocr(dir.path(), Path::new(&pdfium), Some(Path::new(&tesseract)));
    let info = core.open_book(&pdf).unwrap();
    assert_eq!(core.ocr_page(info.id, 0).unwrap(), crate::OcrOutcome::OwnText);
    // The same page as a picture, which has no text of its own.
    let bitmap = core.render_page(info.id, 0, 1275, 1650).unwrap();
    let rgba: Vec<u8> = bitmap.pixels.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    let png = dir.path().join("page.png");
    image::RgbaImage::from_raw(1275, 1650, rgba).unwrap().save(&png).unwrap();
    let picture = core.open_book(&png).unwrap();
    assert!(picture.ocr_available && picture.searchable);
    let options = crate::book::SearchOptions::default();
    assert!(core.search_page(picture.id, 0, "lamp", options).unwrap().is_empty());
    let crate::OcrOutcome::Read { words, .. } = core.ocr_page(picture.id, 0).unwrap() else { panic!("not read") };
    assert!(words > 10, "{words}");
    let hits = core.search_page(picture.id, 0, "lamp", options).unwrap();
    assert_eq!(hits.len(), 3, "{hits:?}");
    // Kept: a new core finds the reading without reading again.
    let again = crate::Core::with_ocr(dir.path(), Path::new(&pdfium), None);
    let reopened = again.open_book(&png).unwrap();
    assert_eq!(again.search_page(reopened.id, 0, "lamp", options).unwrap().len(), 3);
}

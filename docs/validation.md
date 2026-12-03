# Validation

## 0.20.1 (3 December 2026) — Browse preview loading

- The release build passed 108 Rust tests and 47 managed binding checks. Sample-only PDF inspection returned the same sample geometry without the document summary. Sample-only EPUB inspection kept section facts and deferred the whole-book word count.
- In a native timing of the three affected *Arcana Unleashed: Deadfall* PDFs at page 171, preparing all three crops took about 0.6–0.8 seconds through the old inspection path and 0.07 seconds through the new single-open sample path. This measures the rendering pipeline outside the UI.
- In Browse, all three copies showed page previews at 400% alongside a deliberately damaged PDF. The damaged card offered **Retry preview**. After replacing the test fixture with a valid PDF at the same path, Retry displayed its page on the existing card.
- The installer upgraded 0.20.0 to 0.20.1 and preserved the settings and library checksums. The Start Menu shortcut launched the installed 0.20.1.

## 0.20.0 (3 December 2026) — Browse copy groups

- The release build passed 108 Rust tests and 45 C# binding checks. The copy checks cover different file formats, labeled scans, separate editions and volumes, ordinary filters, and hidden cards.
- In a temporary watched folder with seven files, **Multiple copies only** showed three pairs and excluded a singleton volume. The mouse wheel over the group selector advanced from group 1 to 2. **Next** opened group 3 and became disabled there. Moving one file out of the last group removed that group and selected the remaining second pair without a manual refresh.
- The installer upgraded Folio 0.19.0 to 0.20.0. The settings and library checksums matched across installation. Launching from the Start Menu shortcut reopened the active book in 0.20.0.

## 0.19.0 (3 December 2026) — Watched folders and D&D catalog

- The release build passed 108 Rust tests and 43 C# binding checks. The latter cover overlapping watched roots, an unavailable root, and combining an edition filter with the usual Browse filters.
- In a temporary profile, Browse showed books from two saved folders and their subfolders. Adding a sample PDF with an identifiable D&D title displayed the catalog filter and a labeled preview without pressing Refresh. Selecting its edition showed just that book. Moving the sample out of the watched folders restored the two ordinary books and hid the catalog filter.
- The installer upgraded Folio 0.18.2 in place. Hashes of the existing settings and reading library matched before and after installation. The Start Menu shortcut launched Folio 0.19.0 and reopened the active PDF at its saved page. The configured D&D folder showed the three core rulebooks with their catalog edition and type.

## 0.18.2 (2 December 2026): Browse card actions

- Release checks passed 104 core tests, 3 ABI tests and 41 managed checks. Five new managed checks cover hiding before the result cap, rejecting a move over an existing file, preserving file contents on move, and updating the cached folder scope after moves and removals.
- In a three-PDF scratch comparison, marked the open PDF as Best copy and moved it into a subfolder. Browse kept the mark on the relocated card and the reader reopened the PDF at its new path. Hiding another card left its PDF on disk and excluded it from the next search. A second move in the packaged build retained the rendered preview and updated the folder label.
- The Recycle Bin confirmation identified the full file path, warned when the reader tab would close, and made Cancel the default. Cancel kept the file. Separate checks sent generated files on C: and D: through the Windows operation and found both in the Recycle Bin.

## 0.18.1 (2 December 2026): recursive Browse search

- The release checks passed 104 core tests, 3 ABI tests and 36 managed checks. Eight new managed checks cover folder-only and recursive discovery, the intersection of the three filters, contiguous text and wildcard matching, natural order with a capped result list, refresh, and cancellation.
- In Browse, a scratch tree contained five readable files across three folder levels. The file type list showed `.epub`, `.pdf`, and `.txt`. Combining `.pdf`, `spEll missing`, and `*guide ?.PDF` returned the one matching PDF in a subfolder.
- After adding a second matching PDF and a junction back to the root in the deepest folder, Refresh returned two distinct matches. Clearing Include subfolders returned zero matches using the same filters.

## 0.18.0 (2 December 2026)

- Release checks ran 104 core tests, 3 ABI tests and 28 managed binding checks. The new checks cover EPUB facts, PDF classification and text bounds, region pixels against the whole-page render, native-pixel cropping, and invalid region rejection.
- In a scratch library, Browse showed two Chess Results snapshots side by side at 100% and 400%. Dragging one at 400% moved both. With Move together off, dragging the first card moved that card alone. Open on the second card added its PDF in a reader tab. The PDF inspection identified 600 dpi black-and-white scans with OCR text and a 300–600 dpi range over 20 sampled pages.
- File > Browse > Find books in a folder… opened the folder picker in the reader's directory. Searching the Chess Results folder for `chess results 197?-*.PDF` returned the three expected PDFs. The scratch library still contained just the book opened in the reader.
- The managed boundary returned native sizes of 3624 × 5412 px for the 600 dpi Chess Informant DjVu and 1988 × 3056 / 3057 px for page 10 of the two JPEG comics. All three rendered 600 × 600 regions. Managed preview calls for these books and the Word and OpenDocument editions left the test library empty.
- The per-user installer registered version 0.18.0 for uninstall. The Folio Start menu shortcut pointed to the installed executable, which launched and opened a PDF in a scratch library.

## 0.17.0 (2 December 2026): Browse, format in title and status bars

- Core test: a previewed EPUB is not added to the recent list and has no position; its text sample is plain text from a document of the book; a long sample ends at a word. Binding check: 24 (new: a previewed EPUB gives a text sample).
- Release build, scratch data folder. The title bar read "Chess Results, 1971-1974 (PDF) - Folio 0.16.0" (the version then) and "… (Word) - …" and "… (OpenDocument) - …" for the others; the status bar "PDF · Page 3 of 473".
- File > Browse > Books of this type in this folder, from one of three Chess Results PDFs (104–123 MB, 404–473 pages): three cards, page 10 of each at 100%, sharp enough to read the tables and scrollable to the rest of the page; the status bar "3 books · PDF books in output · page 10 of each at 100%". The first version drew whole pages shrunk into small cards; changed to 100% and larger at Ian's request, to judge print quality.
- Books with this name in this folder, from the Lc0 report as DOCX: the DOCX and ODT side by side, each with a text sample from section 8 of 8, title and author; clicking the ODT card opened it in a new tab. Browsing added nothing to the recent list (two entries, the books opened in tabs).

## 0.16.0 (2 December 2026): actual size one page at a time

- Release build, the 473-page PDF of chess tables, two pages, Actual size. In a 2400 × 1600 window the pair filled one screen, centred, with no part of the next pair showing and no scroll bars; in full screen the same at full size. Real input through `mouse_event` and `SendKeys`, the status bar read after each: wheel down twice 36–37 → 38–39 → 40–41; wheel up 38–39; tilt right 40–41; tilt left 38–39; six touchpad-sized steps of 20 together moved one pair, 40–41; Down 42–43; Page Up 40–41; Space 42–43; Right 44–45. Reopened, the book came back at 44–45, snapped.
- Switching to Fit width brought back free scrolling and the scroll bar: one wheel notch moved part of a pair.

## 0.15.1 (2 December 2026): actual size in a window

- Reported: two pages at actual size fitted in full screen but scrolled in a window. The book's saved zoom was 1.0, a fixed 100%; at 200% display scaling full screen gives about 1920 × 1080 for the pages, the window with its panes much less.
- Release build, scratch data folder, a 473-page PDF of chess tables in a 2400 × 1600 window with the Contents pane: Two pages on, View > Actual size showed pages 10–11 whole at 60%; in full screen the same pair filled the height at full size.
- Core test: a saved zoom of -2 is kept; other negative values still become -1.

## 0.15.0 (1 December 2026): OCR

- Rust tests: 101 in the core (new: words both engines read alike are settled and the rest disputed, a Windows-only word below a Tesseract line gets a line of its own; a re-reading matching either engine wins, otherwise the surest reading with Windows at 60; a speck only Tesseract saw is dropped when re-reading finds nothing; reading order and fractional boxes; readings kept and found again, a key that could leave the store refused; Tesseract TSV parsed; end to end with PDFium and the bundled Tesseract: a PDF page with text is not read, the same page as a PNG has no text until read, then "lamp" is found three times, and a new core finds the reading in the store).
- Binding check: 23 (new: a PDF page with text is not read by OCR).
- `folio ocr` in release on real pages: a clean 1275 × 1650 render, 276 words, all agreed, 1.4 s; a 600 dpi Chess Informant DjVu page 222 words (163 agreed, 59 re-read) in 5.8 s, a page of chess notation 292 words (61 agreed, 250 re-read) in 12.3 s; a comic page 356 words (241 agreed, 125 re-read) in 8.5 s. Before the confidence filters, art on the comic page gave junk lines ("= | “>", "Sy /"); the stored confidences separated them (13–55 against 85–97 for text), and the filters removed them. Cyrillic text is misread: Tesseract reads English only and Windows OCR had only en-US.
- Found and fixed while testing: picture pages were read at 300 dpi from their 0.75-pt pixels, about 4× their own size, where Tesseract read nothing (now their own size); Tesseract's `tsv` config file was not shipped, so it printed plain text (now set with `-c`); a relative Tesseract folder broke once Tesseract ran in its own folder (now made absolute); the MSBuild copy of Tesseract's files batched over every `None` item (now qualified metadata).
- Release build of the app with a scratch data folder, the Chess Informant DjVu: pages around the reader's place were read in the background (status bar "Reading text on page 7…"), and a search for "Encyclopaedia" found it on page 1 and page 5 with the match marked on the scanned word. The debug core is too slow for this (40 s for a 600 dpi page).

## 0.14.0 (1 December 2026): export

- Rust tests: 12 for export (new): the Word fixture to Markdown keeps front matter, headings, bold and italic, bullet and numbered lists, a table, the picture (written to `out_files/`) and the link, and Folio reopens the Markdown with its headings; to Word, every part is well-formed XML, the picture is embedded, and Folio's own Word reader opens it with its title, headings, emphasis and picture; to text, CRLF lines, underlined headings and link addresses; an EPUB in reading order; a book without text is refused and no file is left; forgiving HTML (misnested emphasis, unclosed paragraphs and items, `ol start`, nested lists, `pre`, tables with header cells, script skipped, blockquote); paragraphs and mended hyphens from page lines, a paragraph carried over a page, running page numbers dropped, headings from Contents and from larger type.
- Binding check: 22 (new: an EPUB exports to Markdown; an export without a format is InvalidArgument).
- Real files with `folio export`: a 31-page DOCX and its ODT (headings, tables) in 1–4 ms each; a 20-page PDF without an outline in 35–50 ms, its title, numbered sections and subsections found as 13 headings from type size, page numbers dropped. A 179-page DjVu without a text layer and a CBZ comic were refused as having no text.
- Microsoft Word opened every exported .docx without a repair prompt: the Word fixture (1 table, 1 picture, 1 hyperlink, 3 list paragraphs, 4 headings), the EPUB fixture, the DOCX above (2 tables) and the PDF (13 headings).
- Debug build: File > Export… opened the save dialog with the book's title and folder and Markdown first; saving wrote the file and showed "Exported" with Show in folder.

## 0.13.1 (1 December 2026): stability

- Fuzzing with the release `folio` CLI: seed books in every format (the generated fixtures, Pillow-made PNG, JPEG, GIF, WebP, BMP, LZW/G4/palette TIFF, a CBZ with ComicInfo.xml, FB2, text, HTML, Markdown, a Windows CHM and a real ODT), each truncated at 5, 30, 60 and 95 % and corrupted 57 times (1 to 64 bytes set to 0, 255, random or a flipped bit; for ZIP packages also one member truncated or corrupted and the archive rebuilt). About 2,100 files, each run through `info`, `contents`, `search`, and `render` of pages 1 and 3 with a 30 s limit: no panics, crashes or hangs.
- Opening, with a warm file cache: two real CBZ comics (30 and 43 pages, 58 and 133 MB) 35–50 ms, a 179-page DjVu 5 ms, a DOCX 10 ms. The first open after the files were written took 400–700 ms, all of it disk reads.
- Comic redraws: the page cache held one decoded page, so after a zoom the pages around the reader were decoded again (75–85 ms each for 3000 × 4600 JPEG pages). With RGBA pages kept within 192 MB, a redraw takes 12 ms.
- New core test: a paged book whose drawing panics returns `Internal` with the panic's message and file, is closed, and says it stopped when asked again, while another open book still reads and its position still saves.
- Debug build with a scratch data folder and a leftover `reopening` file: the two books in `ui.json` were not reopened, the "Folio closed unexpectedly" InfoBar showed, and "Reopen books" opened both in their tabs. The marker was written as they reopened and was gone 20 s later.

## 0.13.0 (30 November 2026): TIFF

- Rust tests: 81 in the core (new: a three-directory TIFF with a thumbnail gives two pages, 300 dpi grey at 72 × 144 pt and RGB without resolution at 0.75 pt a pixel, drawn the right way up; a palette page drawn through its ColorMap; bilevel, 2-bit palette, CMYK and planar 16-bit RGB conversions; short data refused), 3 at the ABI; clippy clean.
- Files written by Pillow from a 1038 × 1392 cover, drawn with `folio render` at 519 px and compared with the cover at that size (mean difference per channel, of 255): JPEG-in-TIFF YCbCr 2.8/1.9/2.1; LZW palette (64 colours) 2.7/2.0/2.6; Deflate CMYK 2.4/1.6/1.8; PackBits grey 1.8; three-page CCITT G4 at 600 dpi, each page (upright, turned, mirrored) 9.7 against the thresholded cover (edge smoothing), none inverted.

## 0.12.0 (30 November 2026): images

- Rust tests: 78 in the core (new: a PNG opens as one page titled by its file name, at 0.75 pt a pixel, and draws; a damaged .jpg is refused as damaged; a JPEG named .cbz is detected as an image; the installer's `Extensions` array matches `FORMATS` exactly), 3 at the ABI.
- Before the change, Explorer's Open with for a .png next to a .djvu of the same name did not list Folio, which was correct then: Folio did not read images. For the .djvu, the handler list Explorer uses (`BHID_EnumAssocHandlers` on the file) gave IrfanView, Folio, calibre, the calibre viewer and Chrome.

## 0.11.1 (30 November 2026): faster DjVu and comic pages

- A 600 dpi DjVu book (179 pages of 3624 × 5412 bilevel scans): decoding a page with djvu-rs took 25–75 ms, but resizing it to the 2600 px it is shown at took about 620 ms with the image crate's Catmull-Rom. Page and comic resizing now go through `scale::resize_rgba` (fast_image_resize, SIMD): 36 ms for that page. `folio render` at 2600 px, including PNG writing: 0.88 s before, 0.33 s after; a comic page at 2600 px 1.28 s before, 0.76 s after (mostly PNG writing).
- Output compared with the previous renders: mean difference 0.12 of 255 (DjVu page) and 0.09 (comic page).
- Unit tests: a flat colour stays the same at smaller and larger sizes; transparent pixels do not darken opaque neighbours.

## 0.11.0 (30 November 2026): tabs, Default apps

- Debug build with a scratch data folder: a comic, a DjVu book and a Word document opened from three launches each came up in its own tab, the newest selected. Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down and Ctrl+Page Up moved one tab each, with focus in a paged book. The Word tab, opened while another was selected, showed its pages and Contents when selected.
- Restoring: `ui.json` kept the tabs in order and the selected one; on restart all came back with the saved one selected. Before the fix in this release, a Word or ODT tab restored in the background stayed blank ("Opening…") when first selected, because its WebView2 page had started while collapsed; views are now made on first show, and a restored ODT tab selected from a second launch showed its pages.
- The tab strip's own accelerators (Ctrl+F4, Ctrl+Tab, Ctrl+Shift+Tab, scoped to the strip) are cleared so a key moves one tab, not two.
- Release installer (`build.ps1`: tests, binding check 20, publish, setup), installed over 0.10.1 silently: 0.11.0 in place, Start entry present, `HKCU\Software\RegisteredApplications\Folio` pointing at `Software\IanRastall\Folio\Capabilities` with all 35 extensions under `FileAssociations` (`Folio.Book`), plus `OpenWithProgids` and `SupportedTypes` as before. `ms-settings:defaultapps?registeredAppUser=Folio` opened; its page was not captured (the Settings window does not render to PrintWindow).

## 0.10.1 (29 November 2026): Open with for every extension

- The installer lists Folio in Explorer's "Open with" for .pdb (PalmDOC), .text and .xht as well, so every extension Folio reads is listed (35). Checked in the registry after installing.

## 0.10.0 (29 November 2026): two pages, right to left

- Rust tests: 75 in the core, 3 at the ABI; binding check 20. New tests cover:
  - ComicInfo.xml `Manga` (`YesAndRightToLeft` reads right to left; `Yes` does not);
  - a book's two-page and direction choice kept across reopening, and cleared again;
  - the same through the ABI from C#.
- In the published build, on *Amazing Spider-Man* 1004:
  - Two pages, right to left: "Pages 2–3 of 30" on one row, page 2 on the right and page 3 on the left (checked against the archive's images).
  - Left to right: the same pages swap sides, and the saved place (pages 2–3, fit page) is restored.
  - Around the double-page spread (page 25), page 24 has no partner and stands alone at the pair height, and the spread fills the width on its own row.

## 0.9.1 (29 November 2026): fit each page

- Two comics with one landscape spread each among portrait pages (*Amazing Spider-Man* 1004, *Batman 2026 Annual*), in the published build:
  - Fit width: the portrait page before the spread and the spread itself span the same width (78% and 39% zoom shown for each).
  - Fit page: each portrait page fits the height, and the spread fits the width.
  - A saved place (page 24, fit page) is restored on that page.

## 0.9.0 (29 November 2026): search in XPS

- Rust tests: 73 in the core, 3 at the ABI; binding check 19.
- The generated XPS document now has two lines of text in an embedded Windows font. One line takes its widths from the font, the other from `Indices`, inside a canvas moved by a transform. A match's box is checked against the expected position to within a pixel. A double-click selects the word.
- New unit tests cover:
  - `Indices` clusters (ligatures, advances with and without glyph indices);
  - transform composition;
  - part names relative to a page;
  - restoring obfuscated fonts.
- The word layout DjVu uses moved to `formats/words.rs` unchanged. Its tests pass, and it now uses exact character spans where a format gives them.
- Real files:
  - **The 8-page XPS written by WPF:** 108 matches for "lazy dog" and every "chapter" on page 5 sit exactly on the words. Its fonts are obfuscated.
  - **The 3-page OpenXPS from the Microsoft XPS Document Writer:** it has obfuscated, subset fonts and advances only where they differ from the font's. A first check showed boxes short of the word ("Writer" in "Writer." stopped before its last letter), because a part of a word was measured as an even share. Words now keep each character's span, and "page", "pen" inside "opens" and "OpenXPS", and "Writer" sit exactly on the text.
- In the app (published build): "lazy dog" in the WPF XPS lists 108 matches on 8 pages, and the page marks each one on the text with the current one outlined.
- Not tested on real files: XPS with right-to-left or sideways text, or with transforms from remote resource dictionaries.

## 0.8.0 (29 November 2026): search in reflowable books

- Rust tests: 70 in the core, 3 at the ABI; binding check 19. New tests cover:
  - reading a document's body text by the shared rule (head, script, style and template left out; comments, CDATA, named, decimal and Windows-1252 numeric references; soft hyphens; collapsed white space; a document without a body tag);
  - match counting with match case and whole words;
  - one-character case folding;
  - searching every section of an EPUB through `Core`, and through the ABI from C#.
- The core and the reader page agree on every section, checked with `tests/search_agreement.py`, which runs the search code of `reader.js` in headless Edge. Books and files checked (0 sections differ in each):
  - Kindle: *Pride and Prejudice* (65 sections, 7,857 matches for "the") and *Alice* (match case).
  - CHM: 7-Zip (the whole word "archive", and "the"), IrfanView (whole word), the Spanish ChessTool help ("de la", across tags) and the Polish FastStone help.
  - Word: the Leela report and the stack reference (whole word). OpenDocument: the Leela report (a phrase).
  - RTF: a Dell licence.
  - Generated: FB2, EPUB 2 and 3, and MOBI.
  - Hand-written edge cases in HTML (entities, `noscript`, scripts, templates, `<br>`, attributes containing ">"), plain text (no-break spaces, soft hyphens) and Markdown (code, tables, footnotes, inline HTML).
- In the app:
  - *Pride and Prejudice*: "Darcy" (418 matches in 50 sections) opens at the first match after the reading place, with every match on the page marked and the current one underlined.
  - Find previous steps back across a section, then wraps to the book's last match (section 63, page 3).
  - A whole-book search takes about 2 s in a Debug build.
  - The Leela DOCX in the published build: "Leela", 26 matches, listed under Contents headings.
  - No differences between the page's and the core's counts were logged during testing.

## 0.7.0 (29 November 2026): Word, OpenDocument, RTF and CHM

- Rust tests: 66 in the core, 3 at the ABI.
  - Generated Word, OpenDocument and RTF documents are each read end to end. The tests cover title and author, headings in Contents with the documents split at chapter level, and bold and italic. They also cover alignment, bulleted and numbered lists, a table with a spanned cell, a picture with its width, an external link, a link to a bookmark in another document and a footnote. The Word test also checks that a tracked deletion is left out.
  - The RTF test also covers Windows-1252 bytes, Cyrillic bytes in a font's character set, a `\u` surrogate pair, hidden text, superscript and a skipped header.
  - A password-protected OpenDocument, a protected Office file and a Word 97–2003 file are each refused with their own message.
  - Word, OpenDocument and RTF files are recognised by their content when they have another extension.
  - CHM tests cover sitemap parsing (nesting, groups without pages, comments, `ms-its:` links), `#SYSTEM` records, page decoding and locale code pages.
- Real files:
  - Word: a 52 KB technical reference (numbered sections, tables, 27 Contents entries) and a 3.7 MB book of chess crosstables. The book's document part is 142 MB; it opens in about 2.4 s with 2,330 Contents entries in 37 documents.
  - OpenDocument: a 42-heading report with one title heading above its chapters. It is now split into 9 documents at chapter level, and its language comes from the default style.
  - RTF: licence agreements written by Word (Dell, ChessBase, Microsoft Speech), with their title and author.
  - CHM: 7-Zip, IrfanView, the Spanish ChessTool PGN help, a Polish FastStone help (Windows-1250) and a Windows MMC help.
- Fixed while testing:
  - A numbered list straight after a bulleted one was merged into it.
  - The Polish Contents showed `&iquest;` for "ż". Latin-1 entity names are now read through the help file's code page.
  - Tables had no borders.
  - An item holding only a sub-list showed an empty bullet.
  - A lone title heading kept the whole text in one document.
- Not tested on real files: DOCX with endnotes or strict OOXML, flat FODT, RTF with pictures or footnotes, and CHM with a non-Latin title.

## 0.6.0 (29 November 2026): DjVu and XPS

- Rust tests: 52 in the core, 3 at the ABI. A generated two-page DjVu book (bundled, with title, author, bookmarks and a text layer of word boxes) is recognised by content under another extension, read end to end, drawn at half and 1.5× size with its words in place, searched across words and lines, and selected by word. Text-layer search and selection, bookmark targets, the drawing-size rule and the indirect-file folder rule have unit tests. A generated XPS document (outline, link targets, core properties) is recognised as a ZIP with a `.fdseq` part, read, and drawn by Windows at half size, pixel-checked on both pages.
- Real DjVu books (scans from a personal library): a 179-page scan without a text layer opens, draws and is correctly not searchable; three OCR'd scans of 230–350 pages open in under 0.1 s, one with 18 bookmarks in Contents, and searching for "Kasparov" found 11 and 30 matches in two of them in about 0.1 s each, highlighted on the word.
- djvu-rs draws a page's image exactly only at its own size, half and twice it: at other sizes the image drifted by up to about 2.5% from its own text layer (seen as search highlights beside the words), and at a quarter and below strokes thickened. Folio now draws at those sizes only and resizes itself; renders at 200–3500 px wide match the page drawn at its own size and resized (mean difference under 2 grey levels).
- Real XPS and OpenXPS: an 8-page XPS written by WPF's XPS writer (Georgia text) and a 3-page OpenXPS printed through the Microsoft XPS Document Writer (text, a filled ellipse) open and draw with their fonts in the app.
- In the app: DjVu Contents, search highlights, double-click and drag selection; XPS paging and the "no table of contents" note.
- Not tested: indirect (multi-file) DjVu on real files, DjVu with page rotation, XPS files with an outline from other producers.

## 0.5.0 (29 November 2026): Kindle books

- Rust tests: 43 in the core, 3 at the ABI. The new tests cover PalmDOC decompression (literals, back references and space pairs), trailing entries, variable-width numbers, and base 32. They check that anchors resolve from positions (id, aid, start of part), and that `kindle:embed`, `kindle:flow` and `kindle:pos:fid` are rewritten. A generated legacy MOBI book is read end to end: Windows-1252 text, the page-break split, `filepos` links across documents, a `recindex` image, and guide-based Contents. Kindle DRM is refused with the scheme named.
- Real KF8 (AZW3) books from Standard Ebooks, *Pride and Prejudice* (65 parts) and the illustrated *Alice's Adventures in Wonderland* (21 parts, 6 MB):
  - Titles, authors and languages are read.
  - All 85 Contents entries point at ids that exist in their parts.
  - No `kindle:` links are left in any part.
  - In the app, the book's own CSS (justification, hyphenation) and the illustrations show, and the title page and chapters page normally.
  - A first look showed broken images: converted books keep `srcset` pointing at the publisher's original files. `srcset` is now dropped.
- Also fixed: a test copy of Folio started with `--data` now runs as a separate instance. Before, it handed its book to the reader's own Folio.
- Not tested on real files: legacy MOBI and joint MOBI/KF8 books (Project Gutenberg was down for maintenance), HUFF/CDIC-compressed books, and Kindle DRM, Topaz and KFX files.

## 0.4.0 (29 November 2026): FB2, comics, text, HTML, Markdown

- Rust tests: 38 in the core, 3 at the ABI. The new tests cover:
  - Decoding: BOM, UTF-8, Windows-1252 guessed, and declared Windows-1251.
  - The in-memory book: memory then folder, and nothing outside the folder (`..`, drive and root paths refused).
  - Text: a Gutenberg header with title, author and language; chapters; hard-wrapped lines joined, with hyphenation mended; verse kept; a file of one paragraph per line, split into documents; heading recognition, including a caption's closing line and signatures in capitals; and underscore italics.
  - Markdown: nested contents with unique anchors, tables, and images from the folder. HTML: title, author and language.
  - FB2 in Windows-1251: Cyrillic author, sections and nesting, epigraph, poem, a note link across documents, the cover image, well-formed XHTML, and zipped FB2.
  - CBZ: natural page order, ComicInfo title and writer, and transparency over white paper. CBT, and an archive without images refused.
- CLI on real and generated files: a 12-page comic packed as CBZ (7-Zip), CB7 (7-Zip), CBR (WinRAR) and CBT (tar) all open with 12 pages in order. *Pride and Prejudice* (Project Gutenberg, illustrated) gives exactly its preface and Chapters I to LXI. A real Markdown guide gives its nested contents. A real HTML page opens.
- In the app (debug build): a CBR comic, an FB2 book in Windows-1251 with a cover, *Pride and Prejudice* as text, and a Markdown guide, each shown with its Contents pane.
- Not tested: real-world CBR and CB7 comics (only generated ones), very large comics, and FB2 files from other sources.

## 0.3.0 (29 November 2026): PDF search and selection

- Rust tests: search on the fixture PDF finds the three matches of "lamp" on page 1. The match rectangles fall where the text is drawn, and the context includes the surrounding words. Match case and whole words exclude what they should, a blank query finds nothing, and an absent page is an error. Selection by drag returns exactly "lamp", by double-click the whole word, and from the margin the nearest word on that line. Search and selection also go through the ABI.
- C# binding check: search with rectangles and context, and word selection, through the managed interop.
- In the app (debug build, driven by UI Automation and a short mouse script):
  - "boathouse" in the 240-page test PDF: 900 matches on 240 pages. The view jumped to the first match at the reader's page (143), with matches highlighted and the current one outlined, and the status bar showed "Search completed".
  - Real book, Knuth's Volume 2 (783 pages): "random" found 1,132 matches on 317 pages in 4.7 s, while the page view kept drawing.
  - A double-click selected "boathouse", and a drag along a line selected "By morning the ri". Edit > Copy put exactly that text on the clipboard.
- Not tested: Edit > Copy from an EPUB-style book's selection, and search in very large (several thousand page) PDFs.

## 0.2.0 (29 November 2026): two kinds of book, DRM named

- Rust tests: 27 pass (24 in the core, 3 at the ABI), run in parallel three times. They cover the format list (one entry per format, stable keys), detection by content before extension (an EPUB named .pdf and the reverse), and a message for unknown files that names the supported formats. They also check DRM recognition: Adobe (rights.xml, and an EBX_HANDLER PDF through PDFium), Readium LCP, Apple and unknown encryption each give `ErrorKind::Drm` with the scheme, while font obfuscation still opens. Through the ABI, `ListFormats` and a DRM error carry their scheme. Running tests in parallel showed that two PDF engines in one process crash PDFium, so the engine and book ids are now process-wide.
- C# binding check (15 checks): Adobe EPUB and PDF refused as DRM with the app named, layouts and format names reported, and the format list.
- In the app (debug build): an Adobe EPUB and an LCP EPUB show "This book is protected by DRM" with the scheme, the app to use and "Open with another app…". The button opens Windows' Open with dialog; it now runs on its own thread so the window keeps drawing. A PDF and an EPUB still open and page as before.

## 0.1.0

What was tested for Folio 0.1.0, on 29 November 2026, on Ian's machine (Windows 11 Pro 26300, x64, 150% display scale).

## Automated (every `build/build.ps1`)

- `cargo fmt --check` and `cargo clippy --workspace --all-targets -D warnings`: clean.
- Rust tests: 21 pass, including real PDFium rendering (`FOLIO_TEST_PDFIUM`). They cover the library (positions survive reopening and case changes, moved books keep their place, clearing the recent list keeps positions, a damaged or newer `library.json` is never overwritten, positions are sanitized, the oldest entries are pruned past 2000). They also cover EPUB 3 with a nav document, EPUB 2 with an NCX and DTD, percent-encoded and differently cased references, non-linear spine items, DRM refused, font obfuscation accepted, and non-EPUB input. For PDF they cover metadata, page sizes including landscape, outline destinations both direct and through GoTo actions, and rendering size and range checks. ABI round trips cover malformed input, typed errors and bitmap layout.
- C# binding check (`tests/Folio.BindingCheck`): 13 checks through the same managed interop the app uses. Opening, resources, positions, rendering, errors, DRM, the recent list, and 32 concurrent calls.

## Real books

- `folio info` over 15 EPUBs from Ian's library (Project Gutenberg, publisher and self-published books): all open, with titles, authors, spines and contents.
- 8 PDFs from 124 to 783 pages: all open with outlines and metadata; a page renders correctly.
- Anna Karenina (Gutenberg EPUB, 37 spine items, 251 contents entries) read in the installed app. It paginates, its contents tree builds by part and chapter, and a contents entry jumps to its chapter heading inside a long spine item.

## In the app (driven through UI Automation, checked by window captures)

- EPUB: page turns, crossing into the next section and back to the last page of the previous one, text size changes re-paginating in place, a contents entry with a fragment, internal and external links (in the reader page), and the reading theme on the window color.
- PDF: page turns, an outline jump to page 121, end of book (page 240 rendered), fit page, zoom in and fit width, all with correct status.
- Position restore after closing and relaunching: PDF page 143 of 240 and EPUB page 6 of 14 at 20 px text both came back exactly.
- A second launch with a book hands it to the running instance.
- A DRM book shows "The book could not be opened" with the reason; the previously open book is not lost.
- Empty state with the recent list and progress; Settings window with Theme, Accent color, EPUB font, text size, two-page layout and reopen-last-book.

## Installer

- Silent install of `Folio-0.1.0-win-x64-setup.exe`: Start entry **Folio** at the top level, uninstall registration (version 0.1.0), "Open with" entries for `.pdf` and `.epub`.
- Launched from the Start shortcut: the installed `Folio.exe` runs and opens a real EPUB.
- Upgrade in place: `library.json` unchanged.
- Uninstall: app, Start entry and file registrations removed; `%LOCALAPPDATA%\folio` (library and settings) kept.
- Reinstall and launch from Start: the last book reopened at the same page.

## Not tested

- A clean machine without the development toolchains (the installer is self-contained for .NET and the Windows App SDK; WebView2 comes with Windows 11).
- Screen readers and keyboard-only use beyond the shortcuts above; light theme and contrast themes were not reviewed by capture.
- Right-to-left and vertical EPUBs (they open, but pages advance left to right), fixed-layout EPUBs, and EPUBs that rely on scripts.
- Password-protected PDFs (refused with a message), PDF text selection and search (not implemented).
- The installer is not code-signed.

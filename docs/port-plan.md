# Port plan: Jupiter Folio to Titania

Source: `D:\jupiter\folio` at 0.20.1 (Rust core, WinUI shell). Target: this repository, built on the Titania stack. The port redesigns the shell against `design-specs/style.md`; it does not translate the WinUI screens one for one. The behaviour described in the Jupiter readme is the parity target.

## Decisions (8 December 2026)

| Question | Decision |
| --- | --- |
| DjVu | A DjVu decoder written in C++ in `core` (ZP coder, BZZ, JB2, IW44, INFO, NAVM, TXTz/TXTa), kept MIT. No djvulibre. |
| Identity | New Titania identity from the template: AppUserModelID `Titania.Folio`, AppId `132E2E8F-33D4-40FB-B4F1-17F04C8F19F1`. Jupiter Folio is uninstalled by hand. Its `%LOCALAPPDATA%\folio\library.json` (positions) and `ui.json` (settings) are imported once. |
| Reflowable layout | litehtml (BSD, vcpkg) lays out each XHTML document; Folio paginates it and draws it with `QPainter`. No web view. |
| Delivery | Install on Ian's machine at the end of every phase, from the first. |

## Library choices

| Need | Jupiter | Titania |
| --- | --- | --- |
| PDF | PDFium through libloading | PDFium DLL, pinned by SHA-256, as in dnd-librarian (`cmake/Pdfium.cmake`); recorded in `docs/titania-exceptions.md` |
| ZIP, TAR, 7z, RAR | zip, tar, sevenz-rust2, unrar | libarchive (vcpkg) |
| Images, TIFF, WebP | image, tiff, fast_image_resize | Windows Imaging Component in `core` (PNG, JPEG, GIF, BMP, TIFF with G4/LZW/palette/CMYK, WebP); own Catmull-Rom resize |
| XML | roxmltree | pugixml |
| Text encoding | chardetng, encoding_rs | uchardet plus `MultiByteToWideChar` code pages |
| Markdown | pulldown-cmark | md4c |
| CHM | libchm (Rust, MIT) | Own ITSF/LZX reader in `core` (chmlib is LGPL) |
| XPS | Windows XPS OM and rasterizer | Same COM APIs from C++, one worker thread per book |
| OCR | Windows.Media.Ocr, tesseract.exe | C++/WinRT `Windows.Media.Ocr`; bundled `tesseract.exe` run by `services` with `QProcess` |
| Fonts (XPS text) | ttf-parser | Own `hmtx` reader |
| JSON | serde_json | nlohmann-json |

## Phases

Each phase ends with both presets passing, the installer built, `installer\test.ps1` passing, Release timings in `HANDOFF.md`, an install on Ian's machine and a pause.

1. **Paged books.** Core: format list and detection, DRM recognition, library and positions (with the Jupiter import), the paged-book interface, PDF (render, outline, text search and selection), images and TIFF through WIC, comics through libarchive with ComicInfo.xml. Shell: main window with tabs, Contents and Search panes, a page view with fit width, fit page, Actual size (snapped rows), zoom 25–800%, two pages and right to left, Go to page, the status bar, Open, recent books, drag and drop, reopen last session and the crash guard, single instance with a named pipe, Settings. CLI: info, contents, render, search.
2. **Reflowable books.** Core: the reflowable-book interface (spine, resources, contents), EPUB 2 and 3, text (encodings, Gutenberg, chapters), HTML, Markdown, FB2. Shell: litehtml container, pagination into one or two pages, text size and font, links, search with marked matches, selection and copy.
3. **Converted documents and Kindle.** The composer, DOCX, ODT/FODT, RTF, CHM, MOBI/AZW3/KF8 and PalmDOC.
4. **DjVu and XPS.** The DjVu decoder with text layer and bookmarks; XPS rendering, outline and text layout; the shared word layout.
5. **OCR and Export.** The two-engine cascade and its store; reading as you go and Read text of all pages; Export to Markdown, plain text and Word.
6. **Browse.** Folder index and search, snapshots with zoom and Move together, card facts, Best copy, Move, Recycle and hide, watched folders, the D&D catalog, multiple copies groups.
7. **Finish.** File associations in the installer for every format, Default apps registration, the remaining keyboard map, measurements against the Jupiter numbers, readme and handoff.

# Handoff

Porting Jupiter Folio (`D:\jupiter\folio`, 0.20.1) to Titania. The plan, decisions and phases are in [docs/port-plan.md](docs/port-plan.md).

## 8 December 2026 · 0.21.0 · phase 5, Browse

- File > Browse opens a window of its own that shows candidate copies side by side, as in Jupiter: Choose books…, Books of this type in this folder, Books with this name in this folder (both need an open book), Find books in a folder… and Watched folders (Settings opens if none are set). At most 300 books are shown.
- Each card has a 600 × 600 snapshot of page 3, page 10 or a random page (Other random pages draws others), or a sample of the text of a reflowable book. Zoom is 100–400% or Native pixels from the command row or Ctrl+wheel; dragging moves around the page. With Move together, zoom and position follow on every card, at the same place on each page. Only cards on screen are redrawn, at the screen's pixel density, one book at a time.
- Under the snapshot: the name, the D&D catalog title and edition when the file name matches one, Best copy, the facts that tell copies apart (folder, size, dates, format, page kind, producer, version, page size, size per page; for EPUB its version, identifier, pictures, fonts and sections), Book details, and Open, Mark as best copy, Move…, Send to Recycle Bin… and Remove from this comparison.
- Move and Recycle Bin are in the new `services` target (`MoveFileExW` that never replaces a file; `IFileOperation` to the Recycle Bin on its own thread). The Recycle Bin asks first, with Cancel as the default, and says when the book's reader tab will close. A moved book open in a tab is reopened at its new path; one sent to the Recycle Bin closes its tab. File operations wait for the preview being made, so no book is open while it moves.
- The folder panel (folder and watched folders): Include subfolders, Refresh, Change folder…, File type, Any of these words, Specific string (with `*` and `?`), Search, the D&D catalog editions found, Multiple copies only (groups by catalog entry or by file name with copy and scan suffixes removed) with Previous, a list of groups and Next (the wheel steps through them). The index is built on a worker; unreadable subfolders are counted and reported.
- Watched folders are set in Settings > Watched folders (Add folder…, Remove folder). While Browse shows them, a change notification on each folder refreshes the index within a second.
- The core bridge gains `fc_inspect_book`, `fc_render_region`, `fc_sample_text` and `fc_match_catalog`.

### Tests

Both presets: 10 of 10 pass. `core.cpp` adds the facts, a drawn region and a text sample of the fixtures and a D&D catalog match. `viewmodels.main` (20 cases) adds the folder index (natural order, words, patterns, file types, copy stems, unreadable folders), Browse showing, marking, hiding, zooming with Move together and moving a file, and a folder search with copy groups. `app.smoke` also opens three books in Browse and waits for their cards to be drawn.

### Delivery

`installer	est.ps1` passed (the installed app runs its smoke test, now with Browse, without the Qt SDK on PATH). The phase 4 install was removed, then `FolioSetup.exe` (37.4 MB) installed silently, and Folio started from the Start shortcut.

## 8 December 2026 · 0.21.0 · phase 4, OCR and export

- Scanned pages (PDF pages without text, DjVu without a text layer, comics, TIFF and pictures) are read by OCR in the background, as in Jupiter: once the reader has stayed on a page for 0.8 s, that page, the next two and the one before are read, one at a time. The core's cascade is unchanged (Windows OCR and Tesseract, disputed words re-read at twice the size with the best English model) and keeps each page's reading, so a page is read once. Read text of all pages (Book menu) reads the whole book from the reader's place on. The status bar says "Reading text on page 12…" or "Reading text: 40 of 179 pages". Settings > Reading turns the reading as you go off. If no engine can run, a strip says so once and nothing more is read.
- Pages are read on a worker that is never joined (`DetachedQueue`), so closing a tab or quitting Folio never waits for a page being read; the page finishes on its own and its reading is kept.
- File > Export… (Ctrl+E) writes the book's text as Markdown, plain text or Word, offered in the book's folder under its title, with the type used last first. Without an extension the type used last is added. A strip says when it is written, with Show in folder (the shell selects the file), or why not.
- The core bridge gains `fc_ocr_page` and `fc_export_book`.
- Tesseract 5.4.0 (UB Mannheim build) and its English models are fetched at configure by `cmake/Fetch-Tesseract.ps1`, moved from Jupiter with the same pins, into `build\tesseract`, and copied to `bin\tesseract`. Setup installs the folder and the licences of the DLLs Tesseract loads in `licenses\tesseract`. Unpacking needs 7-Zip and MSYS2's `strip`.
- titania-ui 0.4.0 (pushed with its tag): Setup's `-Files` may name a folder of `bin`, installed at the same relative path, and `-Notices` a folder of licences. Folio pins v0.4.0 and configures from GitHub without an override.
- The core starts `tesseract.exe` itself, as in Jupiter: it is a step of the OCR algorithm, isolated in a process so a crash in it cannot reach the app. The stack standard (§1) now allows a core to run a helper program it ships with; `services` keeps the child processes and downloads the user starts or sees.

### Tests

Both presets: 10 of 10 pass. `core.rust` now runs the OCR test with the bundled Tesseract. `core.cpp` adds the OCR outcome of a page with its own text and export of the EPUB and PDF fixtures in all three types. `viewmodels.main` (16 cases) adds a picture of a page opened as a book, read by OCR through `OcrReader` and found by search, its export as text, and export by extension with the type remembered and a failure reported.

### Delivery

`installer\test.ps1` passed (the installed app runs its smoke test without the Qt SDK on PATH). The phase 3 install was removed, then `FolioSetup.exe` (37.3 MB, larger by the Tesseract folder) installed silently with `tesseract\bin\tesseract.exe` and 26 licences in `licenses\tesseract`. The installed CLI read page 8 of the scanned DjVu (644 words, a page of notation) in 10.7 s, and Folio started from the Start shortcut and reopened the last session.

## 8 December 2026 · 0.21.0 · phase 3, reflowable books

- Reflowable books (EPUB, and the formats the core serves the same way: Kindle, Word, OpenDocument, RTF, CHM, FB2, plain text, HTML and Markdown; the MOBI, DOCX, ODT, RTF and EPUB 2 fixtures were laid out) are laid out by litehtml 0.10 (vcpkg, with gumbo; both static) and drawn with `QPainter`. No web view. `ChapterLayout` is the litehtml container: it reads stylesheets and pictures through the core, maps the generic and book font families to Windows fonts, lays each document out in columns no wider than 38 em, and paginates by text lines and pictures so no line is cut. Each screen is drawn to a picture on a worker.
- Jupiter's reader model carries over: two columns when Two pages is on and the window is at least 2 × (24 em + gap) wide; a page is a screen; the place is saved as the section and a fraction of it, with progress by the bytes of the reading order. The status bar reads "Page 3 of 12 · Section 4 of 20" and "Text size 16".
- Next and previous page run on across sections; Next and Previous chapter move by section (previous goes to the start of this section first). The wheel turns a page per notch (at most one every 250 ms), Ctrl+wheel and Zoom in and out step the text size (12–36), Actual size returns it to 16. Fit width, Fit page, Right to left and Go to page are for paged books only.
- Settings > Reading has the text size, the font (the book's own, serif or sans serif) and two columns. They apply to every reflowable book and are kept in the settings Jupiter's were imported into. Changing the text size and changing it back returns to the same screen.
- Links inside the book go to their section and id; http, https and mailto links open in the browser. Contents entries go to their section and id.
- Search runs section by section through the core (`fc_search_text`, new in the bridge), shows each match with its section's name from the contents, starts at the first match at or after the reader's place, marks every match on the screen and the current one more strongly. Matches are found again in the laid-out text by ordinal with the core's normalisation, so the two always agree (tested on the EPUB fixture). The list stops at 5,000 matches.
- Words are selected by dragging or double-clicking; Copy is in the Edit menu and the context menu.
- The book's own font is used as given: The Pianist's stylesheet asks for Courier New, and gets it; the Serif setting overrides it.

### Tests

Both presets: 10 of 10 pass. `viewmodels.main` has 14 cases: `ChapterLayout` (geometry, path and markup repair, a long document's columns, anchors, search and drawing, pictures found and missing, the EPUB fixture against the core's search) and a reflowable book read through `BookViewModel` (screens across sections, a link to the non-linear notes, search by section, text size, place kept across a restart). `app.smoke` opens `long.pdf`, then `sample.epub` (or `FOLIO_SMOKE_EPUB`) and waits for its first screen. The hidden case `[.measure]` times the layout of every document of `FOLIO_MEASURE_EPUB` and can save the first screens to `FOLIO_MEASURE_OUT`.

### Delivery

The phase 2 build was uninstalled for `installer	est.ps1` (the library and settings stayed), which passed: Start shortcut, AppUserModelID, smoke test without the Qt SDK (now including the EPUB), CLI, uninstall. Phase 3's `FolioSetup.exe` 0.21.0 was then installed and Folio started from Start.

## 8 December 2026 · 0.21.0 · phase 2, paged books

- The reader window: tabs of open books (closable, movable, Ctrl+W, Ctrl+Tab), Contents and Search panes docked with ADS, the start page with the recent books, File > Open recent, drag and drop, the status bar with place and zoom, F11 full screen. Settings has Reading > reopen last session's books.
- Paged books (PDF, DjVu, XPS, comics, pictures) follow Jupiter's page view: fit width, fit page, Actual size snapped one row per screen, zoom 25–800% in Jupiter's steps (Ctrl+wheel, Ctrl++ and Ctrl+-; 100% is Actual size), two pages with the cover alone, right to left, Go to page (Ctrl+G), next and previous page and chapter. Two pages and right to left are saved per book; the place and zoom are saved in the library.
- Search runs page by page on a worker with match case and whole words, streams matches into the Search pane, marks them on the pages, and moves with F3 and Shift+F3. Selection drags within one page or selects a word on double-click; Copy (Ctrl+C) is in the Edit menu and the context menu.
- Reflowable books (EPUB and the rest) open and keep their place in the library, but show a note until phase 3.
- One-time import from Jupiter Folio on first start: `library.json` and the `ocr` folder are copied into `%LOCALAPPDATA%\Titania\Folio` without replacing anything, and `ui.json` (open books, reopen, OCR, text size, font, two pages, Browse, export type, watched folders) is read into the settings. A problem shows in a message strip.
- Last session's books reopen. If Folio ended while reopening them, they stay closed and a strip offers to reopen them.
- A second start hands its files to the running Folio (`QLocalServer`, per user), which comes forward.
- Setup ships `qtadvanceddocking-qt6.dll`; windeployqt adds `Qt6Network.dll`.

### Tests

Both presets: 10 of 10 pass. `viewmodels.main` has 7 cases (86 assertions). `app.smoke` now opens `long.pdf` and waits for its pages, with its settings and library in a temporary folder; `FOLIO_SMOKE_GRAB` saves a picture of the window.

### Delivery

The phase 1 build was uninstalled for `installer\test.ps1`, which passed (Start shortcut, AppUserModelID, smoke test without the Qt SDK, CLI, uninstall). Phase 2's `FolioSetup.exe` 0.21.0 was then installed and Folio started from Start.

## 8 December 2026 · 0.21.0 · phase 1, core and build

- The Rust core moved across from Jupiter unchanged in behaviour: `core/domain` (`folio_core`, with its tests) and `cli` (`folio-cli.exe`, the former `folio`). The protobuf `folio_ffi`, `proto/` and the C# projects did not. The version continues from Jupiter's: Cargo's workspace version and `project()` must match, or configure stops.
- `core/bridge` (`folio_bridge`, a `staticlib`) is the internal C interface declared in `core/include/folio/core.h`: plain structs, results that own their strings and arrays, pixels drawn into the caller's buffer, panics caught at every function. `core.hpp` wraps it for the view models (`folio::core::Core`, `std::expected` errors). It covers formats, opening (and previewing) books, rendering pages, reading resources, positions and page layout, the recent list, page search and selection. Browse, OCR, export and reflowable search come in later phases.
- `cmake/Cargo.cmake` runs Cargo on every build with the pinned MSVC compiler and linker into `build/<preset>/cargo`. In Debug, the C++ compiled into the core (unrar) and Rust executables use the debug C runtime (`-MDd`, `msvcrtd.lib`) to match Qt and the C++ targets; in Release everything uses `/MD`.
- `cmake/Pdfium.cmake` fetches pdfium-binaries chromium/8076 (SHA-256 pinned) and puts `pdfium.dll` in `bin`. Setup ships it with `pdfium-licenses.txt`.
- `installer/extensions.txt` lists every extension Folio reads; the core test `the_installer_registers_every_extension` keeps it equal to `formats::FORMATS`. Setup does not register them yet (phase 6).
- The data folder is `%LOCALAPPDATA%\Titania\Folio` (`folio_core::default_data_dir`). `jupiter_data_dir` names Jupiter's `%LOCALAPPDATA%\folio` for the one-time import in phase 2.

### Tests

Both presets: 10 of 10 pass. `cli.fixtures` writes the generated test books that `core.cpp` opens. `core.rust` (105 core tests, 6 bridge tests, with PDFium), `core.lint.clippy` and `core.lint.format` run Cargo under a shared resource lock.

### Delivery

Ian uninstalled Jupiter Folio 0.17.0 (its data in `%LOCALAPPDATA%\folio` remains, for the phase 2 import). `installer\test.ps1` passed: Start shortcut and AppUserModelID `Titania.Folio`, smoke test without the Qt SDK, `folio-cli 0.21.0`, uninstall. `FolioSetup.exe` 0.21.0 then installed into `%LOCALAPPDATA%\Programs\Folio` and Folio started from its Start shortcut.

## Performance

Release, 16 logical processors, `folio-cli` on the generated 240-page `long.pdf` (`cli.fixtures`), three runs each.

| Command | Time |
| --- | --- |
| `folio-cli search long.pdf page` (1140 matches, every page) | 573–634 ms |
| `folio-cli render long.pdf 120 out.png --width 2000` (process start to PNG written) | 112–129 ms |
| `Folio.exe --smoke-test`: open `long.pdf` in a tab and draw its first pages at fit width (1280 × 800 window, offscreen), five runs | 119–184 ms |
| `Folio.exe --smoke-test` with `FOLIO_SMOKE_EPUB` = *Kings and Queens* (Iain Dale, 87 documents, 3.4 MB): open it in a tab and show its first screen, three runs | 39–40 ms |
| `[.measure]` on *Kings and Queens*: lay out each of the 87 documents at 1400 × 900, two columns, text size 16 | 3.8 s in all; 18–85 ms for a chapter of 20–45 KB, 133 ms the largest |
| `[.measure]` on *The Pianist* (23 documents): the same | 1.1 s in all; 24–51 ms for a chapter of 16–34 KB; 385 ms for the first document, which loads the font database |
| Drawing one screen of text at 1.25 pixel ratio | 8–14 ms |
| `folio-cli search` *Kings and Queens* `the` (16,200 matches, every section) | 115–132 ms |
| `folio-cli ocr` on a 600 dpi scanned DjVu page (*ECO A57*, page 5: 221 words, 163 agreed, 59 re-read) | 5.0 s (Jupiter: 5.8 s) |
| `folio-cli ocr` on two more pages of the same book (page 6; page 7, chess notation) | 3.7 s; 12.9 s (Jupiter: 12.3 s for a notation page) |
| The same page again, kept from the first reading (process start to output) | 41 ms |
| `folio-cli export` *Kings and Queens* to Markdown, plain text and Word (two runs each) | 76–113 ms; 77 ms; 112–114 ms |
| `folio-cli export` `long.pdf` (240 pages) to Markdown | 416 ms |
| `[.measure-browse]` on `D:\_Library` (129 books, PDF and DjVu): index, catalog, a word search, copy groups | 41 ms, 29 ms, 0 ms, 1 ms; again 5 ms, 0 ms, 0 ms, 1 ms |
| `[.measure-browse]` on a generated tree of 20,000 empty book files in 200 folders: index, catalog, a two-word search (2808 matches, 300 shown), copy groups (193) | 47–62 ms, 36–37 ms, 25 ms, 143–160 ms |
| `[.measure-browse]`: six books of `D:\_Library` in Browse at page 10, 100%, every card drawn (two PDFs, four 300-page DjVu) | first at 320 ms, all six at 1.3 s |
| The same six redrawn at 200% (a zoom change) | 396 ms |
| `Folio.exe --smoke-test`: three fixture books in Browse, each card drawn (on screen) | 63–72 ms |
| `Folio.exe --smoke-test` with `FOLIO_SMOKE_BROWSE_FOLDER`: build 300 cards, then lay them out | 208–232 ms, 22–23 ms |

# Folio architecture

| Target | Language | Links | Responsibility |
| --- | --- | --- | --- |
| `core/domain` (`folio_core`) | Rust | Crates in `Cargo.lock` | Formats, the library and positions, rendering, search, OCR, export, Browse facts |
| `core/bridge` (`folio_bridge.lib`) | Rust | `folio_core` | The internal C interface, `core/include/folio/core.h` |
| `core` | C++ (header only) | `folio_bridge` | `core.hpp`: RAII and `std::expected` over `core.h` for the view models |
| `core_c` | C++ | `core` | Versioned C ABI (`folio_c.dll`) for consumers outside this repository |
| `cli` (`folio-cli`) | Rust | `folio_core` | Headless operations, test books and benchmarks |
| `services` | C++ | Qt Core, Windows shell | Moving a file and sending it to the Recycle Bin; watching folders for changes |
| `viewmodels` | C++ | `core`, `services`, Qt Core and Gui | State, commands and item models |
| `app` | C++ | `viewmodels`, `titania::ui`, `titania::ui_docking`, Qt Widgets and Network | The `Folio.exe` desktop app |

## View models and app

- `CoreHost` imports Jupiter Folio's data once and creates the one `folio::core::Core` on a worker, so the window shows at once. `MainViewModel` holds the tabs (`BookViewModel`, one per open book), the recent list and the session; it reopens last session's books behind a crash guard (a `reopening` marker in the data folder, removed 20 s after every book has answered or on a clean exit).
- `BookViewModel` opens its book, draws pages, searches page by page and selects text on its own worker threads (`workers.hpp`: `TaskQueue`, `LatestJob`). Results come back to the GUI thread queued and are dropped if the tab is gone. The place is saved 1.5 s after the reader stops moving and when the tab closes.
- `PageLayout` places the pages of a paged book: rows (one page, or with two pages the cover alone, portrait pairs and spreads alone), fit width and fit page per page, set zooms, and Actual size with one row per screen. It is plain C++ and tested on its own.
- `ChapterLayout` lays out one XHTML document of a reflowable book with litehtml (its `document_container` reads stylesheets and pictures through the core and draws with `QPainter`), paginates it into screens of columns, and finds search matches again by ordinal with the core's text normalisation. `ReflowableReader` (owned by `BookViewModel` for reflowable books) keeps up to three laid-out documents and their drawn screens on one `LatestJob` worker, turns targets (a fraction, a screen, an id, the end, a search match) into screens, and draws the next screen ahead. `ReadingSettings` (owned by `MainViewModel`) holds the text size, font and two columns for every reflowable book, and whether scanned pages are read as they are shown.
- `OcrReader` (owned by `BookViewModel` for paged books OCR can read) reads the page being read and the next ones once the reader has stayed on it for 0.8 s, or every page when asked, one page at a time. Pages are read on a `DetachedQueue`: a worker that is never joined, so closing a tab or quitting never waits for a page being read. `MainViewModel` exports a book on another `DetachedQueue`, choosing Markdown, plain text or Word by the file's extension and remembering the type. Tesseract (`bin\tesseract`) is started by the core itself: it is part of the OCR cascade, run in its own process so a crash in it never reaches Folio.
- `FolderIndex` lists a folder's books (`FindFirstFileExW`, skipping links), matches them to the D&D catalog through the core, finds them by words, patterns and file type in natural order, and groups likely copies. `BrowseViewModel` (one per Browse window) holds up to 300 cards: it inspects each book and draws its snapshot on a `DetachedQueue`, one book at a time and only for the cards on screen, keeps zoom and position (shared with Move together), Best copy marks, and the folder search with its scans on a second `DetachedQueue`. File moves run on the preview queue, so no preview has the book open while it moves. Watched folders are polled from a `FolderWatcher` while shown.
- `app`: `MainWindow` (tabs, ADS panes Contents and Search, menus, status bar, drag and drop), `PageView` (paged books; draws the rows it shows, asks for the pages nearest the current one first at the screen's pixel density, under 48 MP each, and keeps the pages near the view), `ReflowableView` (reflowable books: shows the reader's screen, marks matches and the selection, turns pages with the wheel, follows links). Both implement `ReaderPane`, through which the Book, View and Edit menus act. `BrowseWindow` (File > Browse: the command row, the folder panel and a wrapping grid of cards, each a snapshot that pans and zooms, with its facts and commands). `SingleInstance` (a second start hands its files to the first through a per-user local socket). `shell.cpp` shows a file in its folder, opens Windows' Open with dialog (for a book with DRM) and opens Default apps.

Cargo builds the Rust targets from CMake (`cmake/Cargo.cmake`). The core is used from any thread and works on the calling thread, so view models call it from workers. PDFium (`pdfium.dll`) is loaded by the core at run time from beside the executable. The app's AppUserModelID is `Titania.Folio`. Settings live under `HKCU\Software\Titania\Folio`, beside the `Capabilities` key Setup writes for Default apps; the library and OCR readings under `%LOCALAPPDATA%\Titania\Folio`.

## Tests

| Test | Covers |
| --- | --- |
| `cli.fixtures` | Writes the generated test books (setup for `core.cpp`) |
| `core.rust` | `cargo test` for the workspace, with PDFium and Tesseract |
| `core.lint.clippy`, `core.lint.format` | Clippy with warnings as errors, rustfmt |
| `core.cpp` | The core through `core.h` and `core.hpp`, including struct layouts |
| `c_abi.version` | The C ABI from a C caller |
| `cli.version` | The CLI reports the project version |
| `viewmodels.main` | Page layout, zoom steps, the Jupiter import, chapter layout with litehtml, the main view model opening, reading, searching and reopening the fixture books, a picture of a page read by OCR and found by search, and export, the folder index, and Browse previews, marks, moves, zoom and copy groups |
| `app.smoke` | The app starts offscreen with its settings and library in a temporary folder, opens Settings, opens `long.pdf` and waits for pages to be drawn, then `sample.epub` and waits for its first screen, then three books in Browse and waits for their cards; fails if two commands share a shortcut |
| `style.check` | `app` and `viewmodels` follow the Titania style rules |

# Handoff

Porting Jupiter Folio (`D:\jupiter\folio`, 0.20.1) to Titania. The plan, decisions and phases are in [docs/port-plan.md](docs/port-plan.md).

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

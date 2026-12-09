# Port plan: Jupiter Folio to Titania

Source: `D:\jupiter\folio` at 0.20.1 (Rust core, WinUI shell). Target: this repository, on the Titania stack (`stack.md` 1.1). The Rust core moves across as it is; the shell is redesigned in Qt against `design-specs/style.md`, not translated screen for screen. The behaviour described in the Jupiter readme is the parity target.

## Decisions

| Question | Decision |
| --- | --- |
| Core | Jupiter's Rust core (`folio_core`) and CLI move here unchanged in behaviour, with their tests. The protobuf `folio_ffi` and the C# projects do not. C or C++ is added inside the core wherever it serves better. (8 December 2026, with stack 1.1) |
| Interface to the core | A new internal C header, `core/include/folio/core.h`, over a `staticlib` crate, wrapped in `core.hpp` for the view models: plain structs, opaque objects, caller-owned pixel and text buffers, callbacks. No protobuf. |
| DjVu, CHM, Kindle, XPS, OCR, Export | Kept as they are in the Rust core (djvu-rs, libchm, the existing readers). |
| Identity | New Titania identity from the template: AppUserModelID `Titania.Folio`, AppId `132E2E8F-33D4-40FB-B4F1-17F04C8F19F1`. Jupiter Folio is uninstalled by hand. Its `%LOCALAPPDATA%\folio` library and settings are imported once. |
| Reflowable layout | litehtml (BSD, vcpkg) lays out each XHTML document served by the core; Folio paginates it and draws it with `QPainter`. No web view. Replaces WebView2 and `reader.js`, including the search rule `reader.js` shared with `textsearch.rs`. |
| Version | The Cargo workspace version and `project()` version agree, and a test checks it. |
| Delivery | Install on Ian's machine at the end of every phase, from the first. |

## Open points

- Tesseract runs as a child process from the Rust core (`ocr/tess.rs`). The standard puts child processes in `services`. Either move the launch behind a callback that `services` serves, or record it in `docs/titania-exceptions.md`. Settle in phase 4.
- PDFium is loaded at run time by the core (libloading), pinned by SHA-256 as in Jupiter.

## Phases

Each phase ends with both presets passing (including `cargo test`, Clippy and rustfmt through CTest), the installer built, `installer\test.ps1` passing, Release timings in `HANDOFF.md`, an install on Ian's machine and a pause.

1. **Core and build.** Move the Cargo workspace (`core/domain`, `cli`), `rust-toolchain.toml`, fixtures and tests. CMake drives Cargo for both presets. Write `core.h`/`core.hpp` for opening a book, its info, contents, rendering a page into a caller buffer and the library. Point `cli.version`, `core.*` and `c_abi.*` at the Rust side. PDFium fetch and deployment.
2. **Paged books.** Main window with tabs, Contents and Search panes, the page view (fit width, fit page, Actual size with snapped rows, zoom 25–800%, two pages and right to left), Go to page, status bar, Open, recent books, drag and drop, reopen last session with the crash guard, single instance with a named pipe, Settings, the one-time Jupiter import. Search and selection in PDF, DjVu and XPS.
3. **Reflowable books.** The litehtml container over the core's resources, pagination into one or two pages, text size and font, links, Contents, search with marked matches, selection and copy.
4. **OCR and Export.** Reading as you go and Read text of all pages; Export to Markdown, plain text and Word.
5. **Browse.** Folder index and search, snapshots with zoom and Move together, card facts, Best copy, Move, Recycle and hide, watched folders, the D&D catalog, multiple copies groups.
6. **Finish.** File associations for every format and Default apps registration in the installer, the full keyboard map, measurements against Jupiter's numbers, readme and handoff.

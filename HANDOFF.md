# Folio handoff

Folio 0.9.1, 29 November 2026. Repository `D:/jupiter/folio`, branch `main`.

## Commands

Run everything from the repository root in PowerShell 7.

| What | Command |
| --- | --- |
| Release (checks, tests, binding check, publish, installer) | `pwsh build/build.ps1` |
| Release without checks | `pwsh build/build.ps1 -SkipChecks` |
| Rust tests with PDF rendering | `$env:FOLIO_TEST_PDFIUM = "$PWD\third_party\pdfium\bin\pdfium.dll"; cargo test --workspace --target-dir target` |
| Debug app build | `dotnet build src/Folio.App -c Debug` |
| Run with a scratch data folder | `src\Folio.App\bin\x64\Debug\net10.0-windows10.0.26100.0\win-x64\Folio.exe --data <folder> [book]` |
| Test books | `cargo run -p folio-cli -- fixtures <folder>` (sample EPUB 3 and 2, Adobe and LCP protected EPUBs, an Adobe protected PDF, a 3-page and a 240-page PDF) |
| Draw a PDF page | `cargo run -p folio-cli -- --pdfium third_party\pdfium\bin\pdfium.dll render <pdf> <page> out.png` |
| Window capture for review | `python tests/capture_window.py <pid> out.png --title-contains Folio` |
| Redraw the icon | `pwsh build/make_icon.ps1` |

Pass `--target-dir target` to Cargo by hand: this machine sets `CARGO_TARGET_DIR` globally, while MSBuild and `build.ps1` use the repository's `target`.

## Toolchains and versions

.NET SDK 10.0.115 (global.json pins 10.0.113, roll forward within the feature band), Rust 1.99.1, Windows App SDK 2.5.1, Windows SDK build tools 10.0.28000.2705, Google.Protobuf 3.36.2, Grpc.Tools 2.84.0, CommunityToolkit.WinUI.Controls.Sizers 8.2.251219, Inno Setup 6. Rust crates are pinned in `Cargo.lock`; NuGet packages centrally in `Directory.Packages.props` with lock files. PDFium is pdfium-binaries chromium/8076: the archive and the DLL are both SHA-256 pinned in `build/fetch-pdfium.ps1`, and it is never committed.

The minimum OS is Windows 11 24H2 (10.0.26100). The Windows App SDK sets the upgrade schedule; its 2.0 family is supported to April 2027. Upgrade owner: Ian.

## Layout

| Path | What |
| --- | --- |
| `core/domain` | `folio_core`: `Core` (open books, command layer), `book` (the two kinds of book), `formats` (format list, detection, adapters), `drm` (recognising DRM), `library` (library.json), `epub`, `pdf` (PDFium binding), `fixtures` |
| `core/ffi` | `folio_ffi.dll`: the C ABI, version 1; contract at the top of `src/lib.rs` |
| `cli` | `folio` command line |
| `proto/folio.proto` | Messages between shell and core |
| `src/Folio.Interop` | `FolioCore`: typed managed access, SafeHandles |
| `src/Folio.App` | WinUI shell: `MainWindow`, `PageView` (paged books), `ReflowableView` (reflowable books), `SettingsWindow`, `Assets/reader` (the reader page, embedded) |
| `tests/Folio.BindingCheck` | C# boundary checks, run by `build.ps1` |
| `build` | `build.ps1`, `installer.iss`, `native.targets`, `fetch-pdfium.ps1`, `make_icon.ps1` |

## How it works

- **Two kinds of book.** Every format becomes a reflowable book (a spine of XHTML documents and the files they refer to, read through `book::Resources`) or a paged book (fixed pages of known sizes, drawn through `book::Pages`). The shell picks its view by `BookInfo.layout` and takes the format list (names, extensions) from `ListFormats`. It never branches on a format. Adding a format means a `Format` variant, an entry in `formats::FORMATS`, detection in `formats::detect` when the extension is not enough, and an adapter in `formats::load`. Reflowable adapters can build their XHTML in memory and implement `Resources` over it.
- **Formats in the library** are stored by stable key (`"epub"`, `"pdf"`), as strings, so a library written by a newer Folio with more formats still loads.
- **DRM.** `drm.rs` recognises Adobe (rights.xml or an EBX_HANDLER PDF), Readium LCP (license.lcpl), Apple (sinf.xml) and other encrypted content, and returns `ErrorKind::Drm` with the scheme and the app that opens it. The shell shows that in an InfoBar with "Open with another app…" (`SHOpenWithDialog`, on its own thread). Folio does not remove DRM.
- **Formats added in 0.4.0** live in `core/domain/src/formats/`. `memory.rs` is an in-memory reflowable book: generated XHTML documents, a stylesheet (`folio.css`) and images, optionally backed by the book's own folder (plain names only, never outside it). `plain.rs` handles text: decoding (BOM, UTF-8, chardetng guess), Gutenberg header and footer, paragraphs, verse, and chapter headings. Lines in capitals count only when a book has no named headings. `web.rs` handles HTML (served from its folder) and Markdown (pulldown-cmark, heading anchors). `fb2.rs` turns FB2 XML into XHTML documents, maps note ids to documents, and decodes base64 images. `comic.rs` reads ZIP and TAR pages lazily and 7z and RAR (sevenz-rust2, unrar) into memory, sorts pages naturally, and decodes and scales them with the `image` crate.
- **Kindle** (`formats/mobi.rs`, 0.5.0): Palm database records; PalmDOC and HUFF/CDIC decompression with trailing entries stripped; EXTH metadata; INDX index parsing (TAGX, IDXT, CNCX, ORDT). KF8 (standalone or the KF8 half of a joint file, found by EXTH 121): FDST flows, skeleton and fragment tables reassembled into parts, then `kindle:embed`, `kindle:flow` and `kindle:pos:fid` rewritten to the book's paths. `aid` attributes get ids so links can land, `srcset` is dropped, the NCX gives Contents, and font records are de-obfuscated and inflated. Legacy MOBI: `filepos` targets get anchors (never inside a tag), the text is split at `<mbp:pagebreak>`, `recindex` images are rewritten, and Contents come from the NCX or the guide's contents page. Encryption set: Kindle DRM. `TPZ`: Topaz. `.kfx` or a `CONT` container: KFX message. `folio resource <book> <path>` dumps any file of a reflowable book (`-` lists the spine).
- **DjVu** (`formats/djvu.rs`, 0.6.0): djvu-rs (MIT, pure Rust) in process. Bundled and indirect documents; an indirect document's page files are read only from its own folder (plain relative names). Page sizes from INFO width, height, dpi and rotation. djvu-rs places a page's layers exactly only at its own size, half and twice it (elsewhere the image drifts from its text layer by up to a few per cent, and at a quarter and below strokes thicken), so a page is drawn at half, its own or twice its size (within 24 MP) and resized by Folio with Catmull-Rom; decoded layers are capped at 256 MB per book. Contents from NAVM bookmarks (`#12`, `#page=12` or a page file's id). The text layer (TXTz/TXTa) is flattened into words with boxes; search matches across words and lines and measures a part of a word as an even share of its box; selection is by character within words. A book is searchable when any page has a text layer (`Pages::searchable`).
- **XPS and OpenXPS** (`formats/xps.rs`, 0.6.0): Windows' XPS Document API (`IXpsOMObjectFactory1::CreatePackageFromFile1`, which reads both) and XPS rasterization service (`IXpsRasterizationFactory2`, opaque PBGRA at separate x and y DPI). COM objects live on one worker thread per book, which serves render requests over a channel and ends when the book closes; pages are discarded after drawing. Contents from the DocumentStructure outline, targets resolved through each page's link targets. Text (`formats/xps_text.rs`, 0.9.0) is read from the package itself, not through COM: pages found through the fixed representation, documents and page contents (interleaved `[n].piece` parts joined); each `Glyphs` run laid out from its origin and em size, with advances from `Indices` where given and from the font's `hmtx` otherwise (ttf-parser; obfuscated `.odttf` fonts restored by XORing the first 32 bytes with the name's GUID), cluster maps shared evenly, right-to-left runs, and the transforms of the run and its canvases (inline, property element or static resource, local or remote dictionaries). Words break at white space and at gaps between runs; lines break where the baseline moves. Words keep each character's span, so a match inside a word is exact. Search and selection use `formats/words.rs`, the word layout shared with DjVu.
- **Converted documents** (`formats/composer.rs`, 0.7.0): DOCX, ODT and RTF adapters hand blocks of XHTML to a `Composer`, which splits the text into documents at the top heading level used (or every 256 KB without headings), lists the headings in Contents, puts each document's footnotes at its end, and points `href="#name"` links at the document holding the anchor. `Inline` joins runs of the same formatting.
- **Word** (`formats/docx.rs`): parts found through relationships, elements matched by local name (transitional and strict). Headings from the style's name ("heading N"), its outline level (along `basedOn`) or the paragraph's own; Title and Subtitle styles; numbering.xml decides bullets or numbers; tables (gridSpan, vertical merges dropped); DrawingML and VML pictures (extent for width); hyperlinks (http, https and mailto only) and bookmarks; footnotes and endnotes; `mc:AlternateContent` takes the Choice; tracked deletions, field codes, headers and footers are left out. Language from core properties, else the default run language.
- **OpenDocument** (`formats/odt.rs`): content.xml with styles from styles.xml and automatic styles (parent chains); `text:h` levels, list styles for bullets or numbers, tables, frames (pictures from the package or inline base64 in FODT; text boxes), notes, bookmarks, `text:s`, tabs and line breaks. A manifest with `encryption-data` is refused as password-protected.
- **RTF** (`formats/rtf.rs`): a byte-level reader with a group state stack. Text in the font's character set (font table `\fcharset`) or `\ansicpg`, `\u` with `\uc` fallbacks and surrogate pairs, `\bin` data skipped. Headings from stylesheet names or `\outlinelevel`; `\intbl`/`\cell`/`\row` tables; `\pict` PNG and JPEG (WMF and EMF dropped); HYPERLINK fields (URL or `\l` bookmark); `\bkmkstart`; footnotes as their own flow; hidden text and unused destinations skipped.
- **CHM** (`formats/chm.rs`): libchm (MIT, pure Rust, LZX). `#SYSTEM` gives the contents file, default topic, title and locale; the `.hhc` sitemap gives Contents and reading order (default topic first; all pages in name order when there is no sitemap). Pages are decoded (BOM, declared charset, valid UTF-8, then the locale's code page) and served as UTF-8 HTML; Latin-1 entity names in sitemaps are read through the code page (help compilers escaped some bytes that way).
- **Detection**: content first (`%PDF`, `AT&TFORM` for DjVu, `ITSF` for CHM, `{\rtf`, OLE compound files (an `EncryptedPackage` stream: protected Office document; `WordDocument`: Word 97–2003, both refused with a message), ZIP packages classified as EPUB, LCP, OpenDocument text (other OpenDocument kinds refused), Word (other Office packages refused), XPS (a `.fdseq` part), zipped FB2 or comic, 7z/RAR/TAR magic, `<FictionBook`, flat OpenDocument), then extension, then HTML by its doctype.
- **Fit modes size each page on its own** (`PageView.Relayout`, 0.9.1): fit width scales every page to the view's width, fit page fits every page whole, and a set zoom is the same for all pages. The zoom shown, and the steps of zooming in and out, are those of the page being read. Before, both fit modes used one scale for the book (the widest page, or the current page), so portrait pages next to a comic's landscape spread came out narrow.
- **Search in reflowable books** (`textsearch.rs`, 0.8.0): the shell asks for one section at a time (`SearchText`, on a worker thread); the core reads the section's (X)HTML, takes the text of its body by a fixed rule (script, style, template and head left out; references decoded; soft hyphens dropped; White_Space runs collapsed; one-character case folding; non-overlapping matches) and returns each match's ordinal in the section with its context. `reader.js` applies the same rule to the section's DOM, so a match is shown by (section, ordinal): it loads the section, marks every match with the CSS Custom Highlight API (`folio-match`, and `folio-current` with an underline), and turns to the page of the chosen one. The page reports its count per section and the shell logs any difference from the core's. `tests/search_agreement.py <book> <query>` checks the two agree on every section of a book, running the search code from `reader.js` in headless Edge.
- **Search and selection (paged books). `book::Pages` has `search` and `select`, with empty defaults for formats without a text layer. PDF implements them with PDFium's text API (`pdf.rs`, `TextLayer`). Positions cross the boundary as fractions of the displayed page, converted through `FPDF_PageToDevice` and `FPDF_DeviceToPage` on a virtual device at 64 units per point, so they hold at any zoom. The shell searches one page per `SearchPage` call on a worker thread, so pages still render in between. Matches stream into the Search pane, and a new search or closing the book stops the old one. Matches and the selection are drawn as translucent accent rectangles in each page's overlay. A selection stays on the page where it started.
- **PDFium is process-wide.** One engine per process, shared by every `Core`, and book ids are unique across the process, because PDFium keeps global state.

- **Ownership.** Rust owns the library and positions (`library.json`), EPUB parsing and resource reads, and PDF access and rendering. The shell owns presentation: window layout, settings (`ui.json`), the EPUB page layout in WebView2, and the PDF page canvas.
- **PDF view.** A ScrollViewer over a Canvas. Only pages within two of the view have elements. Each is rendered by the core on a worker thread at the display's pixel density, nearest page first, and re-rendered on a zoom change; at most 48 megapixels per page. A scroll asked for before the canvas extent has grown is kept as a target until it lands, so restoring a position cannot be lost to layout timing.
- **EPUB view.** WebView2 with its user data in `%LOCALAPPDATA%\folio\WebView2`. `https://folio.example/reader/*` serves the embedded reader page, and `https://folio.example/book/<n>/<path>` serves book files from the core. Everything else gets 403. The reader page shows one spine item at a time in a frame sandboxed without scripts, lays it out with CSS columns, and reports `{index, page, pageCount, fraction}`. Keys pressed in the book are forwarded to the main window's single shortcut handler. XHTML that is not well-formed XML is reloaded as HTML (`?as=html`).
- **Positions** are `{index, fraction, progress, zoom}`. They are saved 1.5 s after the reader stops moving, and when a book closes or the app exits.
- **Single instance.** A per-user mutex `Folio.SingleInstance`, also checked by the installer. A second launch passes its book through the named pipe `Folio.Open.<user SID>`.

## Data

`%LOCALAPPDATA%\folio`: `library.json` (format version 1, written through a temporary file and an atomic rename; a damaged or newer file is left untouched and positions are not saved), `ui.json`, `folio.log`, `WebView2\`. Install, upgrade and uninstall never touch this folder.

## Deployment

Unpackaged, self-contained (.NET and Windows App SDK bundled), ReadyToRun, x64 only. Inno Setup, per user, AppId `{3E9B6A51-0C47-4C9E-9F2B-6A8D1E54F0C7}`, AppUserModelID `IanRastall.Folio`. It adds an "Open with" registration (ProgID `Folio.Book`) for `.pdf` and `.epub` without changing defaults. Not code-signed.

## Known limitations and possible next work

- PDF selection stays within one page, and there is no Select all.
- Reflowable search reads text nodes only, so a phrase split by a tag with no white space beside it (`a<br>b`, `</p><p>`) runs together as "ab". Named character references beyond HTML 4 are not decoded by the core (a browser decodes them), so a section using them may count differently; the shell logs any such difference.
- Comics: no two-page spreads or right-to-left (manga) order yet; 7z and RAR comics are read into memory (up to 2 GB).
- Converted documents drop page layout (columns, headers, footers, floating positions) by design. Word: comments, text effects and charts are not shown; vertical cell merges become shorter rows. RTF: WMF/EMF pictures and old-style lists' numbering are not rebuilt. CHM: pages' scripts do not run, and links to other help files do not open.
- DjVu search highlights are measured from word boxes, so a match inside a word is approximate. XPS text in visual brushes, and runs drawn sideways, are not read; text in rotated runs gets the box around it.
- Kindle: joint MOBI/KF8 files and HUFF/CDIC-compressed books are untested on real files. Black-on-transparent images (title pages) are hard to see on the dark theme.
- Password-protected PDFs are refused; right-to-left page progression and vertical writing are not handled; fixed-layout EPUBs are shown reflowed; obfuscated fonts fall back to other fonts.
- The Contents tree selects the current entry but does not scroll it into view.
- No bookmarks or highlights.

See [docs/validation.md](docs/validation.md) for exactly what was tested.

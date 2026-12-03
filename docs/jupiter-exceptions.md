# Jupiter conformance and exceptions

29 November 2026. Folio 0.4.0 follows Jupiter style standard 1.1 and the WinUI 3 / Rust core stack reference. The style check runs as an error on every build and reports no violations. Departures are listed here with their reasons.

## Architecture

**PDFium for PDF.** Rust owns PDF access: opening, page sizes, the outline, metadata and rendering go through `core/domain/src/pdf.rs`. That module loads `pdfium.dll` (pdfium-binaries chromium/8076, BSD-3-Clause, SHA-256 pinned) at run time from the app folder by absolute path, through a table of function pointers. PDFium is not thread-safe, so every call goes through one mutex. PDFium runs in the app's process: a fault in it ends the process. Reading positions are saved continuously, so a crash loses at most the last 1.5 seconds of movement.

**WebView2 for reflowable layout.** Rust owns book access: for EPUB, the container, the package, the spine, the EPUB 3 navigation document or EPUB 2 NCX, DRM detection and every resource read (`core/domain/src/epub.rs`). Formats added later are converted to the same shape in the core. Laying out XHTML and CSS needs a browser engine, so the shell shows each spine item in a WebView2 (`src/Folio.App/ReflowableView.cs`). The page that drives it, `Assets/reader`, is embedded in the app. Book content runs in a frame sandboxed without scripts, with a `script-src 'none'` policy. Every request is answered by the app: reader files from its resources and book files from the core. Any other address is refused, so a book cannot reach the network. Links to the web open in the default browser. Pagination is presentation, so it lives in the reader page: CSS columns, moved by a transform.

**UnRAR for RAR comics.** RAR is a proprietary format with no complete open decoder. Folio reads CBR files through the `unrar` crate, which compiles RARLAB's freeware UnRAR source into `folio_ffi.dll`; its licence ships in `licenses`. It runs in-process like the other decoders, on files the reader chose to open.

**One position format.** A position is an index (PDF page or EPUB spine item) plus how far into it the view starts. Restoring a position is therefore independent of zoom, text size and window size.

**Bulk transfer for pages.** Whole pages and Browse regions cross the ABI through dedicated `folio_render_page` and `folio_render_region` exports using the same bitmap handle, as the stack reference allows for hot bulk data. EPUB resources travel in protobuf `bytes` fields, which measured fast enough (they are small and read once per page load).

**No view models.** The main window and the two reader views keep their small amount of state in code-behind; there are no two-way bindings for CommunityToolkit.Mvvm to remove.

**No Python module.** There is no domain scripting. The CLI covers checking books and the PDF engine.

## Interface

**Reading content palette and typography (sections 3.4 and 4).** EPUB text is content. Its colors are taken at run time from the Jupiter tokens: window color for the page, primary text, the selection tint, and the accent text shade WinUI uses for links. In a contrast theme it uses the system colors instead. Those colors are applied over the book's own CSS. The text size is user-adjustable from 12 to 36 px, default 16 with line height 26, as section 4 sets for reading views. The Serif and Sans serif font choices name font families in the reader stylesheet (C#), not in XAML. PDF pages are drawn as printed, white paper included. The placeholder before a page is drawn uses the surface brush with a separator outline.

**Shortcuts without KeyboardAccelerators.** Menu items show their shortcuts with `KeyboardAcceleratorTextOverride`, and one handler in the main window carries them out. A focused WebView2 swallows keys before XAML sees them, so the reader page forwards keys to that same handler. Every shortcut works the same wherever the focus is. Page keys are not taken while the Contents pane or a menu has focus.

**Enter in the Find box starts a search (standard section 9).** A search can take a few seconds on a long book, which the rule against Enter starting expensive work would forbid. Here it is the purpose of the field. The search runs page by page in the background and changes nothing. Matches appear as they are found, with determinate progress in the pane and a summary in the status bar. The next search, hiding the pane or closing the book stops it.

**Search matches and text selection use the accent (section 3.3).** They are drawn as translucent accent rectangles over the page, the current match with a solid accent outline, as selection indicators on content. The page itself stays white paper.

**Full screen hides the menu bar, the Contents pane and the status bar** and shows the book alone. F11 or Escape returns. Every command stays available from its shortcut.

**Book menu.** The domain menu is named after the content (section 9). Its chapter commands read "Next section" and "Previous section" for EPUB, where they move by spine item. For PDF they read "Next chapter" and "Previous chapter" and follow the outline.

**Browse Recycle Bin icon (section 11).** The trash can uses `JupiterErrorBrush` at Ian's request so it is distinct from the X that hides a card. The action opens a confirmation dialog with Cancel as the default.

**Contents pane on the left (section 7, document workspace outline pane).** It is a TreeView of the book's table of contents, expanded when the book has at most 400 entries. The current entry is selected as you read. The tree does not yet scroll to an entry that is out of view.

## Windows

**Title bar (section 6, region 1).** The main window's title is `Book title (Format) - Folio 0.18.2`. Ian asked for the file format and Folio version in the title. Browse's title is `Browse - Folio 0.18.2`. The status bar also starts with the format.

**Browse window size.** Browse opens at 1600 × 1000 within the display's work area. The extra width accommodates two 600 × 600 snapshots side by side.

## OCR

**A bundled native program beside the Rust core.** Scanned pages are read by Windows OCR, called from the Rust core, and by Tesseract, which ships as `tesseract.exe` with its MinGW-built DLLs in a `tesseract` folder beside Folio. Folio starts it as a separate process for each page and reads its output, rather than linking an OCR library into the core. A crash or hang in Tesseract then never reaches Folio, and the GPL and LGPL libraries among its dependencies stay out of Folio's own binaries. The build fetches the UB Mannheim Windows build pinned by SHA-256 and strips its debug information, which needs 7-Zip and GNU strip (MSYS2) as build prerequisites.

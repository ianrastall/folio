# Validation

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

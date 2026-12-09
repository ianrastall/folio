# Folio

A Windows reader for books in many formats. Part of Titania. It replaces Jupiter Folio 0.20.1 and takes over its library, places and settings on first start.

Folio opens PDF, EPUB, Kindle books (MOBI, AZW3, AZW, KF8, PRC), DjVu, XPS and OpenXPS, Word (DOCX, DOCM, DOTX, DOTM), OpenDocument text (ODT, OTT, FODT), RTF, CHM help files, FB2, comic book archives (CBZ, CBR, CB7, CBT), plain text, HTML, Markdown, TIFF and single images (PNG, JPEG, GIF, WebP, BMP) in one window, and remembers your place in every book.

## Reading

- **Books with fixed pages** (PDF, DjVu, XPS, comics, TIFF and pictures): pages in one continuous column, drawn at the display's pixel density. Fit width, fit page (each page sized on its own), Actual size (100%, or smaller when the window is too small, one page or pair per screen) or a zoom from 25% to 800%. Go to page, and the book's outline or bookmarks in the Contents pane.
- **Two pages and right to left** (View menu): pages side by side, the cover and landscape spreads on a row of their own; for manga, each pair read right to left with the Left arrow turning forward. Both are remembered for each book.
- **Books laid out as pages** (EPUB, Kindle, Word, OpenDocument, RTF, CHM, FB2, text, HTML and Markdown): the text is laid out in screens of one or two columns, with the book's own styles, pictures and links. Settings > Reading sets the text size, the font (the book's own, serif or sans serif) and two columns. Headings or the book's table of contents go in the Contents pane.
- **Search** (Ctrl+F) covers every book with text, including scanned pages once they are read. Matches are listed with their page or section and the text around them; F3 and Shift+F3 step through them, and every match on the screen is marked.
- **Select and copy**: drag across a page or double-click a word, then Ctrl+C.
- **Reading scanned pages (OCR)**: pages that are pictures are read in the background as you reach them, so their text can be searched, copied and exported. Each page is read by Windows OCR and Tesseract; the words they disagree on are read again at twice the size. Each page is read once and kept. Book > Read text of all pages reads a whole book; Settings > Reading turns the reading as you go off. Tesseract reads English; Windows OCR reads the languages installed for Windows.
- **Export** (File > Export…, Ctrl+E): a book's text as Markdown, plain text or a Word document, with headings, emphasis, lists, tables, links and pictures where the format has them.
- **DRM**: Folio does not remove DRM. For a protected book it names the scheme and the app that opens it, and offers Windows' Open with dialog.
- **Tabs**: each book opens in its own tab, from Open (several at once), drag and drop, Explorer or the recent list. Ctrl+Tab and Ctrl+Shift+Tab move between tabs; Ctrl+W or a middle click closes one; tabs can be dragged into a new order.
- **Library**: the start page and File > Open recent list the recent books. Your place is kept even after you clear the list, and when a book is moved or renamed. Folio reopens the books that were open when it closed.
- Help > Keyboard shortcuts (F1) lists every key.

## Browse

File > Browse compares candidate copies of a book side by side, at most 300 at a time:

- **Choose books…**, **Books of this type in this folder**, **Books with this name in this folder**, **Find books in a folder…** and **Watched folders**.
- Each card has a square snapshot of page 3, page 10 or a random page, or a sample of a reflowable book's text. Drag a snapshot to move around the page; the zoom list or Ctrl+wheel sets 100% to 400%, or Native pixels. With **Move together** every card follows.
- Under the snapshot: the facts that tell copies apart (folder, size, dates, format, how the pages were made, producer, version, page size, size per page; for EPUB its version, identifier, pictures, fonts and sections), the D&D catalog title and edition when the file name matches one, and **Book details**.
- Card commands: **Open** in a reader tab, **Mark as best copy**, **Move…** to another folder (never replacing a file), **Send to Recycle Bin…** (after a confirmation), and **Remove from this comparison** (the file stays).
- **Find books in a folder…** searches the folder, and its subfolders when **Include subfolders** is on, by **File type**, **Any of these words** and **Specific string** (a phrase, or a pattern with `*` and `?`, as in `Chess Results 197?-*.pdf`). Matching ignores case. **Refresh** looks again for added and removed files.
- **Multiple copies only** shows one group of likely copies at a time, grouped by D&D catalog title and edition or by file name without copy and scan labels. **Previous**, **Next**, the group list or the wheel over them moves between groups.
- **Watched folders** are set in Settings > Watched folders. Browse shows the books in them and their subfolders and updates as files are added, renamed or removed.

## Install

Run `FolioSetup.exe` on 64-bit Windows 10 (1809 or later) or Windows 11. Setup installs for the current user without administrator rights and adds **Folio** to Start. To keep it on the taskbar, right-click the running icon and choose **Pin to taskbar**.

If Jupiter Folio is installed, Setup uninstalls it first. Its library, places and settings stay, and Folio takes them over on first start. Close Jupiter Folio before running Setup.

Setup lists Folio under Explorer's Open with for every format it reads, and in Settings > Apps > Default apps, where it can be made the default for any of them (File > Settings > Default apps opens that page). Setup never changes a default app. Upgrading and uninstalling keep the library, places and settings.

The CLI is installed beside the app:

```powershell
& "$env:LOCALAPPDATA\Programs\Folio\folio-cli.exe" --help
```

## Not yet supported

OCR in languages other than English (Tesseract) and those installed for Windows (Windows OCR), password-protected PDFs, fixed-layout EPUB (shown reflowed), vertical writing, bookmarks and highlights, selecting text across PDF pages, and reopening a closed tab. Converted documents (Word, OpenDocument, RTF) keep their text and structure, not their page layout.

## Build

```powershell
. D:\titania\toolchain\Enter-Toolchain.ps1
cmake --preset windows-msvc-release
cmake --build --preset windows-msvc-release
ctest --preset windows-msvc-release
.\installer\build.ps1
.\installer\test.ps1
```

Configure fetches PDFium and Tesseract (pinned by SHA-256) into `build`. Unpacking Tesseract needs 7-Zip and GNU `strip` from MSYS2; set `FOLIO_7ZIP` or `FOLIO_STRIP` if they are not on `PATH` or in their usual folders.

`build\windows-msvc-release\bin` holds the app, the CLI, the C ABI DLL and the tests. Setup is written to `build\installer\FolioSetup.exe`. See [architecture](docs/architecture.md), [handoff](HANDOFF.md) and [third-party dependencies](THIRD_PARTY.md). Folio is licensed under the [MIT License](LICENSE).

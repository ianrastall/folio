# Folio

A Windows reader for books in many formats. Part of Jupiter.

Folio opens PDF, EPUB, Kindle books (MOBI, AZW3, AZW, PRC), DjVu, XPS and OpenXPS, Word (DOCX), OpenDocument (ODT), RTF, CHM help files, FB2, comic book archives (CBZ, CBR, CB7, CBT), plain text, HTML, Markdown, TIFF and single images (PNG, JPEG, GIF, WebP, BMP) in one window, and remembers your place in every book.

- **PDF**: pages in one continuous column, drawn by PDFium at the display's pixel density. Fit width or fit page (each page sized on its own, so a book that mixes page sizes, such as a comic with landscape spreads, shows every page at the width or whole), Actual size (100%, shrunk just enough to fit when the window is too small for it, showing one page or pair at a time: the wheel, the arrow keys, Page Up and Page Down and Space move a whole page or pair, never part of one), or a zoom from 25% to 800%, go to a page, and the book's outline in the Contents pane. Search the whole book (Ctrl+F) with matches listed and highlighted, and select text to copy: drag across a page, or double-click a word.
- **EPUB** (2 and 3): text laid out as pages, two side by side when the window is wide enough. It follows the app's dark or light theme, with your choice of text size and font. The book's table of contents is in the Contents pane, and links inside the book work.
- **Kindle books without DRM** (AZW3/KF8, MOBI, AZW, PRC and PalmDOC) are laid out as pages like EPUB, with their own styles, pictures, fonts, links and Contents. Books with Kindle DRM, Topaz and KFX books are named as such; open them in the Kindle app.
- **DjVu** pages are shown like PDF pages, with the book's bookmarks in the Contents pane. Where a scan has a hidden text layer (from OCR), it can be searched and its text selected and copied.
- **XPS** and **OpenXPS** (.xps, .oxps) pages are drawn by Windows' own XPS renderer, with the document outline in the Contents pane. Their text can be searched, selected and copied.
- **Search** (Ctrl+F) covers every book with text: PDF, XPS, OCR'd DjVu, and all the books laid out as pages (EPUB, Kindle, Word, OpenDocument, RTF, CHM, FB2, text, HTML and Markdown). Matches are listed with their page or section and the text around them; Find next and Find previous (F3, Shift+F3) step through them, and the page turns to each one with every match on it marked.
- **Word** (.docx, .docm, .dotx), **OpenDocument text** (.odt, .ott, .fodt) and **RTF** documents are laid out as pages like EPUB. Headings go in the Contents pane, and the text keeps its bold, italic and other emphasis, alignment, lists, tables, pictures, links and footnotes. Password-protected documents and Word 97–2003 (.doc) files are named as such.
- **CHM** help files show their own pages, in the order and with the Contents of the help file's table of contents. Pages in older code pages (Cyrillic, Central European and others) are decoded by the help file's language.
- **FB2** (also zipped as .fb2.zip or .fbz), **text**, **HTML** and **Markdown** are laid out as pages like EPUB. FB2 keeps its sections, poems, epigraphs, notes and pictures. Text files are decoded whatever their encoding, Project Gutenberg's header and licence are set aside, and chapters such as "CHAPTER IV" go in the Contents pane. Markdown headings go in the Contents pane too, and HTML and Markdown show the pictures beside them.
- **Comic books** (CBZ, CBR, CB7, CBT) show their pages in order ("page2" before "page10"), with the title and writer from ComicInfo.xml when present.
- **TIFF** (.tif, .tiff): every page of a multi-page TIFF, such as a scanned book or a fax, shown at its paper size from the file's resolution. Bilevel (including CCITT G4 fax), grey, colour, CMYK and palette pages; uncompressed, PackBits, LZW, Deflate, G4 and JPEG compression.
- **Images** (PNG, JPEG, JFIF, GIF, WebP, BMP) open on their own as a book of one page, with the same zoom and fit modes. Animated GIF and WebP show their first frame.
- **Two pages and right to left** (View menu, for books with fixed pages): pages side by side in rows, the cover and any landscape spread on a row of their own; and, for manga, each pair read right to left with the Left arrow turning forward. Comics that ComicInfo.xml marks as manga read right to left from the start. Both choices are remembered for each book.
- **Reading scanned pages (OCR)**: pages that are pictures (scanned PDF pages, DjVu without a text layer, comics, TIFF and image files) are read in the background as you reach them, so their text can be searched, selected, copied and exported. Each page is read by both Windows OCR and Tesseract; words they read alike are kept, and only the words they disagree on are read again at twice the size with Tesseract's most accurate model. Each page is read once and remembered. Book > Read text of all pages reads a whole book; Settings can turn the reading as you go off. Tesseract reads English; Windows OCR reads the languages installed for Windows.
- **Browse** (File > Browse) compares candidate copies using square snapshots of page 3, page 10 or a random page. Drag a snapshot to pan it. Use the zoom menu or Ctrl+wheel for 100% through 400%, or choose Native pixels for scans and images that report a source resolution. Turn off Move together to adjust one snapshot at a time. Cards show file details, PDF scan and document facts, image dimensions and compression, and reflowable book metadata with a text excerpt. Open on a card adds that book to your reader tabs.
- **Find books in a folder…** (File > Browse) searches the selected folder and its subfolders by default. The **File type** list shows the extensions Folio can open and found in that search scope. **Any of these words** matches at least one space-separated term. **Specific string** matches a contiguous phrase within the filename, or the full filename when it contains `*` or `?`, as in `Chess Results 197?-*.pdf`. Fill in any combination of filters and select **Search**. Matching ignores case. **Refresh** scans for changes to the folder.
- **Browse card actions** mark one candidate as the **Best copy**, move a file to another folder, send it to the Recycle Bin after confirmation, or remove just the card with **X**. Best copy and hidden cards apply to the current comparison. Moving a file preserves its name and refuses to overwrite another file.
- **Watched folders** (File > Browse) opens the folders saved in **Settings > Watched folders** and their subfolders. The view updates as files are added, renamed or removed. When Browse recognizes D&D PDFs or EPUBs by their filenames and edition clues, it shows their catalog titles and book types, and offers a filter by edition.
- **Multiple copies only** in a folder search shows one group of likely copies at a time. Browse groups by catalog title and edition when it has a match, or by a filename with copy and scan labels removed. Use **Previous**, **Next**, the group list, or the mouse wheel over the group controls to move between groups. The other filters also apply to the files in each group.
- Browse shows the sample and its facts first. **Book details** reads the PDF's wider scan summary or a reflowable book's word count. A preview that fails offers **Retry preview** on its card.
- **Export** (File > Export…, Ctrl+E): a book's text as Markdown, plain text or a Word document. Headings, bold, italic and other emphasis, lists, tables, links and pictures are kept where the format has them; Markdown pictures go in a folder beside the file. Books with fixed pages export the text of their pages, joined back into paragraphs, with headings from the Contents and, in PDF, from larger type. Scanned pages export the text read from them by OCR.
- **DRM**: Folio does not remove DRM. For a protected book it names the scheme (Adobe, Readium LCP, Apple, Kindle) and the app that opens it, and offers Windows' Open with dialog.
- **Library**: the recent books list shows how far you have read; your place is kept even after you clear the list. A moved or renamed book keeps its place too.
- **Tabs**: each book opens in its own tab, from Open (several at once), drag and drop, Explorer or the recent list. Ctrl+Tab and Ctrl+Shift+Tab move between tabs, Ctrl+W or a middle click closes one, and tabs can be dragged into a new order. Each tab keeps its own place, Contents and search.
- The title bar shows the book, its format and Folio's version, as in "Chess Results, 1971-1974 (PDF) - Folio 0.20.1". The status bar starts with the format.
- Folio reopens the books that were open, each in its tab where you left off. It appears in Explorer's "Open with" list for every format it reads, and under Settings > Apps > Default apps, where you can make it the default for any of those types (File > Settings > Open Default apps for Folio goes straight there). Installing never changes your default apps.

Follows Jupiter style standard 1.1.

## Not yet supported

OCR in languages other than English (Tesseract) and those installed for Windows (Windows OCR), password-protected PDFs, fixed-layout EPUB (shown reflowed), vertical writing, bookmarks and highlights, selecting text across PDF pages, and reopening a closed tab. Converted documents (Word, OpenDocument, RTF) keep their text and structure, not their page layout.

## Install

Run `dist\Folio-<version>-win-x64-setup.exe`. It installs for the current user (no administrator rights) under `%LOCALAPPDATA%\Programs\Folio` and adds **Folio** to Start. It needs Windows 11 24H2 or later. EPUB books use the Microsoft Edge WebView2 Runtime, which is part of Windows 11.

Your library, reading positions and settings live in `%LOCALAPPDATA%\folio`. Upgrading and uninstalling leave that folder alone.

## Keyboard

"Books with fixed pages" are PDF, DjVu, XPS, comics, TIFF and images; the others are laid out as pages from their text.

| Keys | Action |
| --- | --- |
| Right / Left | Next or previous page (the other way round when reading right to left) |
| Page Down / Page Up, Space / Shift+Space | Down or up a screen (fixed pages); next or previous page (laid-out books) |
| Down / Up | Scroll a little (fixed pages); next or previous page (laid-out books) |
| Ctrl+Right / Ctrl+Left | Next or previous chapter or section |
| Home / End | Beginning or end of the book |
| Ctrl+G | Go to a page (fixed pages) |
| Ctrl++ / Ctrl+- / Ctrl+0 | Zoom in, zoom out, actual size: one page or pair at a time, at 100% or smaller to fit the window (laid-out books: text size) |
| Ctrl+1 / Ctrl+2 | Fit width, fit page (fixed pages) |
| Ctrl+B | Show or hide the Contents pane |
| Ctrl+F, F3 / Shift+F3 | Find in the book; next or previous match |
| Ctrl+C | Copy the selected text |
| Ctrl+O | Open books, each in its own tab |
| Ctrl+E | Export the book's text (Markdown, text or Word) |
| Ctrl+W | Close the current tab (a middle click on a tab also closes it) |
| Ctrl+Tab / Ctrl+Shift+Tab | Next or previous tab (also Ctrl+Page Down / Ctrl+Page Up) |
| F11 | Full screen (Escape leaves it) |
| F1 | Keyboard shortcuts |
| Ctrl+wheel over a Browse snapshot | Zoom the snapshot |
| Ctrl+, | Settings |

## Build

Windows 11 x64, .NET SDK 10.0.1xx (`global.json`), Rust 1.99.1 (`rust-toolchain.toml`), Visual Studio 2022+ C++ build tools, Inno Setup 6, PowerShell 7, 7-Zip, and GNU `strip` from MSYS2 or another MinGW toolchain (used once to strip Tesseract's DLLs). The shared [Jupiter.UI](https://github.com/ianrastall/jupiter-ui) must be cloned beside this repository as `jupiter-ui`.

```powershell
pwsh build/build.ps1
```

This runs rustfmt, Clippy, the Rust tests (including PDF rendering), the C# binding check, publishes the app and builds `dist\Folio-<version>-win-x64-setup.exe` with a portable zip. PDFium is fetched once into `third_party\pdfium` and Tesseract (the UB Mannheim build, with English models) into `third_party\tesseract`, each checked against pinned SHA-256 hashes.

The `folio` CLI (`cargo run -p folio-cli -- --help`) shows a book's details and contents, draws a page to PNG, searches, reads pages by OCR (`folio ocr <book> [pages]`), exports a book (`folio export <book> out.md|.txt|.docx`), and writes the generated test books.

See [HANDOFF.md](HANDOFF.md) for the architecture, data formats and what was tested, and [docs/jupiter-exceptions.md](docs/jupiter-exceptions.md) for departures from the Jupiter defaults.

## License

MIT. PDFium and the other components Folio ships are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md); their licenses are installed in the `licenses` folder.

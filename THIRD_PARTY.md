# Third-party dependencies

Folio is MIT-licensed (see LICENSE). Setup installs every notice below in the `licenses` folder.

| Dependency | Use | License and upstream |
| --- | --- | --- |
| Qt 6.12.x | Core, Gui, Widgets | LGPL-3.0. [Qt open-source licensing](https://www.qt.io/licensing/open-source-lgpl-obligations) |
| titania-ui v0.3.0 | Shared theme, settings, icons, build and installer tooling | The Unlicense |
| PDFium (pdfium-binaries chromium/8076) | Drawing, text and outlines of PDF books; `pdfium.dll`, loaded at run time | BSD-3-Clause, with the licenses of the libraries built into it (FreeType, libjpeg-turbo, OpenJPEG, Little CMS, zlib, libpng, Abseil, ICU, simdutf, fast_float, AGG, LLVM libc), installed together as `pdfium-licenses.txt`. Prebuilt by [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries), pinned by SHA-256 in `cmake/Pdfium.cmake` |
| UnRAR | RAR comic archives, compiled into the core through the `unrar` crate | UnRAR licence, installed as `unrar-license.txt` (below) |
| D&D Collection Tracker catalog (hematic) | Titles, editions and book types Browse recognises | MIT, installed as `dnd-catalog-LICENSE.txt`. [Source](https://github.com/hematic/dnd-collection-tracker/blob/e00e4b7/data/catalog.json) |
| Qt Advanced Docking System 4.5.0 | The Contents and Search panes, through `titania::ui_docking`; `qtadvanceddocking-qt6.dll` | LGPL-2.1. [Source](https://github.com/githubuser0xFFFF/Qt-Advanced-Docking-System) |
| litehtml 0.10 | Laying out the pages of reflowable books, through the vcpkg manifest; linked statically | BSD-3-Clause. [Source](https://github.com/litehtml/litehtml) |
| gumbo 0.14.1 | The HTML parser litehtml uses, through the vcpkg manifest; linked statically | Apache-2.0. [Source](https://codeberg.org/gumbo-parser/gumbo-parser) |
| Tesseract OCR 5.4.0 (UB Mannheim build v5.4.0.20240606) | Reading scanned pages: `tesseract.exe` runs as a separate program from the `tesseract` folder, with English models from tessdata (fast) and tessdata_best (commit e12c65a9). Fetched and checked against pinned SHA-256 hashes by `cmake/Fetch-Tesseract.ps1`, with debug information removed | Apache-2.0. [Source](https://github.com/UB-Mannheim/tesseract). The DLLs it loads are the MSYS2 MINGW64 packages the build uses, each under its own licence, installed in `licenses\tesseract`: Leptonica, libarchive, libb2, bzip2, OpenSSL libcrypto 3, libdeflate, Expat, giflib, libjpeg-turbo, libpng, libtiff, libwebp, OpenJPEG, LERC, LZ4, XZ liblzma, Zstandard, zlib, mingw-w64 winpthreads, the GCC runtime (GPL-3.0 with the GCC Runtime Library Exception), GNU libiconv (LGPL-2.1-or-later) and JBIG-KIT (GPL-2.0-or-later). Their sources are available from [MSYS2](https://github.com/msys2/MINGW-packages) ([archives](https://repo.msys2.org/mingw/sources/)) and upstream. None is linked into Folio |
| Catch2 v3 | Tests, through the vcpkg manifest | BSL-1.0. [Source](https://github.com/catchorg/Catch2) |
| vcpkg | Build-time dependency resolution | MIT. [Source](https://github.com/microsoft/vcpkg) |

Setup packages the Qt libraries as separate DLLs with the LGPL-3.0 and GPL-3.0 texts in `licenses`. The versioned Qt sources are available from the [Qt release archive](https://download.qt.io/archive/qt/6.12/). Setup also includes the x64 Microsoft Visual C++ runtime from the toolset's redistributable folder.

As the UnRAR licence requires:

> UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words, is included in license, or in documentation if license is not available, and in source code comments of resulting package.

Folio only reads RAR archives.

## Used from Windows

Windows OCR (`Windows.Media.Ocr`) and the XPS Document API and rasterization service are part of Windows. Nothing is shipped for them.

## Rust crates compiled into Folio and folio-cli

Pinned by `Cargo.lock`. Regenerate this table with `cargo tree -e normal -p folio_bridge -p folio-cli --prefix none -f "{p}|{l}"` when dependencies change. Build-time only, not shipped: tempfile (tests) and the Rust toolchain.

| Crate | License |
| --- | --- |
| anstream, anstyle, anstyle-parse, anstyle-query, anstyle-wincon, base64, bitflags, cfg-if, chardetng, clap, clap_builder, clap_derive, clap_lex, colorchoice, core_detect, crc32fast, document-features, equivalent, fast_image_resize, fdeflate, filetime, flate2, gif, half, hashbrown, heck, image, image-webp, indexmap, is_terminal_polyfill, itoa, libc, litrs, multiversion_no_op, num-traits, once_cell_polyfill, png, proc-macro2, quick-error, quote, regex, regex-automata, regex-syntax, roxmltree, scopeguard, serde, serde_core, serde_derive, serde_json, simdutf8, syn, tar, thiserror, thiserror-impl, ttf-parser, typed-path, unicase, unrar, unrar_sys, utf8parse, weezl, widestring, winapi, windows, windows-collections, windows-core, windows-future, windows-implement, windows-interface, windows-link, windows-numerics, windows-result, windows-strings, windows-sys, windows-threading | MIT OR Apache-2.0 |
| color_quant, djvu-bitmap, djvu-bzz, djvu-iff, djvu-iw44, djvu-jb2, djvu-pixmap, djvu-rs, djvu-zp, fax, libchm, pulldown-cmark, pulldown-cmark-escape, simd-adler32, strsim, tiff, zip, zmij | MIT |
| miniz_oxide, zune-core, zune-jpeg | MIT OR Apache-2.0 OR Zlib |
| aho-corasick, byteorder-lite, memchr | Unlicense OR MIT |
| bytemuck, safe_arch, wide | Zlib OR Apache-2.0 OR MIT |
| lzma-rust2, sevenz-rust2 | Apache-2.0 |
| zerocopy, zerocopy-derive | BSD-2-Clause OR Apache-2.0 OR MIT |
| moxcms, pxfm | BSD-3-Clause OR Apache-2.0 |
| encoding_rs | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| unicode-ident | (MIT OR Apache-2.0) AND Unicode-3.0 |
| adler2 | 0BSD OR MIT OR Apache-2.0 |
| ppmd-rust | CC0-1.0 OR MIT-0 |
| libloading | ISC |
| zlib-rs | Zlib |

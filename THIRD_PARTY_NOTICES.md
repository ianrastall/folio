# Third-party notices

Folio is MIT-licensed (see LICENSE). It ships or is built from the following
third-party components, each under its own license.

- **D&D Collection Tracker catalog**, hematic (MIT). Folio embeds titles,
  editions, book types and publication years from
  <https://github.com/hematic/dnd-collection-tracker/blob/e00e4b7/data/catalog.json>.
  The notice is installed as `licenses\dnd-catalog-LICENSE.txt`.

## Shipped as separate files

- **PDFium** (pdfium-binaries release chromium/8076): Google and the PDFium
  authors, BSD-3-Clause, with the licenses of the libraries built into it
  (FreeType, libjpeg-turbo, OpenJPEG, Little CMS, zlib, libpng, Abseil, ICU,
  simdutf, fast_float, AGG, LLVM libc). The prebuilt `pdfium.dll` comes from
  <https://github.com/bblanchon/pdfium-binaries> and is checked against a
  pinned SHA-256 by `build/fetch-pdfium.ps1`. Every license is installed in
  `licenses\pdfium`.
- **Windows App SDK** 2.5.1 and **.NET** 10 runtime: Microsoft, MIT and the
  Windows App SDK license; bundled because Folio is self-contained.
- **Microsoft Edge WebView2** SDK (`Microsoft.Web.WebView2.Core.dll`):
  Microsoft, BSD-3-Clause. EPUB books are shown in the WebView2 Runtime that
  is part of Windows 11; the runtime itself is not shipped.
- **Google.Protobuf** 3.36.2: Google, BSD-3-Clause.
- **CommunityToolkit.WinUI.Controls.Sizers**: .NET Foundation and
  contributors, MIT.
- **Jupiter.UI**: Ian Rastall, The Unlicense.
- **UnRAR** (compiled into folio_ffi.dll through the `unrar` crate, for RAR
  comic archives): Alexander Roshal, freeware under the UnRAR licence,
  installed as `licenses\unrar-license.txt`. As that licence requires:

  > UnRAR source code may be used in any software to handle RAR archives
  > without limitations free of charge, but cannot be used to develop RAR
  > (WinRAR) compatible archiver and to re-create RAR compression algorithm,
  > which is proprietary. Distribution of modified UnRAR source code in
  > separate form or as a part of other software is permitted, provided that
  > full text of this paragraph, starting from "UnRAR source code" words, is
  > included in license, or in documentation if license is not available,
  > and in source code comments of resulting package.

  Folio only reads RAR archives.
- **Tesseract OCR** 5.4.0 (the UB Mannheim Windows build v5.4.0.20240606,
  <https://github.com/UB-Mannheim/tesseract>): Google and the Tesseract
  authors, Apache-2.0. Folio runs `tesseract.exe` as a separate program to
  read the text of scanned pages. It is installed in the `tesseract` folder
  with debug information removed, fetched and checked against a pinned
  SHA-256 by `build/fetch-tesseract.ps1`. English models from tessdata
  (fast) and tessdata_best (commit e12c65a9), Apache-2.0. The DLLs it loads,
  each under its own licence, all installed in `licenses\tesseract`:
  Leptonica 1.84.1 (BSD-2-Clause style), libarchive (BSD-2-Clause), libb2
  (CC0-1.0), bzip2 (bzip2 licence), OpenSSL libcrypto 3 (Apache-2.0),
  libdeflate (MIT), Expat (MIT), giflib 5.2.1 (MIT), libjpeg-turbo 3.0.1
  (IJG, BSD-3-Clause, zlib), libpng 1.6.43 (libpng 2.0), libtiff 4.6.0
  (libtiff), libwebp 1.4.0 (BSD-3-Clause, with Google's patent grant),
  OpenJPEG 2.5.2 (BSD-2-Clause), LERC (Apache-2.0), LZ4 (BSD-2-Clause),
  XZ Utils liblzma (0BSD), Zstandard (BSD-3-Clause), zlib 1.3 (zlib),
  mingw-w64 winpthreads (MIT and BSD-3-Clause), the GCC runtime libraries
  libgcc and libstdc++ (GPL-3.0 with the GCC Runtime Library Exception),
  GNU libiconv (LGPL-2.1-or-later) and JBIG-KIT libjbig (GPL-2.0-or-later).
  They are the binaries of the MSYS2 MINGW64 packages the UB Mannheim build
  uses; their source code is available from the MSYS2 project
  (<https://github.com/msys2/MINGW-packages>, source archives at
  <https://repo.msys2.org/mingw/sources/>) and upstream: libiconv at
  <https://ftp.gnu.org/pub/gnu/libiconv/>, JBIG-KIT at
  <https://www.cl.cam.ac.uk/~mgk25/jbigkit/>, GCC at <https://gcc.gnu.org/>.
  None of them is linked into Folio; they serve `tesseract.exe`, which Folio
  starts as a separate process.

## Used from Windows

- Windows OCR (`Windows.Media.Ocr`) reads scanned pages alongside
  Tesseract, in the languages installed for the user's Windows profile.
  Nothing is shipped.

- XPS and OpenXPS documents are opened with the XPS Document API and drawn
  by the XPS rasterization service, both part of Windows. Nothing is shipped.

## Compiled into folio_ffi.dll (Rust crates)

TIFF files are read by the tiff crate (image-rs, MIT), with CCITT fax pages decoded by fax (MIT). DjVu books are read by djvu-rs and its djvu-* crates (Lev Matyushkin, MIT). CHM help files are read by libchm (MIT).


| Crate | License |
| --- | --- |
| anyhow, base64, bitflags, cfg-if, chardetng, core_detect, crc32fast, either, equivalent, fast_image_resize, fdeflate, filetime, flate2, gif, half, hashbrown, image, image-webp, indexmap, itertools, itoa, libc, multiversion_no_op, num-traits, png, proc-macro2, quick-error, quote, regex, regex-automata, regex-syntax, roxmltree, scopeguard, serde, serde_core, serde_derive, serde_json, simdutf8, syn, tar, thiserror, thiserror-impl, ttf-parser, typed-path, unicase, unrar, unrar_sys, weezl, widestring, winapi, windows, windows-collections, windows-core, windows-future, windows-implement, windows-interface, windows-link, windows-numerics, windows-result, windows-strings, windows-threading | MIT OR Apache-2.0 |
| adler2 | 0BSD OR MIT OR Apache-2.0 |
| aho-corasick, byteorder-lite, memchr | Unlicense OR MIT |
| bytemuck, safe_arch, wide | Zlib OR Apache-2.0 OR MIT |
| bytes, color_quant, crunchy, djvu-bitmap, djvu-bzz, djvu-iff, djvu-iw44, djvu-jb2, djvu-pixmap, djvu-rs, djvu-zp, fax, libchm, pulldown-cmark, pulldown-cmark-escape, simd-adler32, tiff, zip, zmij | MIT |
| encoding_rs | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| libloading | ISC |
| lzma-rust2, prost, prost-derive, sevenz-rust2 | Apache-2.0 |
| miniz_oxide, zune-core, zune-jpeg | MIT OR Zlib OR Apache-2.0 |
| moxcms, pxfm | BSD-3-Clause OR Apache-2.0 |
| ppmd-rust | CC0-1.0 OR MIT-0 |
| zerocopy, zerocopy-derive | BSD-2-Clause OR Apache-2.0 OR MIT |
| unicode-ident | (MIT OR Apache-2.0) AND Unicode-3.0 |
| zlib-rs | Zlib |

Build-time only (not shipped): prost-build, protox, document-features and litrs (fast_image_resize's documentation macros), Grpc.Tools, clap (CLI),
tempfile (tests) and the Rust and .NET toolchains.

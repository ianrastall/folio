# Third-party notices

Folio is MIT-licensed (see LICENSE). It ships or is built from the following
third-party components, each under its own license.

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

## Used from Windows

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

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

## Compiled into folio_ffi.dll (Rust crates)

| Crate | License |
| --- | --- |
| anyhow, cfg-if, crc32fast, either, equivalent, flate2, hashbrown, indexmap, itertools, itoa, proc-macro2, quote, roxmltree, serde, serde_core, serde_derive, serde_json, syn, typed-path, windows-link | MIT OR Apache-2.0 |
| bytes, zip, zmij | MIT |
| libloading | ISC |
| memchr | Unlicense OR MIT |
| prost, prost-derive | Apache-2.0 |
| unicode-ident | (MIT OR Apache-2.0) AND Unicode-3.0 |
| zlib-rs | Zlib |

Build-time only (not shipped): prost-build, protox, Grpc.Tools, clap (CLI),
tempfile (tests) and the Rust and .NET toolchains.

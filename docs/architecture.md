# Folio architecture

| Target | Language | Links | Responsibility |
| --- | --- | --- | --- |
| `core/domain` (`folio_core`) | Rust | Crates in `Cargo.lock` | Formats, the library and positions, rendering, search, OCR, export, Browse facts |
| `core/bridge` (`folio_bridge.lib`) | Rust | `folio_core` | The internal C interface, `core/include/folio/core.h` |
| `core` | C++ (header only) | `folio_bridge` | `core.hpp`: RAII and `std::expected` over `core.h` for the view models |
| `core_c` | C++ | `core` | Versioned C ABI (`folio_c.dll`) for consumers outside this repository |
| `cli` (`folio-cli`) | Rust | `folio_core` | Headless operations, test books and benchmarks |
| `viewmodels` | C++ | `core`, Qt Core and Gui | State, commands and item models |
| `app` | C++ | `viewmodels`, `titania::ui`, Qt Widgets | The `Folio.exe` desktop app |

Cargo builds the Rust targets from CMake (`cmake/Cargo.cmake`). The core is used from any thread and works on the calling thread, so view models call it from workers. PDFium (`pdfium.dll`) is loaded by the core at run time from beside the executable. The app's AppUserModelID is `Titania.Folio`. Settings live under `HKCU\Software\Titania\Folio`; the library and OCR readings under `%LOCALAPPDATA%\Titania\Folio`.

## Tests

| Test | Covers |
| --- | --- |
| `cli.fixtures` | Writes the generated test books (setup for `core.cpp`) |
| `core.rust` | `cargo test` for the workspace, with PDFium |
| `core.lint.clippy`, `core.lint.format` | Clippy with warnings as errors, rustfmt |
| `core.cpp` | The core through `core.h` and `core.hpp`, including struct layouts |
| `c_abi.version` | The C ABI from a C caller |
| `cli.version` | The CLI reports the project version |
| `viewmodels.main` | The main view model under `QCoreApplication` |
| `app.smoke` | The app starts offscreen, opens Settings and exits |
| `style.check` | `app` and `viewmodels` follow the Titania style rules |

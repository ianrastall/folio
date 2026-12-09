# Handoff

Porting Jupiter Folio (`D:\jupiter\folio`, 0.20.1) to Titania. The plan, decisions and phases are in [docs/port-plan.md](docs/port-plan.md).

## 8 December 2026 · 0.21.0 · phase 1, core and build

- The Rust core moved across from Jupiter unchanged in behaviour: `core/domain` (`folio_core`, with its tests) and `cli` (`folio-cli.exe`, the former `folio`). The protobuf `folio_ffi`, `proto/` and the C# projects did not. The version continues from Jupiter's: Cargo's workspace version and `project()` must match, or configure stops.
- `core/bridge` (`folio_bridge`, a `staticlib`) is the internal C interface declared in `core/include/folio/core.h`: plain structs, results that own their strings and arrays, pixels drawn into the caller's buffer, panics caught at every function. `core.hpp` wraps it for the view models (`folio::core::Core`, `std::expected` errors). It covers formats, opening (and previewing) books, rendering pages, reading resources, positions and page layout, the recent list, page search and selection. Browse, OCR, export and reflowable search come in later phases.
- `cmake/Cargo.cmake` runs Cargo on every build with the pinned MSVC compiler and linker into `build/<preset>/cargo`. In Debug, the C++ compiled into the core (unrar) and Rust executables use the debug C runtime (`-MDd`, `msvcrtd.lib`) to match Qt and the C++ targets; in Release everything uses `/MD`.
- `cmake/Pdfium.cmake` fetches pdfium-binaries chromium/8076 (SHA-256 pinned) and puts `pdfium.dll` in `bin`. Setup ships it with `pdfium-licenses.txt`.
- `installer/extensions.txt` lists every extension Folio reads; the core test `the_installer_registers_every_extension` keeps it equal to `formats::FORMATS`. Setup does not register them yet (phase 6).
- The data folder is `%LOCALAPPDATA%\Titania\Folio` (`folio_core::default_data_dir`). `jupiter_data_dir` names Jupiter's `%LOCALAPPDATA%\folio` for the one-time import in phase 2.
- The app is still the template window.

### Tests

Both presets: 10 of 10 pass. `cli.fixtures` writes the generated test books that `core.cpp` opens. `core.rust` (105 core tests, 6 bridge tests, with PDFium), `core.lint.clippy` and `core.lint.format` run Cargo under a shared resource lock.

### Delivery

Ian uninstalled Jupiter Folio 0.17.0 (its data in `%LOCALAPPDATA%\folio` remains, for the phase 2 import). `installer\test.ps1` passed: Start shortcut and AppUserModelID `Titania.Folio`, smoke test without the Qt SDK, `folio-cli 0.21.0`, uninstall. `FolioSetup.exe` 0.21.0 then installed into `%LOCALAPPDATA%\Programs\Folio` and Folio started from its Start shortcut.

## Performance

Release, 16 logical processors, `folio-cli` on the generated 240-page `long.pdf` (`cli.fixtures`), three runs each.

| Command | Time |
| --- | --- |
| `folio-cli search long.pdf page` (1140 matches, every page) | 573–634 ms |
| `folio-cli render long.pdf 120 out.png --width 2000` (process start to PNG written) | 112–129 ms |

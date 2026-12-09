# Folio

- Follow `D:\titania\AGENTS.md`, `D:\titania\design-specs\stack.md` and `D:\titania\design-specs\style.md`. Record any exception in `docs/titania-exceptions.md`.
- The core is Rust, moved from Jupiter Folio, with C or C++ components where they serve better (`stack.md` §1.1). The app, view models, services and Qt tests are C++23. View models reach the core only through `core/include/folio/core.h` and its C++ wrapper. Keep Qt out of `core`, `core_c`, `cli` and the core tests. View models link Qt Core and Gui only. Widgets consume view models. Services own the child processes and downloads the user starts or sees; a core may run a helper program it ships with (`stack.md` §1).
- Keep `core_c/include/folio_c.h` usable by a C compiler: fixed-width status values, UTF-8, caller-owned buffers and an explicit ABI version.
- Measure Release performance for heavy paths and record it in `HANDOFF.md`.
- Build, test and package inside `D:\titania\toolchain\Enter-Toolchain.ps1` with the shipped presets and `installer\build.ps1`. Generated output goes in `build/`; machine settings go in the ignored `CMakeUserPresets.json`.
- `installer\app.ps1` holds the AppId and AppUserModelID. Never change them.

# Folio

Part of Titania.

## Install

Run `FolioSetup.exe` on 64-bit Windows 10 (1809 or later) or Windows 11. Setup installs for the current user without administrator rights and adds **Folio** to Start. To keep it on the taskbar, right-click the running icon and choose **Pin to taskbar**.

The CLI is installed beside the app:

```powershell
& "$env:LOCALAPPDATA\Programs\Folio\folio-cli.exe" --version
```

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

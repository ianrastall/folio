# Builds build\installer\FolioSetup.exe from the Release preset.
# Run inside D:\titania\toolchain\Enter-Toolchain.ps1 after building windows-msvc-release.
param([string] $Preset = 'windows-msvc-release')

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'app.ps1')
$root = Split-Path -Parent $PSScriptRoot
$build = Join-Path $root "build\$Preset"

& (Join-Path (Get-TitaniaUiRoot $build) 'tools\Build-TitaniaInstaller.ps1') @App `
    -BuildDir $build `
    -Files @('Folio.exe', 'qtadvanceddocking-qt6.dll', 'folio-cli.exe', 'pdfium.dll', 'tesseract') `
    -SetupIcon (Join-Path $root 'app\resources\app.ico') `
    -OutputDir (Join-Path $root 'build\installer') `
    -Notices @(
        (Join-Path $root 'LICENSE'),
        (Join-Path $root 'THIRD_PARTY.md'),
        (Join-Path $build 'licenses\pdfium-licenses.txt'),
        (Join-Path $root 'third_party\licenses\unrar-license.txt'),
        (Join-Path $root 'third_party\licenses\tesseract'),
        (Join-Path $root 'core\domain\dnd-catalog-LICENSE.txt')
    )

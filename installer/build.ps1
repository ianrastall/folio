# Builds build\installer\FolioSetup.exe from the Release preset.
# Run inside D:\titania\toolchain\Enter-Toolchain.ps1 after building windows-msvc-release.
param([string] $Preset = 'windows-msvc-release')

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'app.ps1')
$root = Split-Path -Parent $PSScriptRoot
$build = Join-Path $root "build\$Preset"

# Every extension the core reads, so Open with and Default apps always match the formats.
$types = @(& (Join-Path $build 'bin\folio-cli.exe') formats)
if ($LASTEXITCODE -ne 0 -or $types.Count -lt 40) { throw 'folio-cli formats did not list the file types.' }

# Jupiter Folio used the same install folder: Setup runs its uninstaller first (-ReplacesAppId), and
# Folio imports its library and settings on first start.
& (Join-Path (Get-TitaniaUiRoot $build) 'tools\Build-TitaniaInstaller.ps1') @App `
    -BuildDir $build `
    -Files @('Folio.exe', 'qtadvanceddocking-qt6.dll', 'folio-cli.exe', 'pdfium.dll', 'tesseract') `
    -SetupIcon (Join-Path $root 'app\resources\app.ico') `
    -OutputDir (Join-Path $root 'build\installer') `
    -FileTypes $types -FileTypeName 'Book' -AppDescription 'Reads books, comics and documents.' `
    -ReplacesAppId '3E9B6A51-0C47-4C9E-9F2B-6A8D1E54F0C7' -ReplacesName 'Jupiter Folio' `
    -Notices @(
        (Join-Path $root 'LICENSE'),
        (Join-Path $root 'THIRD_PARTY.md'),
        (Join-Path $build 'licenses\pdfium-licenses.txt'),
        (Join-Path $root 'third_party\licenses\unrar-license.txt'),
        (Join-Path $root 'third_party\licenses\tesseract'),
        (Join-Path $root 'core\domain\dnd-catalog-LICENSE.txt')
    )

# Installs build\installer\FolioSetup.exe into a temporary folder, verifies the Start shortcut,
# AppUserModelID, app smoke test and CLI without the Qt SDK on PATH, then uninstalls.
param([string] $Preset = 'windows-msvc-release')

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'app.ps1')
$root = Split-Path -Parent $PSScriptRoot
$build = Join-Path $root "build\$Preset"
$types = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'extensions.txt') |
    Where-Object { $_ -match '^\w' } | ForEach-Object { ".$_" }

& (Join-Path (Get-TitaniaUiRoot $build) 'tools\Test-TitaniaInstall.ps1') @App `
    -Setup (Join-Path $root 'build\installer\FolioSetup.exe') `
    -CliExe 'folio-cli.exe' -ExpectedFileTypes $types

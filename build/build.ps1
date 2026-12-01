<#
.SYNOPSIS
    Checks, tests and publishes Folio as a win-x64 installer, with a portable
    folder and zip as supplemental artifacts.

.DESCRIPTION
    The normal release command. It fails if a check, a test or a packaging
    prerequisite (PDFium, Tesseract, Inno Setup) is missing. Outputs go to dist\.

.EXAMPLE
    pwsh build/build.ps1                # checks, tests, publish and installer
    pwsh build/build.ps1 -SkipChecks    # publish and installer only
#>
param(
    [switch]$SkipChecks,
    [string]$InnoCompiler
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target'
$dist = Join-Path $root 'dist'
$appDir = Join-Path $dist 'Folio'
$version = ([xml](Get-Content (Join-Path $root 'Directory.Build.props'))).Project.PropertyGroup.Version | Select-Object -First 1
$cargoVersion = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
if ($cargoVersion -ne $version) { throw "Cargo.toml has version $cargoVersion but Directory.Build.props has $version." }

if (-not $InnoCompiler) {
    $InnoCompiler = @(
        (Join-Path $env:LOCALAPPDATA 'Programs/Inno Setup 6/ISCC.exe'),
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6/ISCC.exe')
    ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}
if (-not $InnoCompiler -or -not (Test-Path -LiteralPath $InnoCompiler)) {
    throw 'Install Inno Setup 6 or pass -InnoCompiler <ISCC.exe>. Every Jupiter GUI release needs its installer.'
}

function Invoke-Step([string]$Name, [scriptblock]$Command) {
    Write-Host "== $Name" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$Name failed (exit $LASTEXITCODE)." }
}

Push-Location $root
try {
    Invoke-Step 'PDFium' { pwsh -NoProfile -File (Join-Path $PSScriptRoot 'fetch-pdfium.ps1') }
    $env:FOLIO_TEST_PDFIUM = Join-Path $root 'third_party\pdfium\bin\pdfium.dll'
    Invoke-Step 'Tesseract' { pwsh -NoProfile -File (Join-Path $PSScriptRoot 'fetch-tesseract.ps1') }
    $env:FOLIO_TEST_TESSERACT = Join-Path $root 'third_party\tesseract'
    if (-not $SkipChecks) {
        Invoke-Step 'cargo fmt' { cargo fmt --all --check }
        Invoke-Step 'cargo clippy' { cargo clippy --workspace --all-targets --locked --target-dir $target -- -D warnings }
        Invoke-Step 'cargo test' { cargo test --workspace --locked --target-dir $target }
        Invoke-Step 'build CLI' { cargo build -p folio-cli --release --locked --target-dir $target }
        $books = Join-Path ([IO.Path]::GetTempPath()) "folio-books-$PID"
        $cli = Join-Path $target 'x86_64-pc-windows-msvc\release\folio.exe'
        try {
            Invoke-Step 'test books' { & $cli fixtures $books }
            Invoke-Step 'build binding check' { dotnet build tests/Folio.BindingCheck -c Release --nologo -v q }
            $check = Join-Path $root 'tests/Folio.BindingCheck/bin/x64/Release/net10.0/win-x64/Folio.BindingCheck.exe'
            Invoke-Step 'binding check' { & $check $books }
        }
        finally {
            Remove-Item -LiteralPath $books -Recurse -Force -ErrorAction SilentlyContinue
        }
    }

    if ([IO.Path]::GetFullPath($appDir) -ne [IO.Path]::GetFullPath((Join-Path $root 'dist/Folio'))) { throw 'Unexpected publish path.' }
    if (Test-Path $appDir) { Remove-Item -LiteralPath $appDir -Recurse -Force }
    Invoke-Step 'publish app' { dotnet publish src/Folio.App -c Release -o $appDir --nologo -v q }

    # Without the app's own .pri the published app crashes at startup.
    foreach ($file in 'Folio.exe', 'Folio.pri', 'folio_ffi.dll', 'pdfium.dll', 'Assets/AppIcon.ico', 'Microsoft.Web.WebView2.Core.dll', 'tesseract/bin/tesseract.exe', 'tesseract/tessdata/fast/eng.traineddata', 'tesseract/tessdata/best/eng.traineddata') {
        if (-not (Test-Path (Join-Path $appDir $file))) { throw "The published folder is missing $file." }
    }

    $zip = Join-Path $dist "Folio-$version-win-x64-portable.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $appDir '*') -DestinationPath $zip -CompressionLevel Optimal
    Invoke-Step 'build installer' { & $InnoCompiler /Qp "/DAppVersion=$version" (Join-Path $PSScriptRoot 'installer.iss') }
    $setup = Join-Path $dist "Folio-$version-win-x64-setup.exe"
    Get-Item $setup, $zip | ForEach-Object { '{0}  {1:n1} MB' -f $_.FullName, ($_.Length / 1MB) }
}
finally {
    Pop-Location
}

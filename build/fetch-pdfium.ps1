<#
.SYNOPSIS
    Puts PDFium (pdfium-binaries, pinned release, SHA-256 checked) in
    third_party\pdfium. Does nothing when it is already there.

.DESCRIPTION
    Called by build.ps1 and by the native build. The archive comes from
    https://github.com/bblanchon/pdfium-binaries and is checked against the
    pinned hash before it is extracted. -FromFolder copies an already
    extracted copy of the same release instead (its pdfium.dll is checked
    against the pinned DLL hash).
#>
param(
    [string]$FromFolder
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$release = 'chromium/8076'
$archiveSha256 = '808d36da9bc5a3104315fb307c80998121f565ee53953633bf33e80d7429e5ac'
$dllSha256 = '69f1e860f6742fbaafcc4db80e785eec9a4ee0da36ea6d1dc0867ea0f18baea6'
$target = Join-Path $root 'third_party\pdfium'
$dll = Join-Path $target 'bin\pdfium.dll'

function Test-Dll {
    (Test-Path -LiteralPath $dll) -and ((Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLowerInvariant() -eq $dllSha256)
}

if (Test-Dll) { return }

if ($FromFolder) {
    $sourceDll = Join-Path $FromFolder 'bin\pdfium.dll'
    if ((Get-FileHash -LiteralPath $sourceDll -Algorithm SHA256).Hash.ToLowerInvariant() -ne $dllSha256) {
        throw "$sourceDll is not the pinned PDFium $release build."
    }
    if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
    New-Item -ItemType Directory -Force $target | Out-Null
    foreach ($item in 'bin', 'licenses', 'LICENSE', 'VERSION') {
        Copy-Item -LiteralPath (Join-Path $FromFolder $item) -Destination $target -Recurse -Force
    }
}
else {
    New-Item -ItemType Directory -Force $target | Out-Null
    $archive = Join-Path $root 'third_party\pdfium-win-x64.tgz'
    $url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$([uri]::EscapeDataString($release))/pdfium-win-x64.tgz"
    Write-Host "Downloading PDFium $release..."
    Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant() -ne $archiveSha256) {
        Remove-Item -LiteralPath $archive -Force
        throw 'The PDFium download does not match its pinned SHA-256.'
    }
    & tar -xzf $archive -C $target
    if ($LASTEXITCODE -ne 0) { throw 'PDFium could not be extracted.' }
    Remove-Item -LiteralPath $archive -Force
}

if (-not (Test-Dll)) { throw "third_party\pdfium\bin\pdfium.dll is not the pinned PDFium $release build." }
Write-Host "PDFium $release is in third_party\pdfium."

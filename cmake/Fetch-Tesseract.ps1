<#
.SYNOPSIS
    Puts Tesseract OCR (the UB Mannheim Windows build, pinned release,
    SHA-256 checked) and its English models in the -Target folder. Does
    nothing when it is already there. Moved from Jupiter Folio.

.DESCRIPTION
    Run by cmake/Tesseract.cmake at configure. The installer comes from
    https://github.com/UB-Mannheim/tesseract and is checked against its
    pinned hash, then unpacked with 7-Zip. Only tesseract.exe and the DLLs it
    loads are kept, with their debug information stripped (GNU strip from
    MSYS2 or another MinGW toolchain), which takes them from 116 MB to about
    21 MB. Two English models are kept: the installer's fast model for
    reading whole pages, and tessdata_best's (pinned commit and hash) for
    re-reading the words the OCR engines disagree on.

    Layout: bin\ (tesseract.exe and DLLs), tessdata\fast\eng.traineddata,
    tessdata\best\eng.traineddata, LICENSE, VERSION.
#>
param(
    # Where Tesseract goes, and where the downloads are kept.
    [Parameter(Mandatory)] [string]$Target,
    [Parameter(Mandatory)] [string]$Downloads,
    # 7z.exe; by default from PATH or Program Files.
    [string]$SevenZip,
    # GNU strip.exe for MinGW binaries; by default from PATH or MSYS2's usual places.
    [string]$Strip
)

$ErrorActionPreference = 'Stop'
$release = 'v5.4.0.20240606'
$installer = 'tesseract-ocr-w64-setup-5.4.0.20240606.exe'
$installerSha256 = 'c885fff6998e0608ba4bb8ab51436e1c6775c2bafc2559a19b423e18678b60c9'
$fastSha256 = '7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2'
$bestCommit = 'e12c65a915945e4c28e237a9b52bc4a8f39a0cec'
$bestSha256 = '8280aed0782fe27257a68ea10fe7ef324ca0f8d85bd2fd145d1c2b560bcb66ba'
$target = $Target
$downloads = $Downloads
$versionText = "$release; tessdata_best $bestCommit"

function Test-Ready {
    (Test-Path -LiteralPath (Join-Path $target 'bin\tesseract.exe')) -and
    (Test-Path -LiteralPath (Join-Path $target 'VERSION')) -and
    ((Get-Content -LiteralPath (Join-Path $target 'VERSION') -Raw).Trim() -eq $versionText)
}

function Get-Download([string]$Url, [string]$Path, [string]$Sha256) {
    if (-not ((Test-Path -LiteralPath $Path) -and (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() -eq $Sha256)) {
        Write-Host "Downloading $Url..."
        Invoke-WebRequest -Uri $Url -OutFile $Path -UseBasicParsing
    }
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() -ne $Sha256) {
        Remove-Item -LiteralPath $Path -Force
        throw "$Url does not match its pinned SHA-256."
    }
}

function Get-PeImports([string]$Path) {
    # The DLL names in a PE file's import and delay-import directories.
    $bytes = [IO.File]::ReadAllBytes($Path)
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    $sections = [BitConverter]::ToUInt16($bytes, $pe + 6)
    $optional = $pe + 24
    $directories = $optional + $(if ([BitConverter]::ToUInt16($bytes, $optional) -eq 0x20B) { 112 } else { 96 })
    $table = $optional + [BitConverter]::ToUInt16($bytes, $pe + 20)
    $offset = {
        param([uint32]$rva)
        for ($i = 0; $i -lt $sections; $i++) {
            $s = $table + 40 * $i
            $va = [BitConverter]::ToUInt32($bytes, $s + 12)
            $size = [Math]::Max([BitConverter]::ToUInt32($bytes, $s + 8), [BitConverter]::ToUInt32($bytes, $s + 16))
            if ($rva -ge $va -and $rva -lt $va + $size) { return [int]($rva - $va + [BitConverter]::ToUInt32($bytes, $s + 20)) }
        }
        return -1
    }
    $name = {
        param([uint32]$rva)
        $at = & $offset $rva
        if ($at -lt 0) { return $null }
        $end = [Array]::IndexOf($bytes, [byte]0, $at)
        [Text.Encoding]::ASCII.GetString($bytes, $at, $end - $at)
    }
    # Entry 1: imports (name RVA at +12 of 20-byte descriptors); entry 13: delay imports (name at +4 of 32-byte ones).
    foreach ($entry in @(@(1, 20, 12), @(13, 32, 4))) {
        $rva = [BitConverter]::ToUInt32($bytes, $directories + 8 * $entry[0])
        if ($rva -eq 0) { continue }
        $at = & $offset $rva
        while ($at -ge 0 -and $at + $entry[1] -le $bytes.Length) {
            $nameRva = [BitConverter]::ToUInt32($bytes, $at + $entry[2])
            if ($nameRva -eq 0) { break }
            & $name $nameRva
            $at += $entry[1]
        }
    }
}

function Find-Tool([string]$Given, [string]$Name, [string[]]$Places) {
    if ($Given) { return $Given }
    $found = Get-Command $Name -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found) { return $found.Source }
    foreach ($place in $Places) { if (Test-Path -LiteralPath $place) { return $place } }
    throw "$Name was not found. Install it or pass its path."
}

if (Test-Ready) { return }

$sevenZip = Find-Tool $SevenZip '7z.exe' @("$env:ProgramFiles\7-Zip\7z.exe")
$strip = Find-Tool $Strip 'strip.exe' @('C:\msys64\ucrt64\bin\strip.exe', 'C:\msys64\mingw64\bin\strip.exe', 'D:\lang\cpp\msys64\ucrt64\bin\strip.exe')

New-Item -ItemType Directory -Force $downloads | Out-Null
$setup = Join-Path $downloads $installer
Get-Download "https://github.com/UB-Mannheim/tesseract/releases/download/$release/$installer" $setup $installerSha256
$best = Join-Path $downloads "eng.best.$($bestCommit.Substring(0, 12)).traineddata"
Get-Download "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/$bestCommit/eng.traineddata" $best $bestSha256

$unpacked = Join-Path ([IO.Path]::GetTempPath()) "folio-tesseract-$PID"
if (Test-Path -LiteralPath $unpacked) { Remove-Item -LiteralPath $unpacked -Recurse -Force }
& $sevenZip x $setup "-o$unpacked" -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'The Tesseract installer could not be unpacked.' }
try {
    $fast = Join-Path $unpacked 'tessdata\eng.traineddata'
    if ((Get-FileHash -LiteralPath $fast -Algorithm SHA256).Hash.ToLowerInvariant() -ne $fastSha256) {
        throw 'The installer''s English model is not the pinned one.'
    }

    # tesseract.exe and the DLLs it loads from the package, found by reading each file's imports.
    $dlls = @{}
    Get-ChildItem -LiteralPath $unpacked -Recurse -Filter *.dll | ForEach-Object { $dlls[$_.Name.ToLowerInvariant()] = $_.FullName }
    $needed = [Collections.Generic.HashSet[string]]::new()
    $queue = [Collections.Generic.Queue[string]]::new()
    $queue.Enqueue((Join-Path $unpacked 'tesseract.exe'))
    while ($queue.Count -gt 0) {
        foreach ($import in (Get-PeImports $queue.Dequeue())) {
            $key = $import.ToLowerInvariant()
            if ($dlls.ContainsKey($key) -and $needed.Add($key)) { $queue.Enqueue($dlls[$key]) }
        }
    }

    if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force }
    $bin = Join-Path $target 'bin'
    New-Item -ItemType Directory -Force $bin, (Join-Path $target 'tessdata\fast'), (Join-Path $target 'tessdata\best') | Out-Null
    foreach ($file in @((Join-Path $unpacked 'tesseract.exe')) + @($needed | ForEach-Object { $dlls[$_] })) {
        & $strip --strip-debug -o (Join-Path $bin (Split-Path -Leaf $file)) $file
        if ($LASTEXITCODE -ne 0) { throw "$file could not be stripped." }
    }
    Copy-Item -LiteralPath $fast -Destination (Join-Path $target 'tessdata\fast\eng.traineddata')
    Copy-Item -LiteralPath $best -Destination (Join-Path $target 'tessdata\best\eng.traineddata')
    Copy-Item -LiteralPath (Join-Path $unpacked 'doc\LICENSE') -Destination (Join-Path $target 'LICENSE')
    Set-Content -LiteralPath (Join-Path $target 'VERSION') -Value $versionText -NoNewline
}
finally {
    Remove-Item -LiteralPath $unpacked -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not (Test-Ready)) { throw "$target is incomplete." }
Write-Host "Tesseract $release is in $target."

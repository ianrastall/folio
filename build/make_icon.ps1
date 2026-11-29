# Draws Folio's application icon (an open book) and writes it as a multi-size .ico.
# The result is committed; run this only to change the design.
# Usage: pwsh build/make_icon.ps1
Add-Type -AssemblyName System.Drawing

$out = Join-Path $PSScriptRoot '..\src\Folio.App\Assets\AppIcon.ico'
New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null

function New-Brush([int]$r, [int]$g, [int]$b, [int]$a = 255) {
    New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb($a, $r, $g, $b))
}

function New-IconPng([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.ScaleTransform($size / 256.0, $size / 256.0)

    # Rounded tile in the Jupiter window color.
    $tile = New-Object System.Drawing.Drawing2D.GraphicsPath
    $r = 48
    $tile.AddArc(8, 8, $r * 2, $r * 2, 180, 90)
    $tile.AddArc(248 - $r * 2, 8, $r * 2, $r * 2, 270, 90)
    $tile.AddArc(248 - $r * 2, 248 - $r * 2, $r * 2, $r * 2, 0, 90)
    $tile.AddArc(8, 248 - $r * 2, $r * 2, $r * 2, 90, 90)
    $tile.CloseFigure()
    $g.FillPath((New-Brush 36 34 31), $tile)

    # Cover behind the pages.
    $cover = [System.Drawing.PointF[]]@(
        (New-Object System.Drawing.PointF 30, 74), (New-Object System.Drawing.PointF 128, 92),
        (New-Object System.Drawing.PointF 226, 74), (New-Object System.Drawing.PointF 226, 202),
        (New-Object System.Drawing.PointF 128, 220), (New-Object System.Drawing.PointF 30, 202))
    $g.FillPolygon((New-Brush 122 74 52), $cover)

    # Left and right pages, curving down to the spine.
    $left = New-Object System.Drawing.Drawing2D.GraphicsPath
    $left.AddBezier(40, 62, 70, 54, 104, 58, 124, 76)
    $left.AddLine(124, 76, 124, 206)
    $left.AddBezier(124, 206, 104, 190, 70, 186, 40, 192)
    $left.CloseFigure()
    $g.FillPath((New-Brush 240 234 222), $left)
    $right = New-Object System.Drawing.Drawing2D.GraphicsPath
    $right.AddBezier(216, 62, 186, 54, 152, 58, 132, 76)
    $right.AddLine(132, 76, 132, 206)
    $right.AddBezier(132, 206, 152, 190, 186, 186, 216, 192)
    $right.CloseFigure()
    $g.FillPath((New-Brush 250 246 238), $right)

    # Lines of text, drawn only where they stay legible.
    if ($size -ge 32) {
        $ink = New-Brush 150 140 126
        foreach ($y in 92, 112, 132, 152, 172) {
            $g.FillRectangle($ink, 56, $y, 52, 6)
            $g.FillRectangle($ink, 148, $y, 52, 6)
        }
    }

    # Bookmark ribbon.
    $ribbon = [System.Drawing.PointF[]]@(
        (New-Object System.Drawing.PointF 176, 60), (New-Object System.Drawing.PointF 196, 60),
        (New-Object System.Drawing.PointF 196, 112), (New-Object System.Drawing.PointF 186, 102),
        (New-Object System.Drawing.PointF 176, 112))
    $g.FillPolygon((New-Brush 196 66 58), $ribbon)

    $g.Dispose()
    $stream = New-Object System.IO.MemoryStream
    $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    , $stream.ToArray()
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 256
$images = foreach ($size in $sizes) { , (New-IconPng $size) }

# ICO container: a directory of PNG-compressed images.
$file = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $file
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $dimension = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $w.Write([byte]$dimension); $w.Write([byte]$dimension); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$images[$i].Length); $w.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($image in $images) { $w.Write($image) }
$w.Flush()
[System.IO.File]::WriteAllBytes($out, $file.ToArray())
[System.IO.File]::WriteAllBytes((Join-Path $PSScriptRoot '..\docs\icon-256.png'), $images[-1])
"wrote $out ($($file.Length) bytes)"

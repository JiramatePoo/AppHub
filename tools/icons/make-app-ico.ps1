# Builds app/AppHub.ico from one square PNG (the app icon: Microsoft Fluent Emoji "Toolbox" 3D, MIT; see
# app/icon/README.md). Every size is stored as a PNG entry (Windows Vista+ reads PNG at any size), scaled with
# high-quality bicubic from the source.
# Usage: powershell -File tools/icons/make-app-ico.ps1 -Source <toolbox_3d.png> [-Out app/AppHub.ico]
param(
    [Parameter(Mandatory)] [string]$Source,
    [string]$Out = ''
)
$ErrorActionPreference = 'Stop'
# ($PSScriptRoot is empty inside param defaults on Windows PowerShell 5.1.)
if (-not $Out) { $Out = Join-Path (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)) 'app\AppHub.ico' }
Add-Type -AssemblyName System.Drawing
# Sizes kept small on purpose (exe < 1 MB gate): Windows picks 16/24/32/48 for lists, title bar and taskbar and scales the
# 256 entry for Start and large views. The 256 entry is the source PNG itself when it is exactly 256 px (already optimised).
$sizes = 16, 24, 32, 48, 256
$src = [Drawing.Image]::FromFile((Resolve-Path $Source))
try {
    if ($src.Width -ne $src.Height -or $src.Width -lt 256) { throw "source must be square and at least 256 px ($($src.Width)x$($src.Height))" }
    $pngs = foreach ($s in $sizes) {
        if ($s -eq 256 -and $src.Width -eq 256 -and [IO.Path]::GetExtension($Source) -eq '.png') {
            , @($s, [IO.File]::ReadAllBytes((Resolve-Path $Source)))
            continue
        }
        $bmp = New-Object Drawing.Bitmap $s, $s, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $g = [Drawing.Graphics]::FromImage($bmp)
        $g.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::HighQuality
        $g.Clear([Drawing.Color]::Transparent)
        $g.DrawImage($src, 0, 0, $s, $s)
        $g.Dispose()
        $ms = New-Object IO.MemoryStream
        $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
        , @($s, $ms.ToArray())
    }
} finally {
    $src.Dispose()
}
# ICONDIR (6 bytes) + ICONDIRENTRY (16 bytes each) + images.
$fs = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $fs
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$pngs.Count)
$offset = 6 + 16 * $pngs.Count
foreach ($p in $pngs) {
    $s = $p[0]; $data = $p[1]
    $dim = if ($s -ge 256) { 0 } else { $s }   # 0 means 256
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$data.Length); $w.Write([uint32]$offset)
    $offset += $data.Length
}
foreach ($p in $pngs) { $w.Write([byte[]]$p[1]) }
$w.Flush()
[IO.File]::WriteAllBytes($Out, $fs.ToArray())
"wrote {0} ({1:N0} bytes, sizes {2})" -f $Out, $fs.Length, ($sizes -join ', ')

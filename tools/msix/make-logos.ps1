# Generates the MSIX logo PNGs in tools\msix\assets from assets\icons.
# No downloads: System.Drawing (part of Windows PowerShell) is enough. The .ico files hold
# PNG-compressed frames (16..256 px), so the frame that fits a size best is copied out and
# scaled to the exact size; NuViewer itself uses assets\icons\nuviewer-256.png.
# Run it again after the icons change:  powershell -File tools\msix\make-logos.ps1
param(
    [string]$IconDir = (Join-Path $PSScriptRoot '..\..\assets\icons'),
    [string]$OutDir = (Join-Path $PSScriptRoot 'assets')
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

# The programs a user starts, in the order of the manifest. NuViewer has a 256 px PNG; the
# others only .ico files (which contain a 256 px frame too, see Get-Frame).
$apps = @('NuViewer', 'NuGallery', 'NuEditor', 'NuImporter', 'NuNote', 'NuQuick')

# The frames of an .ico: size, byte offset and length of each image.
function Get-IcoFrames([string]$Path) {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $count = [BitConverter]::ToUInt16($bytes, 4)
    $frames = @()
    for ($i = 0; $i -lt $count; $i++) {
        $entry = 6 + 16 * $i
        $w = [int]$bytes[$entry]
        if ($w -eq 0) { $w = 256 }
        $frames += [pscustomobject]@{
            Size   = $w
            Bytes  = [BitConverter]::ToUInt32($bytes, $entry + 8)
            Offset = [BitConverter]::ToUInt32($bytes, $entry + 12)
        }
    }
    $frames
}

# The source picture for one app, loaded from disk: the best .ico frame for $Size (the
# smallest one at least as large, else the largest there is), or the PNG as it is.
function Get-Source([string]$App, [int]$Size) {
    $png = Join-Path $IconDir 'nuviewer-256.png'
    $ico = Join-Path $IconDir (($App.ToLower()) + '.ico')
    if ($App -eq 'NuViewer' -and (Test-Path $png)) {
        $img = [System.Drawing.Image]::FromFile($png)
        try { return (New-Object System.Drawing.Bitmap $img) } finally { $img.Dispose() }
    }
    if (-not (Test-Path $ico)) { throw "no icon for $App (expected $ico)" }
    $frames = Get-IcoFrames $ico
    $fit = $frames | Where-Object { $_.Size -ge $Size } | Sort-Object Size | Select-Object -First 1
    if (-not $fit) { $fit = $frames | Sort-Object Size | Select-Object -Last 1 }
    $all = [System.IO.File]::ReadAllBytes($ico)
    $data = New-Object byte[] $fit.Bytes
    [Array]::Copy($all, [int]$fit.Offset, $data, 0, [int]$fit.Bytes)
    # Every frame of these icons is a PNG; a plain bitmap frame falls back to System.Drawing.Icon.
    if ($data[0] -eq 0x89 -and $data[1] -eq 0x50) {
        $stream = New-Object System.IO.MemoryStream (, $data)
        $img = [System.Drawing.Image]::FromStream($stream)
        try { return (New-Object System.Drawing.Bitmap $img) } finally { $img.Dispose(); $stream.Dispose() }
    }
    $icon = New-Object System.Drawing.Icon $ico, $fit.Size, $fit.Size
    try { return $icon.ToBitmap() } finally { $icon.Dispose() }
}

# Writes one square PNG of exactly $Size pixels, transparent where the icon is.
function Save-Logo([string]$App, [int]$Size, [string]$Path) {
    $src = Get-Source $App $Size
    $dst = New-Object System.Drawing.Bitmap $Size, $Size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    try {
        $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceOver
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $g.Clear([System.Drawing.Color]::Transparent)
        $g.DrawImage($src, (New-Object System.Drawing.Rectangle 0, 0, $Size, $Size))
    } finally { $g.Dispose(); $src.Dispose() }
    New-Item -ItemType Directory -Force (Split-Path $Path) | Out-Null
    try { $dst.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png) } finally { $dst.Dispose() }
}

# Store (package) logo: the NuViewer icon, 50 px and 100 px (scale-200).
Save-Logo 'NuViewer' 50 (Join-Path $OutDir 'StoreLogo.png')
Save-Logo 'NuViewer' 100 (Join-Path $OutDir 'StoreLogo.scale-200.png')
foreach ($app in $apps) {
    # Start menu / taskbar tile and the list icon, plus the target sizes Windows asks for
    # (16-256 px) in the plated and the unplated form (unplated = no tile behind the icon).
    Save-Logo $app 150 (Join-Path $OutDir "$app\Square150x150Logo.png")
    Save-Logo $app 300 (Join-Path $OutDir "$app\Square150x150Logo.scale-200.png")
    Save-Logo $app 44 (Join-Path $OutDir "$app\Square44x44Logo.png")
    foreach ($size in 16, 24, 32, 48, 256) {
        Save-Logo $app $size (Join-Path $OutDir "$app\Square44x44Logo.targetsize-$size.png")
        Save-Logo $app $size (Join-Path $OutDir "$app\Square44x44Logo.targetsize-${size}_altform-unplated.png")
    }
}
$n = (Get-ChildItem $OutDir -Recurse -Filter *.png).Count
"wrote $n logo PNGs to $OutDir"

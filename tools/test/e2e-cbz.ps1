# CBZ paging and read mode. The archive is deliberately written out of order and Settings > List documents is off: direct
# paging must still select the explicitly opened CBZ. Messages in, window pixels out (lib.ps1).
#   tools\test\e2e-cbz.ps1 [-Exe path\to\nuviewer.exe]
param([string]$Exe)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'release\nuviewer.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
$script:Exe = $Exe
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$sandbox = Join-Path $env:TEMP "nv_cbz_$([Diagnostics.Process]::GetCurrentProcess().Id)"
New-Item -ItemType Directory -Force $sandbox | Out-Null
$oldSettings = $env:NUVIEWER_SETTINGS
$scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$cx = [int]($scr.Width / 2); $cy = [int]($scr.Height / 2)
function Key-Mods([int]$vk, [int]$mods) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds 350 }

try {
    $pages = @(
        @{ Name = '005.png'; W = 200; H = 300; Color = [System.Drawing.Color]::FromArgb(255, 0, 255) },
        @{ Name = '003.png'; W = 200; H = 300; Color = [System.Drawing.Color]::FromArgb(255, 0, 0) },
        @{ Name = '001.png'; W = 200; H = 300; Color = [System.Drawing.Color]::FromArgb(0, 0, 255) },
        @{ Name = '004.png'; W = 400; H = 200; Color = [System.Drawing.Color]::FromArgb(255, 255, 0) },
        @{ Name = '002.png'; W = 200; H = 300; Color = [System.Drawing.Color]::FromArgb(0, 255, 0) }
    )
    $media = Join-Path $sandbox 'media'; New-Item -ItemType Directory -Force $media | Out-Null
    $build = Join-Path $sandbox 'pages'; New-Item -ItemType Directory -Force $build | Out-Null
    $cbz = Join-Path $media 'book.cbz'
    $zip = [IO.Compression.ZipFile]::Open($cbz, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($p in $pages) {
            $png = Join-Path $build $p.Name
            Make-Picture $png $p.W $p.H 0 $p.Color
            $entry = $zip.CreateEntry($p.Name, [IO.Compression.CompressionLevel]::Optimal)
            $stream = $entry.Open()
            try { $bytes = [IO.File]::ReadAllBytes($png); $stream.Write($bytes, 0, $bytes.Length) } finally { $stream.Dispose() }
        }
    } finally { $zip.Dispose() }
    Make-Picture (Join-Path $media 'z_after.png') 200 300 0 ([System.Drawing.Color]::FromArgb(80, 80, 80))
    Use-Settings (Join-Path $sandbox 'settings.ini') "canvas = 000000`ndocuments = false`nfit_enlarge = 0`ntop_bar = false"

    Write-Host "`n[1] Direct paging"
    Check 'an explicitly opened CBZ is selectable with documents hidden' (Open-Viewer $cbz)
    $first = Wait-Until { $t = Title; if ($t -like '*page 1/5*') { $t } } 10000
    Check 'title reports page 1/5' ($null -ne $first) (Title)
    $c = Pixel $cx $cy
    Check 'page 1 is blue' (($c.B -gt 180) -and ($c.R -lt 90)) "$($c.R),$($c.G),$($c.B)"

    Wheel -120 $cx $cy
    $second = Wait-Until { $t = Title; if ($t -like '*page 2/5*') { $t } } 10000
    $c = Pixel $cx $cy
    Check 'wheel down reads page 2 in natural order' (($null -ne $second) -and ($c.G -gt 180) -and ($c.R -lt 90)) (Title)

    Write-Host "`n[2] Read mode spreads"
    Key 0x42 500
    $pair = Wait-Until { $t = Title; if ($t -like '*2-3/5*' -and $t -like '*page 2/5*') { $t } } 10000
    Check 'pages 2 and 3 form one spread' ($null -ne $pair) (Title)
    $left = Pixel ($cx - 120) $cy; $right = Pixel ($cx + 120) $cy
    Check 'the spread draws page 2 left and page 3 right' (($left.G -gt 180) -and ($left.R -lt 90) -and ($right.R -gt 180) -and ($right.G -lt 90)) "left=$($left.R),$($left.G),$($left.B) right=$($right.R),$($right.G),$($right.B)"

    Key-Mods 0x42 1        # Ctrl+B: right-to-left
    $left = Pixel ($cx - 120) $cy; $right = Pixel ($cx + 120) $cy
    Check 'right-to-left swaps the pages' (($left.R -gt 180) -and ($left.G -lt 90) -and ($right.G -gt 180) -and ($right.R -lt 90)) "left=$($left.R),$($left.G),$($left.B) right=$($right.R),$($right.G),$($right.B)"
    Key-Mods 0x42 1

    Wheel -120 $cx $cy
    $wide = Wait-Until { $t = Title; if ($t -like '*page 4/5*' -and $t -like '*4/5*') { $t } } 10000
    $c = Pixel $cx $cy
    Check 'a wide page stands alone and is yellow' (($null -ne $wide) -and ($c.R -gt 180) -and ($c.G -gt 180) -and ($c.B -lt 90)) (Title)

    Wheel -120 $cx $cy
    $last = Wait-Until { $t = Title; if ($t -like '*page 5/5*') { $t } } 10000
    Check 'the next spread is the last page' ($null -ne $last) (Title)
    Wheel -120 $cx $cy
    Check 'the reader stops at the last CBZ page' ((Title) -like '*page 5/5*') (Title)

    Write-Host "`n[3] Leaving the document"
    Key-Mods 0x27 1        # Ctrl+Right leaves the CBZ even while read mode is on
    $after = Wait-Until { $t = Title; if ($t -like 'z_after.png*') { $t } } 10000
    Check 'Ctrl+Right goes to the next file' ($null -ne $after) (Title)
    Key-Mods 0x25 1
    $back = Wait-Until { $t = Title; if ($t -like '*page 1/5*') { $t } } 10000
    Check 'Ctrl+Left returns to the CBZ at page 1' ($null -ne $back) (Title)

    Write-Host "`n[4] A one-page CBZ keeps file navigation in file space"
    $single = Join-Path $sandbox 'single'; New-Item -ItemType Directory -Force $single | Out-Null
    $onePng = Join-Path $build 'one.png'; Make-Picture $onePng 200 300 0 ([System.Drawing.Color]::FromArgb(0, 0, 255))
    $one = Join-Path $single 'one.cbz'
    $zip = [IO.Compression.ZipFile]::Open($one, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $entry = $zip.CreateEntry('page1.png', [IO.Compression.CompressionLevel]::Optimal)
        $stream = $entry.Open()
        try { $bytes = [IO.File]::ReadAllBytes($onePng); $stream.Write($bytes, 0, $bytes.Length) } finally { $stream.Dispose() }
    } finally { $zip.Dispose() }
    Make-Picture (Join-Path $single 'z_after.png') 200 300 0 ([System.Drawing.Color]::FromArgb(80, 80, 80))
    Use-Settings (Join-Path $sandbox 'single.ini') "canvas = 000000`ndocuments = false`nfit_enlarge = 0`ntop_bar = false"
    Check 'one-page CBZ opens' (Open-Viewer $one)
    Key 0x42 300
    Key-Mods 0x27 1
    $singleAfter = Wait-Until { $t = Title; if ($t -like 'z_after.png*') { $t } } 10000
    Check 'Ctrl+Right leaves a one-page CBZ instead of trapping on virtual page 0' ($null -ne $singleAfter) (Title)

    Write-Host "`n[5] Folder read mode treats a CBZ as a document boundary"
    $boundary = Join-Path $sandbox 'boundary'; New-Item -ItemType Directory -Force $boundary | Out-Null
    Make-Picture (Join-Path $boundary 'a.png') 200 300 0 ([System.Drawing.Color]::FromArgb(80, 80, 80))
    Copy-Item $cbz (Join-Path $boundary 'book.cbz')
    Make-Picture (Join-Path $boundary 'z.png') 200 300 0 ([System.Drawing.Color]::FromArgb(80, 80, 80))
    Use-Settings (Join-Path $sandbox 'boundary.ini') "canvas = 000000`ndocuments = true`nfit_enlarge = 0`ntop_bar = false`nread_start = 1"
    Check 'folder picture opens' (Open-Viewer (Join-Path $boundary 'a.png'))
    Key 0x42 300
    Key 0x27 300
    $entered = Wait-Until { $t = Title; if ($t -like '*page 1/5*') { $t } } 10000
    Check 'the next spread enters the CBZ instead of skipping it as a folder page' ($null -ne $entered) (Title)
}
finally {
    Stop-Started
    Close-Viewer
    $env:NUVIEWER_SETTINGS = $oldSettings
    Remove-Item -Recurse -Force $sandbox -ErrorAction SilentlyContinue
}
Write-Host ("`n{0} passed, {1} failed, {2} skipped" -f $script:pass, $script:fail, $script:skip)
if ($script:fail -gt 0) { exit 1 }

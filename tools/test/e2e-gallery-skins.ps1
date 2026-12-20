# NuGallery: the skin colours of the toolbar buttons and of the first-run hint, in four skins (Nu Dark, Nu Light, Azure,
# Marigold). For each one it measures the pixels of a toolbar button and of the hint box and logs the WCAG contrast of
# their text against their background. Fresh scratch state / settings / caches; messages in, window pixels out.
#   tools\test\e2e-gallery-skins.ps1 [-Dir <folder with nugallery.exe>] [-Shots <folder for the pictures>]
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'debug' } else { Join-Path $PSScriptRoot '..\..\target\debug' }),
    [string]$Shots = (Join-Path $env:TEMP 'nv-gallery-skins')
)
. (Join-Path $PSScriptRoot 'lib.ps1')
$g = Join-Path $Dir 'nugallery.exe'
if (-not (Test-Path $g)) { throw "missing $g" }
if (Get-Process nugallery -ErrorAction SilentlyContinue) { Write-Host 'a NuGallery is already running (maybe yours): close it first so the test gets its own window'; exit 2 }
New-Item -ItemType Directory -Force $Shots | Out-Null
$root = Join-Path $env:TEMP 'nug_skins'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory $root | Out-Null
$cols = @([System.Drawing.Color]::FromArgb(30,60,200),[System.Drawing.Color]::FromArgb(30,160,60),[System.Drawing.Color]::FromArgb(200,160,30))
for ($i = 1; $i -le 14; $i++) { Make-Picture (Join-Path $root ("pic{0:00}.png" -f $i)) 280 200 70 $cols[$i % 3] }
$st = Join-Path $env:TEMP 'nug_skins_state'; New-Item -ItemType Directory $st -Force | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`nskin = nu-dark`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null

# WCAG relative luminance and contrast, from the pixels of a screenshot (same formula as nv_text::skin).
function Lum([int]$R, [int]$G, [int]$B) {
    $f = { param($v) $v = $v / 255.0; if ($v -le 0.03928) { $v / 12.92 } else { [math]::Pow(($v + 0.055) / 1.055, 2.4) } }
    0.2126 * (& $f $R) + 0.7152 * (& $f $G) + 0.0722 * (& $f $B)
}
# The most common colour in a region (the background) and the pixel furthest from it (the text).
function Region-Colours($bmp, [int]$x0, [int]$y0, [int]$x1, [int]$y1) {
    $hist = @{}
    for ($y = $y0; $y -lt $y1; $y++) {
        for ($x = $x0; $x -lt $x1; $x++) {
            $c = $bmp.GetPixel($x, $y); $k = "$($c.R),$($c.G),$($c.B)"
            if ($hist.ContainsKey($k)) { $hist[$k]++ } else { $hist[$k] = 1 }
        }
    }
    $bgKey = ($hist.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 1).Key
    $b = $bgKey.Split(',') | ForEach-Object { [int]$_ }
    $bgL = Lum $b[0] $b[1] $b[2]
    $best = 0.0; $bestKey = $bgKey
    foreach ($k in $hist.Keys) {
        $p = $k.Split(',') | ForEach-Object { [int]$_ }
        $l = Lum $p[0] $p[1] $p[2]
        $c = ([math]::Max($l, $bgL) + 0.05) / ([math]::Min($l, $bgL) + 0.05)
        if ($c -gt $best) { $best = $c; $bestKey = $k }
    }
    [pscustomobject]@{ Bg = $bgKey; Fg = $bestKey; Contrast = $best; BgLum = $bgL }
}

$gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
try {
    $script:win = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 25000
    Start-Sleep -Milliseconds 1800
    $d = [In]::GetDpiForWindow($script:win) / 96.0
    $cs = Client-Size
    $wr = New-Object In+RECT; [void][In]::GetWindowRect($script:win, [ref]$wr)
    $pt = New-Object In+POINT; $pt.X = 0; $pt.Y = 0; [void][In]::ClientToScreen($script:win, [ref]$pt)
    $ox = $pt.X - $wr.L; $oy = $pt.Y - $wr.T
    Write-Host ("client {0}x{1}, dpi scale {2:0.00}, window offset {3},{4}" -f $cs[0], $cs[1], $d, $ox, $oy)

    $ids = 'nu-dark', 'nu-light', 'azure', 'marigold'
    foreach ($id in $ids) {
        if ($id -ne 'nu-dark') {
            Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`nskin = $id`r`n" -Encoding ASCII
            Start-Sleep -Milliseconds 1700   # the gallery looks at the settings file once a second
        }
        $bmp = Grab
        $bmp.Save((Join-Path $Shots "10-gallery-$id.png"), [System.Drawing.Imaging.ImageFormat]::Png)
        # The Previous button of the toolbar: chrome.rs lays it out at 50,5 .. 84,39 (logical pixels).
        $tb = Region-Colours $bmp ([int](($ox + 52 * $d))) ([int](($oy + 7 * $d))) ([int](($ox + 82 * $d))) ([int](($oy + 37 * $d)))
        # The first-run hint: a Tip at (w/2-280, 56) drawn 14 right and 20 down of that, 2 lines of 13 px text.
        $hx = [int](($cs[0] * 0.5 - 280 * $d)); if ($hx -lt (8 * $d)) { $hx = [int](8 * $d) }
        $hy = [int](56 * $d)
        $hb = Region-Colours $bmp ([int](($ox + $hx + 16 * $d))) ([int](($oy + $hy + 22 * $d))) ([int](($ox + $hx + 200 * $d))) ([int](($oy + $hy + 48 * $d)))
        $bmp.Dispose()
        Write-Host ("      {0,-9} toolbar bg #{1} text #{2} contrast {3:N2}  |  hint bg #{4} text #{5} contrast {6:N2}" -f $id, $tb.Bg, $tb.Fg, $tb.Contrast, $hb.Bg, $hb.Fg, $hb.Contrast)
        Check "$id : the toolbar button text reads (>= 4.5)" ($tb.Contrast -ge 4.5) "contrast $([math]::Round($tb.Contrast, 2))"
        Check "$id : the hint text reads (>= 4.5)" ($hb.Contrast -ge 4.5) "contrast $([math]::Round($hb.Contrast, 2))"
        $light = $id -in @('nu-light', 'azure', 'marigold')
        Check "$id : the toolbar button is $(if ($light) { 'light' } else { 'dark' }) like its skin" (($tb.BgLum -gt 0.5) -eq $light) "bg luminance $([math]::Round($tb.BgLum, 2))"
        Check "$id : the hint box is $(if ($light) { 'light' } else { 'dark' }) like its skin" (($hb.BgLum -gt 0.5) -eq $light) "bg luminance $([math]::Round($hb.BgLum, 2))"
    }
}
finally {
    if (-not $gp.HasExited) { $gp.Kill() }
    Stop-Started
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "`n$script:pass passed, $script:fail failed, $script:skip skipped.  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }

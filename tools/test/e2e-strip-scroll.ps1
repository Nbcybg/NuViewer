# The film strip's scroll bar (S4): dragging the thumb moves the list and keeps the grab point under the
# pointer, a press on the track pages, a double click on the bar is two presses (never fullscreen), the wheel
# still scrolls, and none of it changes the picture in the window. Messages in, window pixels out (PrintWindow
# flag 2, see lib.ps1); every picture has its own flat colour, so one pixel says which row is where.
#   tools\test\e2e-strip-scroll.ps1 [-Dir <folder with the exes>]
param([string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }))
$ErrorActionPreference = 'Stop'
$script:Exe = Join-Path $Dir 'nuviewer.exe'
. (Join-Path $PSScriptRoot 'lib.ps1')
if (-not (Test-Path $script:Exe)) { Write-Host "no nuviewer.exe in $Dir"; exit 2 }

$N = 60
$base = Join-Path $env:TEMP ('nv_strip_' + [Guid]::NewGuid().ToString('N').Substring(0, 6))
New-Item -ItemType Directory -Force $base | Out-Null
$env:NUVIEWER_SETTINGS = Join-Path $base 'settings.ini'
$env:NUGALLERY_STATE = Join-Path $base 'gallery'
$env:LOCALAPPDATA = Join-Path $base 'local'
New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$pics = Join-Path $base 'pics'
New-Item -ItemType Directory -Force $pics | Out-Null
Use-Settings $env:NUVIEWER_SETTINGS "start_fullscreen = 0`nfilm_strip = 1`nsidebar = 0`ncanvas = 204060"

# 60 clearly different flat colours (each channel 35 apart at least, none near the strip's dark grey).
$palette = @()
foreach ($r in 35, 90, 145, 200, 255) {
    foreach ($g in 35, 90, 145, 200, 255) {
        foreach ($b in 35, 90, 145, 200, 255) {
            if ([math]::Max($r, [math]::Max($g, $b)) -ge 120) { $palette += , @($r, $g, $b) }
        }
    }
}
function Pic-Color([int]$i) { [System.Drawing.Color]::FromArgb($palette[$i][0], $palette[$i][1], $palette[$i][2]) }
# Which picture a pixel colour is (nearest of the 60), or -1 when it is none of them.
function Pic-Index([System.Drawing.Color]$c) {
    $best = -1; $bd = 1e9
    for ($i = 0; $i -lt $N; $i++) {
        $p = Pic-Color $i
        $dr = $c.R - $p.R; $dg = $c.G - $p.G; $db = $c.B - $p.B
        $dd = $dr * $dr + $dg * $dg + $db * $db
        if ($dd -lt $bd) { $bd = $dd; $best = $i }
    }
    if ($bd -gt 784) { return -1 }   # more than 28 away from every picture: a tile, the panel, the thumb
    return $best
}

# Where the client area starts in the PrintWindow bitmap (a windowed window has a frame and a title bar).
$script:ox = 0; $script:oy = 0
function Set-Client-Origin {
    $r = New-Object In+RECT; [void][In]::GetWindowRect($script:win, [ref]$r)
    $p = New-Object In+POINT; $p.X = 0; $p.Y = 0
    [void][In]::ClientToScreen($script:win, [ref]$p)
    $script:ox = $p.X - $r.L; $script:oy = $p.Y - $r.T
}
function At($b, [int]$x, [int]$y) { $b.GetPixel($x + $script:ox, $y + $script:oy) }
function Row-At($b, [int]$x, [int]$y) { Pic-Index (At $b $x $y) }
function Shot-Row([int]$x, [int]$y) { $b = Grab; $r = Row-At $b $x $y; $b.Dispose(); return $r }
function Wait-Row([int]$x, [int]$y, [int]$want, [int]$tries = 40) {
    for ($i = 0; $i -lt $tries; $i++) {
        if ((Shot-Row $x $y) -eq $want) { return $true }
        Start-Sleep -Milliseconds 250
    }
    return $false
}
# Wait until the row at (x, y) is one the condition accepts (a thumbnail may still be decoding); its last value.
function Wait-Row-When([int]$x, [int]$y, [scriptblock]$ok, [int]$tries = 40) {
    $r = -1
    for ($i = 0; $i -lt $tries; $i++) {
        $r = Shot-Row $x $y
        if (& $ok $r) { return $r }
        Start-Sleep -Milliseconds 250
    }
    return $r
}
# First and last client y of the scroll thumb: the bright run in the last two pixels of the window.
function Thumb-Range {
    $b = Grab
    $x = $script:ox + $cw - 2
    $top = -1; $bot = -1
    for ($y = $script:oy; $y -lt $script:oy + $ch; $y++) {
        $c = $b.GetPixel($x, $y)
        if ((($c.R + $c.G + $c.B) / 3) -gt 90) { if ($top -lt 0) { $top = $y - $script:oy }; $bot = $y - $script:oy }
    }
    $b.Dispose()
    return @($top, $bot)
}
function Title-Is-First { (Title) -like 'p01.png*' }
function Still-Windowed { ([In]::GetWindowLong($script:win, -16) -band 0x00C00000) -ne 0 }

try {
    1..$N | ForEach-Object { Make-Picture (Join-Path $pics ('p{0:00}.png' -f $_)) 200 200 0 (Pic-Color ($_ - 1)) }

    Check 'the viewer opens the first picture' (Open-Viewer "$pics\p01.png" @('--windowed')) (Title)
    if (-not $script:win -or $script:win -eq [IntPtr]::Zero) { throw 'the viewer did not open' }
    Set-Client-Origin
    $sz = Client-Size; $cw = $sz[0]; $ch = $sz[1]
    $d = [In]::GetDpiForWindow($script:win) / 96.0
    # The strip's layout in client pixels (strip.rs: BAR_W, PAD, CELL, GAP, CHIP_H, CHIP_GAP).
    $headerH = 66.4 * $d; $listTop = 72.4 * $d; $pitch = 158.0 * $d; $cell = 152.0 * $d
    $x0 = $cw - 176.0 * $d + 12.0 * $d
    $sampleX = [int]($x0 + $cell / 2); $sampleY = [int]($listTop + $cell / 2)
    $sbX = $cw - 1                    # the very last pixel of the window must take the mouse
    $contentH = $listTop + $N * $pitch + 6.0 * $d
    $trackH = $ch - $headerH
    $thumbH = [math]::Max(28.0 * $d, [math]::Min($trackH, $trackH * $trackH / ($contentH - $headerH)))

    Key 0x4C 700                      # L: the strip stays open
    Check 'the strip shows the first picture at the top' (Wait-Row $sampleX $sampleY 0) "row $(Shot-Row $sampleX $sampleY)"
    $tr0 = Thumb-Range
    Check 'the scroll bar has a thumb at the top' ($tr0[0] -ge [int]$headerH - 2 -and $tr0[1] -gt $tr0[0]) "thumb $($tr0[0])..$($tr0[1])"

    # [1] Drag the thumb down in steps: the list follows and the thumb is lower.
    $grabY = [int](($tr0[0] + $tr0[1]) / 2)
    Btn-Down $sbX $grabY
    Btn-Move $sbX ($grabY + 40)
    Btn-Move 100 ($grabY + 80)          # out of the bar sideways: the window keeps the mouse, the drag goes on
    Btn-Move $sbX ($grabY + 120)
    Btn-Move $sbX ($grabY + 160)
    Btn-Up $sbX ($grabY + 160)
    $rowDown = Wait-Row-When $sampleX $sampleY { param($r) $r -gt 0 }
    $tr1 = Thumb-Range
    Check "dragging the thumb down moved the list  [row $rowDown]" ($rowDown -gt 0)
    Check "the thumb is lower after the drag  [$($tr0[0]) -> $($tr1[0])]" ($tr1[0] -gt $tr0[0])
    Check 'and the picture in the window did not change' (Title-Is-First) (Title)

    # [2] After the release, a move without the button does not scroll.
    Btn-Move $sbX ($grabY + 220) $false
    $rowStill = Shot-Row $sampleX $sampleY
    Check "a move without the button does not scroll  [$rowDown -> $rowStill]" ($rowStill -eq $rowDown)

    # [3] A press on the track below the thumb pages down (the gallery centres the thumb on the click).
    $trackY = $ch - 20
    Btn-Down $sbX $trackY
    Btn-Up $sbX $trackY
    $rowPage = Wait-Row-When $sampleX $sampleY { param($r) $r -gt $rowStill }
    Check "a press on the track pages  [row $rowStill -> $rowPage]" ($rowPage -gt $rowStill)

    # [4] Drag to the very end: the last picture is shown; then back to the top: the first one again.
    $tr = Thumb-Range
    $gy = [int](($tr[0] + $tr[1]) / 2)
    Btn-Down $sbX $gy
    Btn-Move $sbX ([int]($ch * 0.6)); Btn-Move $sbX ([int]($ch * 0.85)); Btn-Move $sbX ($ch - 2)
    Btn-Up $sbX ($ch - 2)
    Check 'dragged to the very end: the last picture is shown' (Wait-Row $sampleX ([int]($ch - 30)) ($N - 1)) "row $(Shot-Row $sampleX ([int]($ch - 30)))"
    $tr = Thumb-Range
    $gy = [int](($tr[0] + $tr[1]) / 2)
    Btn-Down $sbX $gy
    Btn-Move $sbX ([int]($headerH + $thumbH)); Btn-Move $sbX 2
    Btn-Up $sbX 2
    Check 'dragged back to the top: the first picture is shown again' (Wait-Row $sampleX $sampleY 0) "row $(Shot-Row $sampleX $sampleY)"
    Check 'the picture in the window is still the first one' (Title-Is-First) (Title)

    # [5] A double click on the bar is two presses, not fullscreen.
    $tr = Thumb-Range
    $dy = [int](($tr[0] + $tr[1]) / 2)
    Btn-Down $sbX $dy; Btn-Up $sbX $dy
    [void][In]::PostMessage($script:win, 0x0203, [IntPtr]1, (Pack $sbX $dy)); Start-Sleep -Milliseconds 250
    Btn-Up $sbX $dy
    Check 'a double click on the bar does not go fullscreen' (Still-Windowed)
    Check 'and does not change the picture either' (Title-Is-First) (Title)

    # [6] The wheel over the strip still scrolls it.
    $rowBefore = Shot-Row $sampleX $sampleY
    $wpt = Client-To-Screen ([int]$x0) $sampleY
    Wheel -120 $wpt[0] $wpt[1]
    $rowAfter = Wait-Row-When $sampleX $sampleY { param($r) $r -gt $rowBefore }
    Check "the wheel over the strip still scrolls  [row $rowBefore -> $rowAfter]" ($rowAfter -gt $rowBefore)
    Check 'and the wheel does not change the picture' (Title-Is-First) (Title)
} catch {
    Check "unexpected error: $($_.Exception.Message)" $false
} finally {
    Stop-Started
    Close-Viewer
    Remove-Item -Recurse -Force $base -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "pass=$($script:pass) fail=$($script:fail)"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })

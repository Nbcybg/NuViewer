# View lock (Ctrl+Shift+L): next / previous keeps the zoom, pan and base view while it is on; with it off a new
# picture starts at its base view as before. Messages in, window pixels out (see lib.ps1): it never touches your
# real mouse or keyboard, and it reads its own settings file.
#   tools\test\e2e-view-lock.ps1 [-Exe path\to\nuviewer.exe]
param([string]$Exe)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'release\nuviewer.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
$script:Exe = $Exe
. (Join-Path $PSScriptRoot 'lib.ps1')

$sandbox = Join-Path $env:TEMP "nv_viewlock_$([Diagnostics.Process]::GetCurrentProcess().Id)"
New-Item -ItemType Directory -Force $sandbox | Out-Null
$env:LOCALAPPDATA = Join-Path $sandbox 'local'
New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$pics = Join-Path $sandbox 'pics'
New-Item -ItemType Directory -Force $pics | Out-Null
Make-Picture "$pics\a.png" 800 600 60
Make-Picture "$pics\b.png" 800 600 60
Use-Settings (Join-Path $sandbox 'settings.ini') "start_fullscreen = 0"
$scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$cx = [int]($scr.Width / 2); $cy = [int]($scr.Height / 2)

# WM_NV_INJECT_KEY (0x8001): 1 ctrl, 2 shift, 4 alt.
function Key-Mods([int]$vk, [int]$mods) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds 350 }

# The green marker's box (width, height, centre x, centre y), searched around the middle of the window.
function Square {
    $b = Grab; $w = $b.Width; $h = $b.Height; $b.Dispose()
    return Green-Box ([int]($w / 2)) ([int]($h / 2)) ([int]([math]::Min($w, $h) / 2 - 20))
}

try {
    Check 'opens a.png' (Open-Viewer "$pics\a.png" @('--windowed')) (Title)
    Start-Sleep -Milliseconds 500
    $fit = Square
    Check 'the marker is found at fit' ($fit[0] -gt 0) "width $($fit[0])"

    Key 0x32 600   # 2: twice the fit view
    $z2 = Square
    Check "2 zooms to twice the fit size  [$($fit[0]) -> $($z2[0])]" (InRange $z2[0] ($fit[0] * 1.9) ($fit[0] * 2.1)) "width $($z2[0])"

    Btn-Down $cx $cy; Btn-Move ($cx + 120) ($cy + 60); Btn-Up ($cx + 120) ($cy + 60)
    $panned = Square
    Check 'dragging pans the zoomed picture' ((InRange $panned[2] ($z2[2] + 100) ($z2[2] + 140)) -and (InRange $panned[3] ($z2[3] + 40) ($z2[3] + 80))) "centre $($z2[2]),$($z2[3]) -> $($panned[2]),$($panned[3])"

    Key-Mods 0x4C 3   # Ctrl+Shift+L: lock the view
    Key 0x27 900      # next picture
    [void](Wait-Until { (Title) -like 'b.png*' } 4000); Start-Sleep -Milliseconds 700
    $locked = Square
    Check "locked: next keeps the zoom  [$($panned[0]) -> $($locked[0])]" (InRange $locked[0] ($panned[0] - 4) ($panned[0] + 4))
    Check "locked: next keeps the pan  [$($panned[2]),$($panned[3]) -> $($locked[2]),$($locked[3])]" ((InRange $locked[2] ($panned[2] - 4) ($panned[2] + 4)) -and (InRange $locked[3] ($panned[3] - 4) ($panned[3] + 4)))

    Key 0x25 900      # previous picture
    [void](Wait-Until { (Title) -like 'a.png*' } 4000); Start-Sleep -Milliseconds 700
    $back = Square
    Check "locked: previous keeps it too  [$($back[0]) at $($back[2]),$($back[3])]" ((InRange $back[0] ($panned[0] - 4) ($panned[0] + 4)) -and (InRange $back[2] ($panned[2] - 4) ($panned[2] + 4)))

    Key-Mods 0x4C 3   # unlock
    Key 0x27 900
    [void](Wait-Until { (Title) -like 'b.png*' } 4000); Start-Sleep -Milliseconds 700
    $unlocked = Square
    Check "unlocked: next resets to fit  [$($fit[0]) vs $($unlocked[0])]" (InRange $unlocked[0] ($fit[0] - 4) ($fit[0] + 4))
    Check "unlocked: and the pan is gone  [centre $($unlocked[2]),$($unlocked[3])]" ((InRange $unlocked[2] ($fit[2] - 4) ($fit[2] + 4)) -and (InRange $unlocked[3] ($fit[3] - 4) ($fit[3] + 4)))
} finally {
    Stop-Started
    Close-Viewer
}

Write-Host ""
Write-Host "passed $($script:pass), failed $($script:fail), skipped $($script:skip)"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })

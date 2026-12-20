# Compare mode: pin a reference (Ctrl+Shift+P), then split (divider drag and wheel), blink and onion
# skin against it while next / previous change the picture. Messages in, window pixels out (see
# lib.ps1): it never touches your real mouse or keyboard, and it reads its own settings file.
#   tools\test\e2e-compare.ps1 [-Exe path\to\nuviewer.exe] [-Width 4000 -Height 3000] [-GpuMb 256 -CompareMb 256]
param([string]$Exe, [int]$Width = 800, [int]$Height = 600, [int]$GpuMb = 0, [int]$CompareMb = 0)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'release\nuviewer.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
$script:Exe = $Exe
. (Join-Path $PSScriptRoot 'lib.ps1')

$sandbox = Join-Path $env:TEMP "nv_compare_$([Diagnostics.Process]::GetCurrentProcess().Id)"
New-Item -ItemType Directory -Force $sandbox | Out-Null
$env:LOCALAPPDATA = Join-Path $sandbox 'local'
New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$pics = Join-Path $sandbox 'pics'
New-Item -ItemType Directory -Force $pics | Out-Null
# Two flat colours: the current picture is blue, the reference red (no marker square to confuse the samples).
Make-Picture "$pics\a.png" $Width $Height 0 ([System.Drawing.Color]::FromArgb(220, 20, 20))
Make-Picture "$pics\b.png" $Width $Height 0 ([System.Drawing.Color]::FromArgb(20, 20, 220))
Make-Picture "$pics\c.png" ([int]($Width / 2)) ([int]($Height / 2)) 0 ([System.Drawing.Color]::FromArgb(20, 200, 20))
$settingLines = "start_fullscreen = 0"
if ($GpuMb -gt 0) { $settingLines += "`ngpu_limit_mb = $GpuMb" }
if ($CompareMb -gt 0) { $settingLines += "`ncompare_gpu_limit_mb = $CompareMb" }
Use-Settings (Join-Path $sandbox 'settings.ini') $settingLines
$env:NUVIEWER_TIMINGS = '1'   # the title then carries the GPU texture total, for the measurements below

# WM_NV_INJECT_KEY (0x8001): 1 ctrl, 2 shift, 4 alt.
function Key-Mods([int]$vk, [int]$mods) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds 400 }
function Red($c) { $c.R -gt 150 -and $c.B -lt 100 }
function Blue($c) { $c.B -gt 150 -and $c.R -lt 100 }
function Gpu-MB { if ((Title) -match 'gpu ([0-9.]+) MB') { [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) } else { -1 } }
function Compare-Ms { if ((Title) -match 'compare ([0-9.]+) ms') { [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) } else { -1 } }

try {
    Check 'opens a.png' (Open-Viewer "$pics\a.png" @('--windowed')) (Title)
    $bmp = Grab; $w = $bmp.Width; $h = $bmp.Height; $bmp.Dispose()
    $cw = (Client-Size)[0]
    $mid = [int]($h / 2)

    $gpu0 = Gpu-MB
    Key-Mods 0x50 3       # Ctrl+Shift+P: pin a.png as the reference
    Start-Sleep -Milliseconds 300
    $gpu1 = Gpu-MB
    Check 'pinning the picture already on the GPU adds no texture' ($gpu0 -ge 0 -and $gpu0 -eq $gpu1) "$gpu0 -> $gpu1 MB"
    Key 0x27 900          # next picture: b.png on screen, a.png still the reference
    [void](Wait-Until { (Title) -like 'b.png*' -and (Title) -notlike '*loading*' } 20000); Start-Sleep -Milliseconds 700

    $l = Pixel ([int]($w * 0.3)) $mid
    $r = Pixel ([int]($w * 0.7)) $mid
    Check 'split: the picture on screen is on the left' (Blue $l) "rgb $($l.R),$($l.G),$($l.B)"
    Check 'split: the reference is on the right' (Red $r) "rgb $($r.R),$($r.G),$($r.B)"
    $cmp = Compare-Ms
    Check "compare drawing stays under 0.1 ms of CPU time  [$cmp ms]" ($cmp -ge 0 -and $cmp -le 0.1)

    # Drag the divider from the middle to a quarter of the width: the reference half grows.
    Btn-Down ([int]($cw / 2)) $mid; Btn-Move ([int]($cw / 4)) $mid; Btn-Up ([int]($cw / 4)) $mid
    $moved = Pixel ([int]($w * 0.45)) $mid
    Check 'dragging the divider moves the split' (Red $moved) "rgb $($moved.R),$($moved.G),$($moved.B) at 45%"

    # Wheel over the divider: the split moves by 10% (one notch), so 30% is the picture again.
    # (WM_MOUSEWHEEL carries screen coordinates, unlike the button messages.)
    $wheel = Client-To-Screen ([int]($cw / 4)) $mid
    Wheel 120 $wheel[0] $wheel[1]
    $after = Pixel ([int]($w * 0.30)) $mid
    Check 'the wheel over the divider adjusts the split' (Blue $after) "rgb $($after.R),$($after.G),$($after.B) at 30%"

    # Blink: the two pictures alternate.
    Key-Mods 0x4D 3       # Ctrl+Shift+M: split -> blink
    $seenRed = $false; $seenBlue = $false
    for ($i = 0; $i -lt 10; $i++) {
        $c = Pixel ([int]($w / 2)) $mid
        if (Red $c) { $seenRed = $true }
        if (Blue $c) { $seenBlue = $true }
        Start-Sleep -Milliseconds 140
    }
    Check 'blink alternates the picture and the reference' ($seenRed -and $seenBlue) "red seen $seenRed, blue seen $seenBlue"

    # Onion skin: the reference over the picture with 40%, so the sample is a mix of both.
    Key-Mods 0x4D 3       # blink -> onion skin
    Start-Sleep -Milliseconds 300
    $o = Pixel ([int]($w / 2)) $mid
    Check 'onion skin mixes both pictures' ($o.R -gt 50 -and $o.B -gt 50 -and $o.R -lt 180 -and $o.B -gt 80) "rgb $($o.R),$($o.G),$($o.B)"

    # Unpin: the plain picture again.
    Key-Mods 0x50 3
    Start-Sleep -Milliseconds 400
    $plain = Pixel ([int]($w / 2)) $mid
    Check 'unpinning closes compare' (Blue $plain) "rgb $($plain.R),$($plain.G),$($plain.B)"

    # A reference of another size is refused (phase 1): the picture on screen stays alone, with a message.
    Key-Mods 0x50 3       # pin b.png
    Key 0x27 900          # next: c.png, 400 x 300
    [void](Wait-Until { (Title) -like 'c.png*' -and (Title) -notlike '*loading*' } 20000); Start-Sleep -Milliseconds 700
    $small = Pixel ([int]($w / 2)) $mid
    Check 'a different-sized reference is not drawn' ($small.G -gt 150 -and $small.B -lt 100) "rgb $($small.R),$($small.G),$($small.B)"
    Key-Mods 0x50 3
} finally {
    Stop-Started
    Close-Viewer
}

Write-Host ""
Write-Host "passed $($script:pass), failed $($script:fail), skipped $($script:skip)"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })

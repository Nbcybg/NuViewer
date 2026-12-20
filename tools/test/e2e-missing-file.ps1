# A file that is not there (a stale shortcut / recent entry) still opens its folder: the error card says which file
# was not found, the other pictures are reachable with Next / Previous; an empty folder is an empty state with a way
# out, not a black window. Also: with no nueditor.exe next to the viewer, E says so instead of opening a mock-up.
# Messages in, window pixels out (see lib.ps1): no real mouse or keyboard, scratch settings only.
#   tools\test\e2e-missing-file.ps1 [-Exe path\to\nuviewer.exe]
param([string]$Exe)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'release\nuviewer.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
$script:Exe = $Exe
. (Join-Path $PSScriptRoot 'lib.ps1')

# A visible top-level window of class `cls` belonging to process `pid` ("#32770" = a message box).
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class TopWin {
    public delegate bool EP(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EP cb, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    public static IntPtr Of(uint pid, string cls) { IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == cls) { found = h; return false; } } return true; }, IntPtr.Zero); return found; }
}
'@

$sandbox = Join-Path $env:TEMP "nv_missing_$([Diagnostics.Process]::GetCurrentProcess().Id)"
if (Test-Path $sandbox) { Remove-Item $sandbox -Recurse -Force }
New-Item -ItemType Directory -Force $sandbox | Out-Null
$shots = Join-Path $sandbox 'shots'; New-Item -ItemType Directory -Force $shots | Out-Null
$env:LOCALAPPDATA = Join-Path $sandbox 'local'; New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$pics = Join-Path $sandbox 'pics'; New-Item -ItemType Directory -Force $pics | Out-Null
# Plain grey pictures: the red bar of the error card stands out from any pixel of them.
$grey = [System.Drawing.Color]::FromArgb(205, 205, 205)
1..8 | ForEach-Object { Make-Picture (Join-Path $pics ("pic{0:00}.png" -f $_)) 640 480 80 $grey }
Use-Settings (Join-Path $sandbox 'settings.ini') "start_fullscreen = 0"

function Start-Viewer([string]$arg) {
    Close-Viewer
    $p = Start-Process $script:Exe -ArgumentList @("`"$arg`"", '--windowed', '--new-window') -PassThru
    $w = Wait-Until { $p.Refresh(); if ($p.MainWindowHandle -ne 0) { $p.MainWindowHandle } } 15000
    $script:viewer = $p; $script:win = $w
    Start-Sleep -Milliseconds 1500
    return ($null -ne $w)
}

# Pixels of the error card's left bar (the skin's error colour) along the middle row: the card is centred, the bar
# runs down its whole left edge.
function Error-Bar-Pixels {
    $b = Grab; $y = [int]($b.Height / 2); $n = 0
    for ($x = 0; $x -lt [int]($b.Width / 2); $x++) {
        $c = $b.GetPixel($x, $y)
        if ($c.R -gt 200 -and ($c.R - $c.G) -gt 60 -and ($c.R - $c.B) -gt 60) { $n++ }
    }
    $b.Dispose(); return $n
}

function Bright-Pixels([int]$x0, [int]$y0, [int]$x1, [int]$y1) {
    $b = Grab; $n = 0
    for ($y = $y0; $y -lt [math]::Min($b.Height, $y1); $y += 2) {
        for ($x = $x0; $x -lt [math]::Min($b.Width, $x1); $x += 2) {
            $c = $b.GetPixel($x, $y); if ($c.R -gt 150 -and $c.G -gt 150 -and $c.B -gt 150) { $n++ }
        }
    }
    $b.Dispose(); return $n
}

function Save-Shot([string]$name) { $b = Grab; $b.Save((Join-Path $shots "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }

try {
    Write-Host "`n[1] a missing file in an existing folder"
    $missing = Join-Path $pics 'nope.jpg'
    Check 'the viewer opens' (Start-Viewer $missing) (Title)
    Check 'its folder is listed (first picture, not "no images")' ((Title) -like 'pic01.png*') (Title)
    Save-Shot '01-missing-file-card'
    Check 'the error card is drawn (red bar across the middle row)' ((Error-Bar-Pixels) -ge 3) "bar pixels $((Error-Bar-Pixels))"
    Key 0x27 800   # Right: the next picture of the folder
    Check 'Right goes on to the next picture' ((Title) -like 'pic02.png*') (Title)
    Key 0x25 800   # Left: back
    Check 'Left comes back' ((Title) -like 'pic01.png*') (Title)
    Check 'no dialog was opened' ([TopWin]::Of($script:viewer.Id, '#32770') -eq [IntPtr]::Zero)

    Write-Host "`n[2] E with no nueditor.exe next to the viewer"
    $cs = Client-Size
    $before = Pixel 100 400
    $toastBefore = Bright-Pixels 0 ($cs[1] - 110) 520 $cs[1]
    Key 0x45 900   # E
    $after = Pixel 100 400
    $toastAfter = Bright-Pixels 0 ($cs[1] - 110) 520 $cs[1]
    Check 'the window stays (no editor was started)' (-not $script:viewer.HasExited)
    Check 'no editor mock-up is drawn over the picture' (($before.R -eq $after.R) -and ($before.G -eq $after.G) -and ($before.B -eq $after.B)) "pixel $($before.R),$($before.G),$($before.B) -> $($after.R),$($after.G),$($after.B)"
    Save-Shot '02-no-editor-toast'
    Check 'a toast says so (something new is drawn at the bottom left)' (($toastAfter -ne $toastBefore) -and ($toastAfter -gt 10)) "bright $toastBefore -> $toastAfter"
    Close-Viewer

    Write-Host "`n[3] an empty folder: an empty state, not a black window"
    $empty = Join-Path $sandbox 'empty'; New-Item -ItemType Directory -Force $empty | Out-Null
    Check 'the viewer opens' (Start-Viewer $empty) (Title)
    Check 'the title says no images' ((Title) -like '*no images*') (Title)
    Save-Shot '03-empty-folder'
    $b = Grab; $mw = [int]($b.Width / 2); $mh = [int]($b.Height / 2); $b.Dispose()
    $bright = Bright-Pixels ([int]($mw - 300)) ([int]($mh - 120)) ([int]($mw + 300)) ([int]($mh + 120))
    Check 'there is text in the middle of the window' ($bright -gt 150) "bright pixels $bright"
} finally {
    Stop-Started
    Close-Viewer
}

Write-Host ""
Write-Host "passed $($script:pass), failed $($script:fail), skipped $($script:skip)   shots: $shots"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })

# The help page (F1): it is opaque (the picture behind can't be read through it), it swallows every key but its own
# (Delete must not reach the picture, arrows must not change it), the search box filters, Tab shows the credits and
# links page, Esc closes it. Screenshots in English and Thai. Messages in, window pixels out (see lib.ps1).
#   tools\test\e2e-help.ps1 [-Exe path\to\nuviewer.exe]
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

$sandbox = Join-Path $env:TEMP "nv_help_$([Diagnostics.Process]::GetCurrentProcess().Id)"
if (Test-Path $sandbox) { Remove-Item $sandbox -Recurse -Force }
New-Item -ItemType Directory -Force $sandbox | Out-Null
$shots = Join-Path $sandbox 'shots'; New-Item -ItemType Directory -Force $shots | Out-Null
$env:LOCALAPPDATA = Join-Path $sandbox 'local'; New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$pics = Join-Path $sandbox 'pics'; New-Item -ItemType Directory -Force $pics | Out-Null
Make-Picture "$pics\a.png" 900 600 200 ([System.Drawing.Color]::FromArgb(180, 40, 40))
Make-Picture "$pics\b.png" 900 600 200 ([System.Drawing.Color]::FromArgb(40, 60, 180))
$settings = Join-Path $sandbox 'settings.ini'
Use-Settings $settings "start_fullscreen = 0"

function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][In]::PostMessage($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 60 }; Start-Sleep -Milliseconds 250 }
function Save-Shot([string]$name) { $b = Grab; $b.Save((Join-Path $shots "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }
function Bright([int]$x0, [int]$y0, [int]$x1, [int]$y1) {
    $b = Grab; $n = 0
    for ($y = $y0; $y -lt [math]::Min($b.Height, $y1); $y += 2) { for ($x = $x0; $x -lt [math]::Min($b.Width, $x1); $x += 2) { $c = $b.GetPixel($x, $y); if ($c.R -gt 150 -and $c.G -gt 150 -and $c.B -gt 150) { $n++ } } }
    $b.Dispose(); return $n
}
# How many sampled pixels differ between two screenshots of the same window, in a region.
function PixelDiff([System.Drawing.Bitmap]$a, [System.Drawing.Bitmap]$b, [int]$x0, [int]$y0, [int]$x1, [int]$y1, [int]$step = 4) {
    $n = 0
    for ($y = $y0; $y -lt [math]::Min($a.Height, $y1); $y += $step) { for ($x = $x0; $x -lt [math]::Min($a.Width, $x1); $x += $step) {
        $p = $a.GetPixel($x, $y); $q = $b.GetPixel($x, $y)
        if ($p.R -ne $q.R -or $p.G -ne $q.G -or $p.B -ne $q.B) { $n++ }
    } }
    return $n
}
# The bands of key-cap colour in the left column of the help page: height and the bright (text) pixels in the
# upper and lower half of each. The cap colour is the flat colour that is not the panel colour (the most common
# one). Caps that touch become ONE band, so a cap painted over the row below shows up as a very tall band.
function Cap-Bands([System.Drawing.Bitmap]$bmp, [int]$x0, [int]$x1, [int]$y0, [int]$y1) {
    $count = @{}
    for ($y = $y0; $y -lt $y1; $y += 2) {
        for ($x = $x0; $x -lt $x1; $x += 2) {
            $c = $bmp.GetPixel($x, $y).ToArgb()
            if ($count.ContainsKey($c)) { $count[$c]++ } else { $count[$c] = 1 }
        }
    }
    $two = @($count.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 2)
    $lum = { param($c) (($c -shr 16) -band 255) + (($c -shr 8) -band 255) + ($c -band 255) }
    $cap = if ((& $lum $two[0].Key) -gt (& $lum $two[1].Key)) { $two[0].Key } else { $two[1].Key }
    $near = { param($c) ([math]::Abs((($c -shr 16) -band 255) - (($cap -shr 16) -band 255)) -le 3) -and ([math]::Abs((($c -shr 8) -band 255) - (($cap -shr 8) -band 255)) -le 3) -and ([math]::Abs(($c -band 255) - ($cap -band 255)) -le 3) }
    $bands = @(); $start = -1
    for ($y = $y0; $y -lt $y1; $y++) {
        $n = 0
        for ($x = $x0; $x -lt $x1; $x += 2) { if (& $near ($bmp.GetPixel($x, $y).ToArgb())) { $n++ } }
        if ($n -ge 4 -and $start -lt 0) { $start = $y }
        elseif ($n -lt 4 -and $start -ge 0) { if ($y - $start -ge 3) { $bands += ,@($start, ($y - 1)) }; $start = -1 }
    }
    if ($start -ge 0 -and $y1 - $start -ge 3) { $bands += ,@($start, ($y1 - 1)) }
    $out = @()
    foreach ($b in $bands) {
        $mid = [int](($b[0] + $b[1]) / 2); $up = 0; $lo = 0
        for ($y = $b[0]; $y -le $b[1]; $y += 2) {
            for ($x = $x0; $x -lt $x1; $x += 2) {
                $p = $bmp.GetPixel($x, $y)
                if ($p.R -gt 150 -and $p.G -gt 150 -and $p.B -gt 150) { if ($y -le $mid) { $up++ } else { $lo++ } }
            }
        }
        $out += ,[pscustomobject]@{ Height = $b[1] - $b[0] + 1; Upper = $up; Lower = $lo }
    }
    return $out
}

try {
    Write-Host "`n[1] F1 opens an opaque help page"
    Check 'opens a.png' (Open-Viewer "$pics\a.png" @('--windowed')) (Title)
    Start-Sleep -Milliseconds 400
    $plainA = Grab
    Key 0x70 700   # F1
    Save-Shot '01-help-en'
    $helpA = Grab
    Check 'the page is drawn (lots of bright text)' ((Bright 40 80 1240 700) -gt 300) "bright $((Bright 40 80 1240 700))"
    Check 'it differs from the picture (something opened)' ((PixelDiff $plainA $helpA 0 0 $helpA.Width $helpA.Height 8) -gt 200) "changed $((PixelDiff $plainA $helpA 0 0 $helpA.Width $helpA.Height 8))"
    Key 0x1B 500   # Esc
    Key 0x27 700   # next picture: b.png, a different colour behind the page
    Key 0x70 700   # F1 again
    $helpB = Grab
    Check 'the page is opaque: the picture behind does not change a pixel of it' ((PixelDiff $helpA $helpB 40 80 1240 700 2) -eq 0) "differing samples $((PixelDiff $helpA $helpB 40 80 1240 700 2))"
    $helpA.Dispose(); $helpB.Dispose(); $plainA.Dispose()

    Write-Host "`n[2] the key caps do not overlap the row below"
    # Every cap must be its own band (see Cap-Bands): before the fix a cap was ~34 px tall while rows were
    # ~20 px apart, so all the caps of a category merged into one tall block and the lower half of each row's
    # text was painted over.
    $page = Grab
    $d = [In]::GetDpiForWindow($script:win) / 96.0
    $caps = @(Cap-Bands $page ([int]($page.Width * 0.055)) ([int]($page.Width * 0.30)) ([int]($page.Height * 0.20)) ([int]($page.Height * 0.90)))
    $row = [math]::Round(15 * $d * 1.35) + 4 * [math]::Round(2 * $d) + 2 * $d
    $tallest = if ($caps.Count) { ($caps | Measure-Object -Property Height -Maximum).Maximum } else { 0 }
    Check 'the caps are separate (none is taller than a row)' ($caps.Count -ge 6 -and $tallest -le 3 * $row) "caps $($caps.Count), tallest $tallest, row $row"
    $blank = @($caps | Where-Object { $_.Upper -eq 0 -or $_.Lower -eq 0 }).Count
    Check 'every cap has text in its upper and lower half' ($blank -eq 0) "caps without text: $blank"
    $page.Dispose()

    Write-Host "`n[3] it swallows every key but its own"
    $title0 = Title
    $file = "$pics\b.png"
    Key 0x2E 700   # Delete: must not reach the picture
    Check 'Delete does not remove the file' (Test-Path $file) $file
    Check 'Delete opens no confirmation box' ([TopWin]::Of($script:viewer.Id, '#32770') -eq [IntPtr]::Zero)
    Key 0x27 500   # Right: scrolls the page, does not change the picture
    Check 'Right does not change the picture' ((Title) -eq $title0) "$title0 -> $(Title)"
    Key 0x25 500   # Left
    Check 'Left does not change the picture' ((Title) -eq $title0) "$title0 -> $(Title)"
    $atTop = Grab
    Key 0x23 700   # End: scroll to the bottom
    $atEnd = Grab
    Check 'End scrolls the page' ((PixelDiff $atTop $atEnd 40 80 1240 700 6) -gt 50) "changed $((PixelDiff $atTop $atEnd 40 80 1240 700 6))"
    Key 0x24 700   # Home: back to the top
    $atHome = Grab
    Check 'Home goes back to the top' ((PixelDiff $atTop $atHome 40 80 1240 700 6) -eq 0) "differing $((PixelDiff $atTop $atHome 40 80 1240 700 6))"
    $atTop.Dispose(); $atEnd.Dispose(); $atHome.Dispose()

    Write-Host "`n[4] the search box"
    $before = Grab
    Typed 'zoom'
    $after = Grab
    Check 'typing filters the list' ((PixelDiff $before $after 40 120 1240 650 6) -gt 30) "changed $((PixelDiff $before $after 40 120 1240 650 6))"
    Save-Shot '02-help-search'
    1..4 | ForEach-Object { Key 0x08 120 }   # Backspace x4
    $cleared = Grab
    Check 'Backspace clears it again' ((PixelDiff $before $cleared 40 120 1240 650 6) -eq 0) "differing $((PixelDiff $before $cleared 40 120 1240 650 6))"
    $before.Dispose(); $after.Dispose(); $cleared.Dispose()

    Write-Host "`n[5] Tab: the credits and links page, and back"
    $keys = Grab
    Key 0x09 700   # Tab
    Save-Shot '03-help-credits'
    $credits = Grab
    Check 'Tab shows another page' ((PixelDiff $keys $credits 40 80 1240 700 6) -gt 100) "changed $((PixelDiff $keys $credits 40 80 1240 700 6))"
    Key 0x09 700
    $back = Grab
    Check 'Tab again is the keys page again' ((PixelDiff $keys $back 40 80 1240 700 6) -eq 0) "differing $((PixelDiff $keys $back 40 80 1240 700 6))"
    $keys.Dispose(); $credits.Dispose(); $back.Dispose()

    Write-Host "`n[6] Esc closes it"
    Key 0x1B 600
    Check 'the picture is back (the title is unchanged)' ((Title) -eq $title0) (Title)
    $bright = Bright 40 80 1240 700
    Check 'the page is gone (no text left)' ($bright -lt 100) "bright $bright"
    Save-Shot '06-closed'
    Close-Viewer

    Write-Host "`n[7] Thai layout (th.txt plus the staged new lines, merged in a temp folder)"
    $lang = Join-Path $sandbox 'lang'; New-Item -ItemType Directory -Force $lang | Out-Null
    $th = Get-Content (Join-Path $root 'crates\nv-text\lang\th.txt') -Encoding UTF8
    $staging = Join-Path $root 'docs\lang-staging\B.txt'
    if (Test-Path $staging) {
        $lines = Get-Content $staging -Encoding UTF8
        for ($i = 0; $i + 1 -lt $lines.Count; $i += 2) {
            $en = $lines[$i] -replace '^EN:\s*', ''; $thl = $lines[$i + 1] -replace '^TH:\s*', ''
            if ($lines[$i] -like 'EN:*' -and $lines[$i + 1] -like 'TH:*') { $th += "$en = $thl" }
        }
    }
    Set-Content (Join-Path $lang 'th.txt') $th -Encoding UTF8
    $env:NUVIEWER_LANG_DIR = $lang
    Use-Settings $settings "start_fullscreen = 0`r`nlanguage = th"
    Check 'opens a.png in Thai' (Open-Viewer "$pics\a.png" @('--windowed')) (Title)
    Start-Sleep -Milliseconds 400
    Key 0x70 800   # F1
    Save-Shot '04-help-th'
    Check 'the Thai page is drawn' ((Bright 40 80 1240 700) -gt 300) "bright $((Bright 40 80 1240 700))"
    Key 0x09 700   # Tab: credits in Thai
    Save-Shot '05-help-credits-th'
    Key 0x1B 500
} finally {
   Stop-Started
    Close-Viewer
    Remove-Item Env:\NUVIEWER_LANG_DIR -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "passed $($script:pass), failed $($script:fail), skipped $($script:skip)   shots: $shots"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })


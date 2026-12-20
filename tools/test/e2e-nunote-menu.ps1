# NuNote's menu bar and status bar, in the dark and the light skin: the bar labels are real text (the old
# .max(1) font scaling made them 1-pixel dots), the status bar follows the skin with its text on it and no light
# frame lines (the system control drew a light strip over the parts and a frame around each one), and Alt+F still
# opens the File menu. Messages in, window pixels out (see lib.ps1).
#   tools\test\e2e-nunote-menu.ps1 [-Exe path\to\nunote.exe] [-OutDir folder-for-screenshots]
param([string]$Exe, [string]$OutDir)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'debug\nunote.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
. (Join-Path $PSScriptRoot 'lib.ps1')

Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class NB {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct MBINFO { public uint cbSize; public RECT rcBar; public IntPtr hMenu; public IntPtr hwndMenu; public uint flags; }
    [DllImport("user32.dll")] public static extern bool GetMenuBarInfo(IntPtr h, int idObject, int idItem, ref MBINFO mbi);
    public delegate bool EP(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EP cb, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    // A visible top-level window of class `cls` belonging to process `pid` (a popup menu is "#32768").
    public static IntPtr Of(uint pid, string cls) { IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == cls) { found = h; return false; } } return true; }, IntPtr.Zero); return found; }
}
'@

$sandbox = Join-Path $env:TEMP "nv_nunote_menu_$([Diagnostics.Process]::GetCurrentProcess().Id)"
if (Test-Path $sandbox) { Remove-Item $sandbox -Recurse -Force }
New-Item -ItemType Directory -Force $sandbox | Out-Null
$shots = if ($OutDir) { New-Item -ItemType Directory -Force $OutDir | Out-Null; $OutDir } else { Join-Path $sandbox 'shots' }
New-Item -ItemType Directory -Force $shots | Out-Null
# The program gets scratch copies of everything it could write to (rules: never the real data).
$env:LOCALAPPDATA = Join-Path $sandbox 'local'; New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$env:NUGALLERY_STATE = Join-Path $sandbox 'state'; New-Item -ItemType Directory -Force $env:NUGALLERY_STATE | Out-Null
$exeCopy = Join-Path $sandbox 'nunote.exe'
Copy-Item $Exe $exeCopy   # a copy, so another agent's build cannot replace the exe under this run
$textFile = Join-Path $sandbox 'some.txt'
Set-Content $textFile "hello`r`nworld`r`n" -Encoding ASCII
$settings = Join-Path $sandbox 'settings.ini'

$script:proc = $null; $script:win = [IntPtr]::Zero
function Use-Skin([string]$skin) {
    Set-Content -Path $settings -Value "skin = $skin" -Encoding ASCII
    $env:NUVIEWER_SETTINGS = $settings
}
function Open-NuNote {
    Close-NuNote
    $script:proc = Start-Process $exeCopy -ArgumentList @("`"$textFile`"") -PassThru
    $script:win = Wait-Until { $w = [NB]::Of([uint32]$script:proc.Id, 'NuNoteWindow'); if ($w -ne [IntPtr]::Zero) { $w } } 15000
    if (-not $script:win -or $script:win -eq [IntPtr]::Zero) { throw 'nunote opened no window' }
    Start-Sleep -Milliseconds 800
}
function Close-NuNote {
    if ($script:proc -and -not $script:proc.HasExited) { $script:proc.Kill(); [void]$script:proc.WaitForExit(3000) }
    $script:proc = $null; $script:win = [IntPtr]::Zero
}
function Save-Shot([string]$name) { $b = Grab; $b.Save((Join-Path $shots "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }

# Pixels of a bitmap region that clearly differ from `bg` (sum of the channel differences > 120): glyphs, not the bar.
function Text-Pixels([System.Drawing.Bitmap]$bmp, [int]$x0, [int]$y0, [int]$x1, [int]$y1, $bg) {
    $n = 0
    for ($y = [math]::Max(0, $y0); $y -lt [math]::Min($bmp.Height, $y1); $y++) {
        for ($x = [math]::Max(0, $x0); $x -lt [math]::Min($bmp.Width, $x1); $x++) {
            $c = $bmp.GetPixel($x, $y)
            if (([Math]::Abs($c.R - $bg.R) + [Math]::Abs($c.G - $bg.G) + [Math]::Abs($c.B - $bg.B)) -gt 120) { $n++ }
        }
    }
    return $n
}
# The menu bar strip (just under the title bar) in bitmap coordinates: x0, y0, x1, y1.
function Menu-Strip {
    $wr = New-Object In+RECT; [void][In]::GetWindowRect($script:win, [ref]$wr)
    $mbi = New-Object NB+MBINFO
    $mbi.cbSize = [uint32][Runtime.InteropServices.Marshal]::SizeOf([type]'NB+MBINFO')
    if (-not [NB]::GetMenuBarInfo($script:win, -3, 0, [ref]$mbi)) { return $null }   # -3 = OBJID_MENU
    return @(($mbi.rcBar.L - $wr.L), ($mbi.rcBar.T - $wr.T), ($mbi.rcBar.R - $wr.L), ($mbi.rcBar.B - $wr.T))
}
# The status bar in bitmap coordinates plus its most common colour (the background its parts paint).
function Status-Box([System.Drawing.Bitmap]$bmp) {
    $wr = New-Object In+RECT; [void][In]::GetWindowRect($script:win, [ref]$wr)
    $st = [In]::Children($script:win) | Where-Object { $_.Cls -eq 'msctls_statusbar32' } | Select-Object -First 1
    if (-not $st) { return $null }
    $sr = New-Object In+RECT; [void][In]::GetWindowRect($st.H, [ref]$sr)
    $x0 = $sr.L - $wr.L; $y0 = $sr.T - $wr.T; $x1 = $sr.R - $wr.L; $y1 = $sr.B - $wr.T
    $hist = @{}
    for ($y = $y0; $y -lt $y1; $y++) { for ($x = $x0; $x -lt $x1; $x++) {
        $c = $bmp.GetPixel($x, $y); $k = "$($c.R),$($c.G),$($c.B)"; $hist[$k] = 1 + $hist[$k]
    } }
    $top = $hist.GetEnumerator() | Sort-Object Value -Descending | Select-Object -First 1
    $v = $top.Name.Split(',') | ForEach-Object { [int]$_ }
    return @($x0, $y0, $x1, $y1, [System.Drawing.Color]::FromArgb($v[0], $v[1], $v[2]))
}
# A pixel that clearly stands out from the status bar background (a channel more than 60 away): a frame line or text.
function Off($c, $bg) { ([Math]::Abs($c.R - $bg.R) -gt 60) -or ([Math]::Abs($c.G - $bg.G) -gt 60) -or ([Math]::Abs($c.B - $bg.B) -gt 60) }
# The status bar's stand-out pixels, sorted by what they can be: a frame line is one long run in a row (or a column),
# a glyph stroke is short. Also the rows that hold glyphs (many stand-out pixels, no long run) and the stand-out
# pixels far outside them (more than 4 rows above or below at 96 dpi), which can only be lines.
# Returns maxRowRun, maxColRun, stray, and the first row of the text band.
function Status-Pixels([System.Drawing.Bitmap]$bmp, [int]$x0, [int]$y0, [int]$x1, [int]$y1, $bg, [double]$scale = 1) {
    $maxRow = 0; $rowInfo = @()
    for ($y = $y0; $y -lt $y1; $y++) {
        $n = 0; $run = 0; $max = 0
        for ($x = $x0; $x -lt $x1; $x++) {
            if (Off $bmp.GetPixel($x, $y) $bg) { $n++; $run++; if ($run -gt $max) { $max = $run } } else { $run = 0 }
        }
        $rowInfo += ,@($n, $max)
        if ($max -gt $maxRow) { $maxRow = $max }
    }
    $maxCol = 0
    for ($x = $x0; $x -lt $x1; $x++) {
        $run = 0; $max = 0
        for ($y = $y0; $y -lt $y1; $y++) {
            if (Off $bmp.GetPixel($x, $y) $bg) { $run++; if ($run -gt $max) { $max = $run } } else { $run = 0 }
        }
        if ($max -gt $maxCol) { $maxCol = $max }
    }
    # Text rows: many stand-out pixels but no long run (a line has hundreds in one run, a separator row a few).
    $textRows = @(for ($i = 0; $i -lt $rowInfo.Count; $i++) { if ($rowInfo[$i][0] -ge 50 * $scale -and $rowInfo[$i][1] -lt 30 * $scale) { $i } })
    $bandFirst = if ($textRows.Count) { $textRows[0] } else { -1 }
    $bandLast = if ($textRows.Count) { $textRows[-1] } else { -1 }
    $margin = [int](4 * $scale)
    $stray = 0
    for ($i = 0; $i -lt $rowInfo.Count; $i++) {
        if ($i -lt $bandFirst - $margin -or $i -gt $bandLast + $margin) { $stray += $rowInfo[$i][0] }
    }
    return [pscustomobject]@{ MaxRowRun = $maxRow; MaxColRun = $maxCol; Stray = $stray; Band = @($bandFirst, $bandLast); Rows = $rowInfo.Count }
}
$script:textCounts = @{}
function Check-Skin([string]$skin, [string]$shot) {
    Use-Skin $skin
    Open-NuNote
    $b = Grab
    $b.Save((Join-Path $shots "$shot.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $strip = Menu-Strip
    Check 'the menu bar strip was found' ($null -ne $strip)
    if ($strip) {
        $barBg = $b.GetPixel($strip[2] - 5, $strip[1] + 3)
        $menuText = Text-Pixels $b $strip[0] $strip[1] $strip[2] $strip[3] $barBg
        $wantDark = $skin -eq 'nu-dark'
        Check 'the menu bar follows the skin' (($barBg.GetBrightness() -lt 0.5) -eq $wantDark) "bar $($barBg.R),$($barBg.G),$($barBg.B)"
        # A 1-pixel label font leaves a few dozen pixels; real labels are in the hundreds.
        Check 'the menu labels are drawn as text, not 1-pixel dots' ($menuText -ge 200) "$menuText text pixels"
    } else { Check 'the menu bar follows the skin' $false 'did not run: $strip' }
    $sb = Status-Box $b
    Check 'the status bar was found' ($null -ne $sb)
    if ($sb) {
        $wantDark = $skin -eq 'nu-dark'
        Check 'the status bar background follows the skin' (($sb[4].GetBrightness() -lt 0.5) -eq $wantDark) "background $($sb[4].R),$($sb[4].G),$($sb[4].B)"
        $statusText = Text-Pixels $b $sb[0] $sb[1] $sb[2] $sb[3] $sb[4]
        Check 'the status bar text is drawn' ($statusText -ge 300) "$statusText text pixels"
        $script:textCounts[$skin] = $statusText
        $scale = [In]::GetDpiForWindow($script:win) / 96.0
        $px = Status-Pixels $b $sb[0] $sb[1] $sb[2] $sb[3] $sb[4] $scale
        # Measured at 96 dpi: a frame line runs the whole width (1084) or height (23); a glyph stroke is at most 16 / 9.
        Check 'no frame line crosses the status bar' ($px.MaxRowRun -lt [int](30 * $scale)) "longest row run $($px.MaxRowRun) px"
        Check 'no separator line runs down the status bar' ($px.MaxColRun -lt [int](14 * $scale)) "longest column run $($px.MaxColRun) px"
        Check 'no stray pixels outside the status bar text' ($px.Stray -eq 0) "$($px.Stray) px outside the text rows $($px.Band -join '..')"
    } else { Check 'the status bar background follows the skin' $false 'did not run: $sb' }
    $b.Dispose()
}

try {
    Write-Host "`n[1] nu-dark: menu labels as text, status bar dark and clean"
    Check-Skin 'nu-dark' '01-dark'

    Write-Host "`n[2] nu-light: menu labels as text, status bar light and clean"
    Check-Skin 'nu-light' '02-light'

    Write-Host "`n[3] the dark and light status text are of the same order"
    $d = $script:textCounts['nu-dark']; $l = $script:textCounts['nu-light']
    $ratio = if ($d -and $l) { [Math]::Max($d, $l) / [Math]::Max(1, [Math]::Min($d, $l)) } else { 0 }
    Check 'the dark and light text pixel counts agree (within 3x)' (($d -ge 300) -and ($l -ge 300) -and ($ratio -le 3)) "dark $d, light $l (ratio $([Math]::Round($ratio, 2)))"

    Write-Host "`n[4] Alt+F still opens the File menu"
    Use-Skin 'nu-dark'
    Open-NuNote
    # The File item of the menu bar (item 0 of the bar), in screen coordinates.
    $mbi = New-Object NB+MBINFO
    $mbi.cbSize = [uint32][Runtime.InteropServices.Marshal]::SizeOf([type]'NB+MBINFO')
    [void][NB]::GetMenuBarInfo($script:win, -3, 0, [ref]$mbi)
    # Windows sends these two for Alt+F; the context code (bit 29) marks the Alt down.
    [void][In]::PostMessage($script:win, 0x0104, [IntPtr]0x46, [IntPtr]0x20000001)   # WM_SYSKEYDOWN 'F'
    [void][In]::PostMessage($script:win, 0x0106, [IntPtr]0x66, [IntPtr]0x20000001)   # WM_SYSCHAR 'f'
    $pop = Wait-Until { $h = [NB]::Of([uint32]$script:proc.Id, '#32768'); if ($h -ne [IntPtr]::Zero) { $h } } 4000
    Check 'Alt+F opens a menu' ($null -ne $pop)
    if ($pop) {
        Save-Shot '03-file-menu'
        # A menu drops down from its bar item: the File menu starts at the File item's left edge, under the bar.
        $pr = New-Object In+RECT; [void][In]::GetWindowRect($pop, [ref]$pr)
        $aligned = ([Math]::Abs($pr.L - $mbi.rcBar.L) -le 4) -and ([Math]::Abs($pr.T - $mbi.rcBar.B) -le 4)
        Check '... and it is the File menu' $aligned "popup $($pr.L),$($pr.T) vs File item $($mbi.rcBar.L),$($mbi.rcBar.B)"
    } else { Check '... and it is the File menu' $false 'did not run: $pop' }
    [void][In]::PostMessage($script:win, 0x001F, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_CANCELMODE
    $gone = Wait-Until { if ([NB]::Of([uint32]$script:proc.Id, '#32768') -eq [IntPtr]::Zero) { 1 } } 3000
    Check 'the menu goes away again' ($null -ne $gone)
} finally {
    Stop-Started
    Close-NuNote
}

Write-Host ""
Write-Host "passed $($script:pass), failed $($script:fail), skipped $($script:skip)   shots: $shots"
exit $(if ($script:fail -gt 0) { 1 } else { 0 })

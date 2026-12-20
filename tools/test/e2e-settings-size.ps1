# The Settings window on a small screen: `NUVIEWER_TEST_WORK_AREA` stands in for 1366x768 / 1280x800 work areas (so no
# display has to be changed), then the window must fit, every one of the 15 sidebar entries must be reachable, every page
# must be readable without a control running off the right side, the pages must scroll to their end, and OK / Cancel must
# be clickable. Screenshots of all 15 pages are kept under -Shots.
# Then every page is compared pixel by pixel with a reference taken in a fresh window where it was the first page
# selected: after leaving other pages (in several orders, through the sidebar buttons themselves, after scrolling to
# the end and back) no piece of the previous page may still show. Messages only; scratch settings file.
#
#   powershell -File tools\test\e2e-settings-size.ps1 [-Exe path\to\nuviewer.exe] [-Shots C:\some\folder] [-Quick]
param([string]$Exe, [string]$Shots = (Join-Path $env:TEMP 'nv-settings-size'), [switch]$Quick)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'release\nuviewer.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
New-Item -ItemType Directory -Force $Shots | Out-Null

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Ss {
    [StructLayout(LayoutKind.Sequential)] public struct RC { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct PT { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RC r);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RC r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref PT p);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, int m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool UpdateWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out PT p);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(int x, int y);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] public static extern bool BitBlt(IntPtr dst, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint rop);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EP cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr o);
    [DllImport("gdi32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateFontW(int h, int w, int e, int o, int wt, uint i, uint u, uint s, uint cs, uint op, uint cp, uint q, uint pf, string face);
    [DllImport("gdi32.dll", CharSet = CharSet.Unicode)] static extern bool GetTextExtentPoint32(IntPtr dc, string s, int n, out SZ sz);
    [StructLayout(LayoutKind.Sequential)] public struct SZ { public int X, Y; }
    delegate bool EP(IntPtr h, IntPtr l);
    // The width the text of an extension label needs. A font handle of another program cannot be used here, so the
    // form's font is made again (nv-win ui.rs: Segoe UI, 9 pt at the form's scale); the label is 18 dips tall.
    public static int TextWidth(IntPtr h) {
        var t = new StringBuilder(512); GetWindowText(h, t, 512);
        RC r; GetWindowRect(h, out r); int dpi = (int)Math.Round((r.B - r.T) * 96 / 18.0);
        IntPtr dc = GetDC(h); IntPtr f = CreateFontW(-(9 * dpi / 72), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, "Segoe UI"); IntPtr o = SelectObject(dc, f);
        SZ sz; GetTextExtentPoint32(dc, t.ToString(), t.Length, out sz);
        SelectObject(dc, o); DeleteObject(f); ReleaseDC(h, dc);
        return sz.X;
    }
    public class Ctl { public IntPtr H; public string Cls; public string Text; public int Id; public int Style; }
    public static string ClassOf(IntPtr h) { var s = new StringBuilder(64); GetClassName(h, s, 64); return s.ToString(); }
    // Every child window under `parent` (its whole tree), with class, text, control id and style.
    public static List<Ctl> Children(IntPtr parent) {
        var list = new List<Ctl>();
        EnumChildWindows(parent, (h, l) => {
            var c = new StringBuilder(64); GetClassName(h, c, 64);
            var t = new StringBuilder(256); GetWindowText(h, t, 256);
            list.Add(new Ctl { H = h, Cls = c.ToString(), Text = t.ToString(), Id = GetDlgCtrlID(h), Style = GetWindowLong(h, -16) });
            return true; }, IntPtr.Zero);
        return list;
    }
    // The share (percent) of the pixels whose colour differs by more than `threshold` in a channel.
    // Both buffers come from Bitmap.LockBits, so `bpp` bytes a pixel (3 for a 24 bit capture).
    public static double Diff(byte[] a, byte[] b, int stride, int w, int h, int bpp, int threshold) {
        return Diff(a, b, stride, w, h, bpp, threshold, 0, 0, 0, 0, 0, 0, 0, 0);
    }
    // The same, but pixels inside the rectangle (x, y, w, h; w or h 0 = none) of `a` or of `b` are left out: the control
    // under the real mouse pointer carries a hover colour that depends on nothing the test did.
    public static double Diff(byte[] a, byte[] b, int stride, int w, int h, int bpp, int threshold, int ax, int ay, int aw, int ah, int bx, int by, int bw, int bh) {
        long bad = 0, seen = 0;
        for (int y = 0; y < h; y++) {
            int row = y * stride;
            for (int x = 0; x < w; x++) {
                if (aw > 0 && ah > 0 && x >= ax && x < ax + aw && y >= ay && y < ay + ah) continue;
                if (bw > 0 && bh > 0 && x >= bx && x < bx + bw && y >= by && y < by + bh) continue;
                int i = row + x * bpp; seen++;
                if (Math.Abs(a[i] - b[i]) > threshold || Math.Abs(a[i + 1] - b[i + 1]) > threshold || Math.Abs(a[i + 2] - b[i + 2]) > threshold) bad++;
            }
        }
        return seen == 0 ? 0.0 : bad * 100.0 / seen;
    }
}
'@

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("nv-settings-size-" + [Diagnostics.Process]::GetCurrentProcess().Id)
New-Item -ItemType Directory -Force $scratch | Out-Null
$env:NUVIEWER_SETTINGS = Join-Path $scratch 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS '' -Encoding ASCII
# Nothing the windows write may land in the user's real folders.
$savedLocal = $env:LOCALAPPDATA
$savedGallery = $env:NUGALLERY_STATE
$env:LOCALAPPDATA = Join-Path $scratch 'local'
$env:NUGALLERY_STATE = Join-Path $scratch 'gallery'
New-Item -ItemType Directory -Force $env:LOCALAPPDATA, $env:NUGALLERY_STATE | Out-Null
$savedArea = $env:NUVIEWER_TEST_WORK_AREA
$p = $null
# Every window this run started, so the finally stops exactly those.
$script:procs = @()
# More pixels than this (percent) may differ between a page and its reference (focus ring, caret, hover colour).
$script:MaxDiff = 0.3
# The rectangle of the control under the real mouse pointer at each capture (keyed by the bitmap), and the ones
# already reported: its hover colour is left out of the comparison, the pointer is never moved.
$script:clips = @{}
$script:clipsNoted = @{}

function Wait-Form($proc) {
    $f = Wait-Until { $proc.Refresh(); if ($proc.MainWindowHandle -ne 0) { $proc.MainWindowHandle } } 12000
    if ($f) { Start-Sleep -Milliseconds 300 }
    return $f
}
function Start-Settings {
    $script:p = Start-Process $Exe -ArgumentList '--settings' -PassThru
    $script:procs += $script:p
    return Wait-Form $script:p
}
function Start-Form {
    $proc = Start-Process $Exe -ArgumentList '--settings' -PassThru
    $script:procs += $proc
    $f = Wait-Form $proc
    if ($f) { return [pscustomobject]@{ Form = $f; Proc = $proc } }
    return $null
}
function Rect($h) { $r = New-Object Ss+RC; [void][Ss]::GetWindowRect($h, [ref]$r); $r }
function Client-Rect($h) {
    # The client area in screen coordinates.
    $c = New-Object Ss+RC; [void][Ss]::GetClientRect($h, [ref]$c)
    $o = New-Object Ss+PT; [void][Ss]::ClientToScreen($h, [ref]$o)
    return @($o.X, $o.Y, ($o.X + $c.R), ($o.Y + $c.B))
}
function Inside($r, $area, [int]$slack = 1) { $r.L -ge $area[0] - $slack -and $r.T -ge $area[1] - $slack -and $r.R -le $area[2] + $slack -and $r.B -le $area[3] + $slack }
function Shot($h, $file) {
    $bmp = Grab-Form $h
    $bmp.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

# --- the pages as pixels ---
function Find-Pane($h) { ([Ss]::Children($h) | Where-Object Cls -eq 'NuViewerFormPane' | Select-Object -First 1).H }
function Side-Buttons($h) {
    # The sidebar entries, top to bottom (EnumChildWindows lists them by z-order, not by place).
    $side = @([Ss]::Children($h) | Where-Object { $_.Cls -eq 'Button' -and ($_.Style -band 0xF) -eq 0x0B })
    return @($side | Sort-Object { (Rect $_.H).T })
}
function Wait-Side($h) {
    # The window is up before all its controls are made: wait for the whole sidebar.
    return Wait-Until { $s = @(Side-Buttons $h); if ($s.Count -eq 15) { $s } } 8000
}
function Click-Page($side, [int]$i) {
    # The button's own message, as a real click sends it (not just WM_COMMAND to the form).
    [void][Ss]::SendMessage($side[$i].H, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)   # BM_CLICK
}
function Settle($form, $kids) {
    # Paint what the last messages queued before the picture is taken.
    [void][Ss]::UpdateWindow($form)
    foreach ($k in $kids) { [void][Ss]::UpdateWindow($k) }
    Start-Sleep -Milliseconds 15
}
function Grab-Form($h) {
    # The window's own stored pixels: BitBlt from GetDC(the top-level form), SRCCOPY. That is what is really
    # drawn, leftovers of the previous page included. PrintWindow is no good here: with flag 2 it lets every
    # control paint itself afresh into our DC, so a page covered by the leftovers of the one before comes out
    # clean (measured on the old build: 0.00 %). GetDC also works while other windows cover this one.
    $c = Client-Rect $h
    $w = $c[2] - $c[0]; $ht = $c[3] - $c[1]
    # 24 bits: the GDI copy leaves the alpha byte of a 32 bit bitmap at 0, and a saved PNG would be invisible.
    $bmp = [System.Drawing.Bitmap]::new($w, $ht, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dst = $g.GetHdc()
    # The form, not the pane: the pane has WS_CLIPCHILDREN, the form shows everything drawn in it.
    $src = [Ss]::GetDC($h)
    [void][Ss]::BitBlt($dst, 0, 0, $w, $ht, $src, 0, 0, 0x00CC0020)   # SRCCOPY
    [void][Ss]::ReleaseDC($h, $src)
    $g.ReleaseHdc($dst); $g.Dispose()
    return $bmp
}
function Shot-Pane($form, $pane) {
    # The pane's part of the form as it is really drawn, not as it would be rebuilt.
    # Only the pane's rectangle is compared: the sidebar's hover colour depends on where the real mouse is.
    $bmp = Grab-Form $form
    $o = Client-Rect $form
    $pr = Rect $pane
    $crop = $bmp.Clone([System.Drawing.Rectangle]::new($pr.L - $o[0], $pr.T - $o[1], $pr.R - $pr.L, $pr.B - $pr.T), $bmp.PixelFormat)
    $bmp.Dispose()
    $script:clips[$crop] = Hover-Clip $form $pane
    return $crop
}
function Hover-Clip($form, $pane) {
    # The rectangle of the control under the real mouse pointer, in pane picture pixels - or $null when the pointer
    # is not on one. The pointer is not moved: its hover colour is simply left out of the comparison.
    # GetCursorPos, WindowFromPoint and GetWindowRect all answer in the same pixels: lib.ps1 made this process
    # DPI aware (SetProcessDPIAware), so no one of them is scaled differently from the others.
    $pt = New-Object Ss+PT
    if (-not [Ss]::GetCursorPos([ref]$pt)) { return $null }
    $hw = [Ss]::WindowFromPoint($pt.X, $pt.Y)
    if ($hw -eq [IntPtr]::Zero) { return $null }
    if ([Ss]::GetAncestor($hw, 2) -ne $form) { return $null }   # another program's window, not a control of this one
    $cls = [Ss]::ClassOf($hw)
    if ($cls -eq 'NuViewerForm' -or $cls -eq 'NuViewerFormPane') { return $null }   # the page itself is not left out
    $wr = New-Object Ss+RC
    if (-not [Ss]::GetWindowRect($hw, [ref]$wr)) { return $null }
    $pr = Rect $pane
    $x = [math]::Max(0, $wr.L - $pr.L); $y = [math]::Max(0, $wr.T - $pr.T)
    $right = [math]::Min($pr.R - $pr.L, $wr.R - $pr.L); $bottom = [math]::Min($pr.B - $pr.T, $wr.B - $pr.T)
    if ($right -le $x -or $bottom -le $y) { return $null }
    return @($x, $y, ($right - $x), ($bottom - $y))
}
function Note-Clip($c) {
    # One line per control, not one per comparison.
    if (-not $c -or $c[2] -le 0 -or $c[3] -le 0) { return }
    $k = $c -join ','
    if ($script:clipsNoted.ContainsKey($k)) { return }
    $script:clipsNoted[$k] = $true
    Write-Host ("  note  the mouse pointer rests on a control at $($c[0]),$($c[1]) $($c[2])x$($c[3]): its rectangle is left out of the picture comparison") -ForegroundColor Yellow
}
function Lock-Pixels($bmp) {
    # The bitmap's bytes, row by row (LockBits: GetPixel would be far too slow for a whole pane).
    $d = $bmp.LockBits([System.Drawing.Rectangle]::new(0, 0, $bmp.Width, $bmp.Height), [System.Drawing.Imaging.ImageLockMode]::ReadOnly, $bmp.PixelFormat)
    try {
        $stride = [math]::Abs($d.Stride)
        $buf = New-Object byte[] ($stride * $bmp.Height)
        [System.Runtime.InteropServices.Marshal]::Copy($d.Scan0, $buf, 0, $buf.Length)
        return [pscustomobject]@{ Buf = $buf; Stride = $stride; Bpp = [int]([System.Drawing.Image]::GetPixelFormatSize($bmp.PixelFormat) / 8) }
    } finally { $bmp.UnlockBits($d) }
}
function Compare-Pane($a, $b) {
    # Percent of the pixels that differ by more than 24 levels (a focus ring, the caret or a hover colour is allowed).
    if (-not $a -or -not $b -or $a.Width -ne $b.Width -or $a.Height -ne $b.Height) { return 100.0 }
    $pa = Lock-Pixels $a
    $pb = Lock-Pixels $b
    $ca = $script:clips[$a]; if (-not $ca) { $ca = @(0, 0, 0, 0) }
    $cb = $script:clips[$b]; if (-not $cb) { $cb = @(0, 0, 0, 0) }
    Note-Clip $ca; Note-Clip $cb
    return [Ss]::Diff($pa.Buf, $pb.Buf, $pa.Stride, $a.Width, $a.Height, $pa.Bpp, 24, $ca[0], $ca[1], $ca[2], $ca[3], $cb[0], $cb[1], $cb[2], $cb[3])
}
function Save-Shot($bmp, [string]$name) {
    if ($name.Length -gt 80) { $name = $name.Substring(0, 80) }
    $bmp.Save((Join-Path $Shots (($name -replace '[^A-Za-z0-9_.-]+', '-') + '.png')), [System.Drawing.Imaging.ImageFormat]::Png)
}
function Clean-Pane($form, $pane, $kids) {
    # Take the pane off the window and put it back: the form paints its plain background there, then the pane and the
    # page's controls are drawn on it from nothing. (A second window is no clean reference: what the page before left
    # behind is in it too, the start page's at least.)
    [void][Ss]::ShowWindow($pane, 0)
    Settle $form $kids
    [void][Ss]::ShowWindow($pane, 8)   # SW_SHOWNA
    Settle $form $kids
}
function Reference-Panes {
    # The 15 clean references from one window.
    $win = Start-Form
    if (-not $win) { return $null }
    $side = Wait-Side $win.Form
    if (-not $side) { if (-not $win.Proc.HasExited) { $win.Proc.Kill() }; return $null }
    $pane = Find-Pane $win.Form
    $kids = @([Ss]::Children($win.Form) | ForEach-Object { $_.H })
    $refs = New-Object object[] 15
    Settle $win.Form $kids
    # The start page of a new window has nothing before it: it proves that the cleaned picture is the true one.
    $first = Shot-Pane $win.Form $pane
    for ($i = 0; $i -lt 15; $i++) {
        if ($i -gt 0) { Click-Page $side $i; Settle $win.Form $kids }
        Clean-Pane $win.Form $pane $kids
        $refs[$i] = Shot-Pane $win.Form $pane
    }
    $pct = Compare-Pane $refs[0] $first
    Check ("a cleaned page looks like the start page of a new window  [{0:N3} %]" -f $pct) ($pct -lt $script:MaxDiff)
    $first.Dispose()
    if (-not $win.Proc.HasExited) { $win.Proc.Kill() }
    return ,$refs
}
function Run-PageOrders($form, $side, $pane, $refs, [string]$tag, [switch]$Solo) {
    # Go through the pages in several orders and compare every result with the reference of that page.
    $names = @($side | ForEach-Object { $_.Text })
    $shuffle = @(0..14)
    $rnd = New-Object System.Random 20261220
    for ($i = 14; $i -gt 0; $i--) { $j = $rnd.Next($i + 1); $t = $shuffle[$i]; $shuffle[$i] = $shuffle[$j]; $shuffle[$j] = $t }
    $after = @{}
    foreach ($from in @(2, 1)) {   # 2 = Colour, 1 = Screen & play, in the sidebar's order
        $seq = @()
        foreach ($x in 0..14) { if ($x -ne $from) { $seq += $from; $seq += $x } }
        $after[$from] = $seq
    }
    $orders = [ordered]@{
        'forward'                        = @(0..14)
        'backward'                       = @(14..0)
        'every page after Colour'        = $after[2]
        'every page after Screen & play' = $after[1]
        'a seeded shuffle'               = $shuffle
    }
    if ($Quick.IsPresent -or $Solo.IsPresent) { $orders = [ordered]@{ 'forward' = @(0..14) } }
    $kids = @([Ss]::Children($form) | ForEach-Object { $_.H })
    # Start from the first page again, whatever the checks above left on screen.
    Click-Page $side 0
    Settle $form $kids
    $current = 0
    foreach ($name in $orders.Keys) {
        $bad = 0
        foreach ($target in $orders[$name]) {
            # Scroll the page shown to its end and back first: the leftovers also appeared after scrolling.
            [void][Ss]::SendMessage($form, 0x0115, [IntPtr]7, [IntPtr]::Zero)   # WM_VSCROLL, SB_BOTTOM
            Settle $form $kids
            [void][Ss]::SendMessage($form, 0x0115, [IntPtr]6, [IntPtr]::Zero)   # SB_TOP
            Settle $form $kids
            Click-Page $side $target
            Settle $form $kids
            $bmp = Shot-Pane $form $pane
            $pct = Compare-Pane $refs[$target] $bmp
            if ($pct -ge $script:MaxDiff) {
                $bad++
                $pair = "$($names[$current]) -> $($names[$target])"
                Write-Host ("  FAIL  page change {0}  [{1:N3} %]" -f $pair, $pct) -ForegroundColor Red
                if ($refs[$target]) { Save-Shot $refs[$target] "$tag-$($names[$current])-to-$($names[$target])-$bad-ref" }
                Save-Shot $bmp "$tag-$($names[$current])-to-$($names[$target])-$bad-got"
            }
            $bmp.Dispose()
            $current = $target
        }
        Check "order '$name' ($tag): every page change looks like its reference" ($bad -eq 0) "($bad of $($orders[$name].Count) differ)"
    }
}

try {
    foreach ($screen in @(@(1366, 728, '1366x768'), @(1280, 760, '1280x800'))) {
        $env:NUVIEWER_TEST_WORK_AREA = "0,0,$($screen[0]),$($screen[1])"
        Write-Host "`n== work area $($screen[2]) =="
        $form = Start-Settings
        Check "the Settings window opens on $($screen[2])" ($null -ne $form)
        if (-not $form) { continue }
        $wr = Rect $form
        $area = @(0, 0, $screen[0], $screen[1])
        Check "the window fits the work area  [$($wr.R - $wr.L)x$($wr.B - $wr.T) in $($screen[2])]" ((($wr.R - $wr.L) -le $screen[0]) -and (($wr.B - $wr.T) -le $screen[1]))
        Check 'the whole window is on the screen' (Inside $wr $area)
        $cl = Client-Rect $form
        $kids = [Ss]::Children($form)
        $side = @($kids | Where-Object { $_.Cls -eq 'Button' -and ($_.Style -band 0xF) -eq 0x0B })
        Check "all 15 sidebar entries are there  [$($side.Count)]" ($side.Count -eq 15)
        $bad = @($side | Where-Object { $r = Rect $_.H; -not (Inside $r $cl) })
        Check "every sidebar entry is inside the window  [cut: $(($bad | ForEach-Object { $_.Text }) -join ', ')]" ($bad.Count -eq 0)
        $ok = $kids | Where-Object Id -eq 1 | Select-Object -First 1
        $cancel = $kids | Where-Object Id -eq 2 | Select-Object -First 1
        Check 'OK and Cancel exist and are enabled' ($ok -and $cancel -and [Ss]::IsWindowEnabled($ok.H) -and [Ss]::IsWindowEnabled($cancel.H))
        Check 'OK and Cancel are inside the window' ($ok -and $cancel -and (Inside (Rect $ok.H) $cl) -and (Inside (Rect $cancel.H) $cl))
        $pane = $kids | Where-Object Cls -eq 'NuViewerFormPane' | Select-Object -First 1
        Check 'the pages sit in a scrolling pane' ($null -ne $pane)
        if ($pane) {
            $pr = Rect $pane.H
            $n = 0
            foreach ($tab in $side) {
                [void][Ss]::PostMessage($form, 0x0111, [IntPtr]$tab.Id, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 250
                $n++
                Shot $form ("{0}-{1:d2}-{2}.png" -f $screen[2], $n, ($tab.Text -replace '[^A-Za-z0-9]+', '-'))
                $shown = @([Ss]::Children($pane.H) | Where-Object { [Ss]::IsWindowVisible($_.H) })
                Check "page '$($tab.Text)' shows its controls  [$($shown.Count)]" ($shown.Count -gt 0)
                # Nothing runs off the right side of the pane (the page scrolls down, never sideways).
                $wide = @($shown | Where-Object { $r = Rect $_.H; $r.R -gt $pr.R + 1 -or $r.L -lt $pr.L - 1 })
                Check "page '$($tab.Text)' has no control cut at the side  [$(($wide | ForEach-Object { $_.Text }) -join ' | ')]" ($wide.Count -eq 0)
                # File types: the table's extension labels line up in two columns, and none is cut.
                $exts = @($shown | Where-Object { $_.Cls -eq 'Static' -and ($_.Text.StartsWith('.') -or $_.Text.StartsWith('+')) })
                if ($exts.Count -gt 0) {
                    $lefts = @($exts | ForEach-Object { (Rect $_.H).L } | Sort-Object -Unique)
                    Check "page '$($tab.Text)': every extension label of a column starts at one x  [$($lefts -join ', ')]" ($lefts.Count -eq 2)
                    $wide = @($exts | Where-Object { $r = Rect $_.H; [Ss]::TextWidth($_.H) -gt ($r.R - $r.L) })
                    Check "page '$($tab.Text)': no extension text is wider than its label  [$(($wide | ForEach-Object { $_.Text }) -join ' | ')]" ($wide.Count -eq 0)
                }
                # Group boxes: one left and right edge for all, and an even distance between one and the next
                # (a pair with a loose label between them is left out: it is GAP + the label + GAP apart).
                $groups = @($shown | Where-Object { $_.Cls -eq 'Button' -and ($_.Style -band 0xF) -eq 0x7 } | ForEach-Object { Rect $_.H } | Sort-Object T)
                if ($groups.Count -gt 1) {
                    $lefts = @($groups | ForEach-Object L | Sort-Object -Unique)
                    $rights = @($groups | ForEach-Object R | Sort-Object -Unique)
                    Check "page '$($tab.Text)': every group has the same left and right edge  [left $($lefts -join ', ') right $($rights -join ', ')]" ($lefts.Count -eq 1 -and $rights.Count -eq 1)
                    $gaps = @()
                    for ($gi = 1; $gi -lt $groups.Count; $gi++) {
                        $a = $groups[$gi - 1]; $b = $groups[$gi]
                        $between = @($shown | Where-Object { $r = Rect $_.H; ($_.Style -band 0xF) -ne 0x7 -and $r.T -ge $a.B - 2 -and $r.B -le $b.T + 2 })
                        if ($between.Count -eq 0) { $gaps += ($b.T - $a.B) }
                    }
                    if ($gaps.Count -gt 0) {
                        $spread = ($gaps | Measure-Object -Maximum).Maximum - ($gaps | Measure-Object -Minimum).Minimum
                        Check "page '$($tab.Text)': the groups are evenly apart  [gaps $($gaps -join ', ')]" ($spread -le 1 -and ($gaps | Measure-Object -Minimum).Minimum -gt 0)
                    }
                }
                # At the top nothing is above the pane; at the bottom the last control can be reached.
                $high = @($shown | Where-Object { (Rect $_.H).T -lt $pr.T - 1 })
                Check "page '$($tab.Text)' starts at its top  [$(($high | ForEach-Object { $_.Text }) -join ' | ')]" ($high.Count -eq 0)
                [void][Ss]::PostMessage($form, 0x0115, [IntPtr]7, [IntPtr]::Zero)   # WM_VSCROLL, SB_BOTTOM
                Start-Sleep -Milliseconds 200
                $shown = @([Ss]::Children($pane.H) | Where-Object { [Ss]::IsWindowVisible($_.H) })
                $low = @($shown | Where-Object { (Rect $_.H).B -gt $pr.B + 1 })
                Check "page '$($tab.Text)' scrolls to its end  [$(($low | ForEach-Object { $_.Text }) -join ' | ')]" ($low.Count -eq 0)
            }
            # No piece of a page may stay behind when another one is shown or the page is scrolled.
            $refs = Reference-Panes
            if ($refs) { Run-PageOrders $form (Side-Buttons $form) $pane.H $refs $screen[2] }
        } else { Check 'block under $pane' $false 'the window, menu or file it waits for was missing' }
        [void][Ss]::PostMessage($form, 0x0111, [IntPtr]2, [IntPtr]::Zero)   # Cancel
        Check 'Cancel closes the window' ([bool](Wait-Until { $script:p.Refresh(); $script:p.HasExited } 8000))
        if (-not $script:p.HasExited) { $script:p.Kill() }
    }

    # The user saw it at the normal window size too: one order there, with no test work area.
    Remove-Item Env:\NUVIEWER_TEST_WORK_AREA -ErrorAction SilentlyContinue
    Write-Host "`n== normal screen size =="
    $refs = Reference-Panes
    if ($refs) {
        $form = Start-Settings
        Check 'the Settings window opens at the normal size' ($null -ne $form)
        if ($form) {
            Run-PageOrders $form (Side-Buttons $form) (Find-Pane $form) $refs 'normal' -Solo
            [void][Ss]::PostMessage($form, 0x0111, [IntPtr]2, [IntPtr]::Zero)   # Cancel
            Check 'Cancel closes the window (normal size)' ([bool](Wait-Until { $script:p.Refresh(); $script:p.HasExited } 8000))
            if (-not $script:p.HasExited) { $script:p.Kill() }
        } else { Check 'Cancel closes the window (normal size)' $false 'did not run: $form' }
    } else { Check 'the reference pages were taken' $false 'no Settings window or sidebar at the normal size' }
}
finally {
    foreach ($proc in $script:procs) { if ($proc -and -not $proc.HasExited) { $proc.Kill() } }
    Stop-Started
    if ($null -eq $savedArea) { Remove-Item Env:\NUVIEWER_TEST_WORK_AREA -ErrorAction SilentlyContinue } else { $env:NUVIEWER_TEST_WORK_AREA = $savedArea }
    if ($null -eq $savedLocal) { Remove-Item Env:\LOCALAPPDATA -ErrorAction SilentlyContinue } else { $env:LOCALAPPDATA = $savedLocal }
    if ($null -eq $savedGallery) { Remove-Item Env:\NUGALLERY_STATE -ErrorAction SilentlyContinue } else { $env:NUGALLERY_STATE = $savedGallery }
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}
Write-Host "`nResults: $script:pass passed, $script:fail failed.  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }

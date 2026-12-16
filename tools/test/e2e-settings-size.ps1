# The Settings window on a small screen: `NUVIEWER_TEST_WORK_AREA` stands in for 1366x768 / 1280x800 work areas (so no
# display has to be changed), then the window must fit, every one of the 15 sidebar entries must be reachable, every page
# must be readable without a control running off the right side, the pages must scroll to their end, and OK / Cancel must
# be clickable. Screenshots of all 15 pages are kept under -Shots. Messages only; scratch settings file.
#
#   powershell -File tools\test\e2e-settings-size.ps1 [-Exe path\to\nuviewer.exe] [-Shots C:\some\folder]
param([string]$Exe, [string]$Shots = (Join-Path $env:TEMP 'nv-settings-size'))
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
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EP cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
    delegate bool EP(IntPtr h, IntPtr l);
    public class Ctl { public IntPtr H; public string Cls; public string Text; public int Id; public int Style; }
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
}
'@

$scratch = Join-Path ([IO.Path]::GetTempPath()) ("nv-settings-size-" + [Diagnostics.Process]::GetCurrentProcess().Id)
New-Item -ItemType Directory -Force $scratch | Out-Null
$env:NUVIEWER_SETTINGS = Join-Path $scratch 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS '' -Encoding ASCII
$savedArea = $env:NUVIEWER_TEST_WORK_AREA
$p = $null

function Start-Settings {
    $script:p = Start-Process $Exe -ArgumentList '--settings' -PassThru
    $f = Wait-Until { $script:p.Refresh(); if ($script:p.MainWindowHandle -ne 0) { $script:p.MainWindowHandle } } 12000
    Start-Sleep -Milliseconds 500
    return $f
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
    $r = Rect $h; $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
    [void][In]::PrintWindow($h, $dc, 2); $g.ReleaseHdc($dc); $g.Dispose()
    $bmp.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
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
                # At the top nothing is above the pane; at the bottom the last control can be reached.
                $high = @($shown | Where-Object { (Rect $_.H).T -lt $pr.T - 1 })
                Check "page '$($tab.Text)' starts at its top  [$(($high | ForEach-Object { $_.Text }) -join ' | ')]" ($high.Count -eq 0)
                [void][Ss]::PostMessage($form, 0x0115, [IntPtr]7, [IntPtr]::Zero)   # WM_VSCROLL, SB_BOTTOM
                Start-Sleep -Milliseconds 200
                $shown = @([Ss]::Children($pane.H) | Where-Object { [Ss]::IsWindowVisible($_.H) })
                $low = @($shown | Where-Object { (Rect $_.H).B -gt $pr.B + 1 })
                Check "page '$($tab.Text)' scrolls to its end  [$(($low | ForEach-Object { $_.Text }) -join ' | ')]" ($low.Count -eq 0)
            }
        }
        [void][Ss]::PostMessage($form, 0x0111, [IntPtr]2, [IntPtr]::Zero)   # Cancel
        Check 'Cancel closes the window' ([bool](Wait-Until { $script:p.Refresh(); $script:p.HasExited } 8000))
        if (-not $script:p.HasExited) { $script:p.Kill() }
    }
}
finally {
    if ($script:p -and -not $script:p.HasExited) { $script:p.Kill() }
    if ($null -eq $savedArea) { Remove-Item Env:\NUVIEWER_TEST_WORK_AREA -ErrorAction SilentlyContinue } else { $env:NUVIEWER_TEST_WORK_AREA = $savedArea }
    Remove-Item -Recurse -Force $scratch -ErrorAction SilentlyContinue
}
Write-Host "`nResults: $script:pass passed, $script:fail failed.  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }

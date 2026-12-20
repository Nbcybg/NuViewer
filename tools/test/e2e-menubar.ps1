# The menu bar in the viewer, the gallery and the editor: while a menu is open, the pointer moving onto
# another title must switch it at once (one popup at a time, never nested), the arrow keys move between
# titles with wrap, a press on the strip belongs to the bar and not to the picture under it, and a
# hundred switches leak no GDI / USER objects and leave the picture and the window as they were.
# Messages only (no real mouse / keyboard), scratch settings.
#   tools\test\e2e-menubar.ps1 [-Dir <folder with the exes>] [-Only viewer|gallery|editor]
param([string]$Dir, [string]$Only)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Dir) { $Dir = Join-Path $target 'release' }
$exes = @{ viewer = (Join-Path $Dir 'nuviewer.exe'); gallery = (Join-Path $Dir 'nugallery.exe'); editor = (Join-Path $Dir 'nueditor.exe') }
foreach ($e in $exes.Values) { if (-not (Test-Path $e)) { throw "missing $e" } }
if ($Only -and @('viewer', 'gallery', 'editor') -notcontains $Only) { throw "-Only takes viewer, gallery or editor" }

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Mb {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, int m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool GetMenuItemInfo(IntPtr m, uint pos, bool byPos, ref MII mii);
    [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr proc, uint flags);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct MII { public uint cbSize, fMask, fType, fState, wID; public IntPtr hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData, dwTypeData; public uint cch; public IntPtr hbmpItem; }
    // Visible popup menus (#32768) of a process, topmost first.
    public static List<IntPtr> Popups(uint pid) {
        var l = new List<IntPtr>();
        EnumWindows(delegate(IntPtr h, IntPtr p) {
            uint q; GetWindowThreadProcessId(h, out q);
            var c = new StringBuilder(64); GetClassName(h, c, 64);
            if (q == pid && c.ToString() == "#32768" && IsWindowVisible(h)) { l.Add(h); }
            return true;
        }, IntPtr.Zero);
        return l;
    }
    // Does line `pos` open an enabled submenu?
    public static bool SubmenuAt(IntPtr hm, uint pos) {
        var mi = new MII(); mi.cbSize = (uint)Marshal.SizeOf(typeof(MII)); mi.fMask = 0x105; // MIIM_FTYPE | MIIM_SUBMENU | MIIM_STATE
        return GetMenuItemInfo(hm, pos, true, ref mi) && mi.hSubMenu != IntPtr.Zero && (mi.fState & 0x3) == 0;
    }
    // GDI and USER objects of a process: [gdi, user], or [-1, -1] when it cannot be read.
    public static int[] Gui(uint pid) {
        IntPtr p = OpenProcess(0x0400, false, pid);                    // PROCESS_QUERY_INFORMATION
        if (p == IntPtr.Zero) { p = OpenProcess(0x1000, false, pid); } // PROCESS_QUERY_LIMITED_INFORMATION
        if (p == IntPtr.Zero) { return new int[] { -1, -1 }; }
        try { return new int[] { (int)GetGuiResources(p, 0), (int)GetGuiResources(p, 1) }; }
        finally { CloseHandle(p); }
    }
}
'@

$work = Join-Path $env:TEMP ('nv-menubar-' + [guid]::NewGuid().ToString('N').Substring(0, 6))
New-Item -ItemType Directory -Force $work | Out-Null
$pics = Join-Path $work 'pics'
New-Item -ItemType Directory -Force $pics | Out-Null
$env:NUVIEWER_SETTINGS = Join-Path $work 'viewer.ini'
$env:NUGALLERY_STATE = Join-Path $work 'gallery-state.ini'
$env:LOCALAPPDATA = Join-Path $work 'local'
New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
Set-Content -Path $env:NUVIEWER_SETTINGS -Value "start_fullscreen = 0`nfit_enlarge = 0" -Encoding ASCII
Make-Picture (Join-Path $pics 'a.png') 800 600 200
Make-Picture (Join-Path $pics 'b.png') 800 600 120

$script:started = @()
$script:proc = $null
$script:win = [IntPtr]::Zero
$script:dpi = 1.0
$script:barY = 8
$script:titles = @()

function Popups { @([Mb]::Popups([uint32]$script:proc.Id)) }
function Menu-Of([IntPtr]$popup) { [Mb]::SendMessage($popup, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero) }
function Popup-Text([IntPtr]$popup) { [In]::MenuText((Menu-Of $popup), 0) }

function Wait-Fast([scriptblock]$cond, [int]$ms = 1000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $ms) { $r = & $cond; if ($r) { return $r }; Start-Sleep -Milliseconds 15 }
    return $null
}
function Wait-Text([string]$want, [int]$ms = 1500) {
    Wait-Fast { $m = Popups; if ($m.Count -eq 1 -and (Popup-Text $m[0]) -eq $want) { $true } } $ms
}
# The first lines of every visible menu window (the root and any submenu), in no set order.
function Popup-Texts { @(Popups | ForEach-Object { Popup-Text $_ }) }
# The first line of this menu that opens an enabled submenu (-1 if none).
function Submenu-Line([IntPtr]$hm) {
    $count = [In]::GetMenuItemCount($hm)
    for ($i = 0; $i -lt $count; $i++) { if ([Mb]::SubmenuAt($hm, [uint32]$i)) { return $i } }
    return -1
}
function Wanted([string]$name) { return (-not $script:Only) -or ($script:Only -eq $name) }

# A move / press as the window handles it (client pixels): this is what reveals the bar and opens a title.
function Move-Client([int]$x, [int]$y) { [void][In]::PostMessage($script:win, 0x0200, [IntPtr]0, (Pack $x $y)) }
function Press-Client([int]$x, [int]$y) {
    [void][In]::PostMessage($script:win, 0x0201, [IntPtr]1, (Pack $x $y))
    Start-Sleep -Milliseconds 40
    [void][In]::PostMessage($script:win, 0x0202, [IntPtr]0, (Pack $x $y))
    Start-Sleep -Milliseconds 40
}
# A move / press as the menu loop delivers it: SCREEN pixels in lParam.
function Move-Screen([int]$x, [int]$y) { [void][In]::PostMessage($script:win, 0x0200, [IntPtr]0, (Pack $x $y)) }
function Press-Screen([int]$x, [int]$y) { [void][In]::PostMessage($script:win, 0x0201, [IntPtr]1, (Pack $x $y)) }
# A key to the open menu (it has the focus).
function Post-Key([int]$vk) { $m = Popups; if ($m.Count -gt 0) { [void][In]::PostMessage($m[0], 0x0100, [IntPtr]$vk, [IntPtr]::Zero) } }

function Show-Bar { Move-Client 100 1; Start-Sleep -Milliseconds 100 }

function Bar-Open([int]$x) {
    Press-Client $x $script:barY
    return Wait-Fast { $m = Popups; if ($m.Count -ge 1) { $m } } 3000
}

# Every title of the bar, found by walking right from the first one: the popup's first line changes
# when the pointer enters the next title. Each entry: X (a point inside it), Text (its first line).
function Find-Titles([int]$firstX) {
    $list = New-Object System.Collections.ArrayList
    $m = Bar-Open $firstX
    if (-not $m) { return @() }
    $text = Popup-Text $m[0]
    [void]$list.Add(@{ X = $firstX; Text = $text })
    $cw = (Client-Size)[0]
    $x = $firstX
    $step = [int](8 * $script:dpi)
    while ($true) {
        $x += $step
        if ($x -ge $cw - [int](44 * $script:dpi)) { break }   # the close button of the right end
        $s = Client-To-Screen $x $script:barY
        Move-Screen $s[0] $s[1]
        $new = Wait-Fast { $m = Popups; if ($m.Count -eq 1) { $t = Popup-Text $m[0]; if ($t -ne $text) { $t } } } 150
        if ($new) { $text = $new; [void]$list.Add(@{ X = $x; Text = $text }) }
    }
    return $list.ToArray()
}

function Move-Title([int]$i) {
    $s = Client-To-Screen $script:titles[$i].X $script:barY
    Move-Screen $s[0] $s[1]
    return [bool](Wait-Text $script:titles[$i].Text 1500)
}

# Over every title and back: one round trip per count.
function Switch-Rounds([int]$times) {
    $n = $script:titles.Count
    for ($k = 0; $k -lt $times; $k++) {
        for ($i = 1; $i -lt $n; $i++) { if (-not (Move-Title $i)) { return $false } }
        for ($i = $n - 2; $i -ge 0; $i--) { if (-not (Move-Title $i)) { return $false } }
    }
    return $true
}

function Key-Switch([int]$vk, [string]$want) {
    if ($vk -eq 0x27) {
        # Right opens a submenu when the selected line has one: close it, move off it, try again.
        for ($t = 0; $t -lt 4; $t++) {
            Post-Key 0x27
            if (Wait-Text $want 1200) { return $true }
            if ((Popups).Count -gt 1) {
                Post-Key 0x25; Start-Sleep -Milliseconds 120
                Post-Key 0x28; Start-Sleep -Milliseconds 120
            }
        }
        return $false
    }
    Post-Key $vk
    return [bool](Wait-Text $want 1500)
}

function Test-App([string]$name, [string]$exe, [string[]]$argl, [scriptblock]$after) {
    Write-Host "`n[$name]"
    $script:proc = Start-Process $exe -ArgumentList $argl -PassThru
    $script:started += $script:proc
    $script:viewer = $script:proc
    $script:win = Wait-Until { $script:proc.Refresh(); if ($script:proc.MainWindowHandle -ne [IntPtr]::Zero -and $script:proc.MainWindowTitle -ne '') { $script:proc.MainWindowHandle } } 20000
    Check "$name starts" ($null -ne $script:win)
    if (-not $script:win) { return }
    Start-Sleep -Milliseconds 900
    $script:dpi = [double][In]::GetDpiForWindow($script:win) / 96.0
    # A move at the resting mouse's own point is ignored by the program (by design): keep our moves on
    # another row than the real cursor, so that never happens to us.
    $script:barY = [int](8 * $script:dpi)
    $c = New-Object Mb+POINT
    [void][Mb]::GetCursorPos([ref]$c)
    if ((Client-To-Screen 0 $script:barY)[1] -eq $c.Y) { $script:barY += 4 }

    Show-Bar
    $script:titles = @(Find-Titles ([int](42 * $script:dpi)))
    Check "$name the bar shows its titles" ($script:titles.Count -ge 3) ("{0} titles" -f $script:titles.Count)
    if ($script:titles.Count -lt 3) { return }

    # A press on another title opens it, at once and alone; a press on the open title closes it.
    $s = Client-To-Screen $script:titles[1].X $script:barY
    Press-Screen $s[0] $s[1]
    Check "$name a press on another title opens it" ([bool](Wait-Text $script:titles[1].Text 2000))
    Check "$name still exactly one popup" ((Popups).Count -eq 1)
    Press-Screen $s[0] $s[1]
    Check "$name a press on the open title closes it" ([bool](Wait-Fast { (Popups).Count -eq 0 } 2000))
    Check "$name and it does not open again" ($null -eq (Wait-Fast { if ((Popups).Count -gt 0) { $true } } 300))

    # The arrow keys: Right / Left to the next / previous title, wrapping.
    Show-Bar
    Check "$name a menu opens for the keys" ([bool](Bar-Open $script:titles[0].X))
    $n = $script:titles.Count
    Check "$name Right goes to the next title" (Key-Switch 0x27 $script:titles[1].Text)
    Check "$name Left comes back" (Key-Switch 0x25 $script:titles[0].Text)
    Check "$name Left at the first title wraps to the last" (Key-Switch 0x25 $script:titles[$n - 1].Text)
    Check "$name Right at the last title wraps to the first" (Key-Switch 0x27 $script:titles[0].Text)

    # The menu is still open after the key test. A press posted with CLIENT coordinates into a running menu
    # loop would be read as SCREEN coordinates, so close it first and be sure it is closed.
    for ($k = 0; $k -lt 3 -and (Popups).Count -gt 0; $k++) { Post-Key 0x1B; Start-Sleep -Milliseconds 120 }
    Check "$name the menu is closed before the rounds" ((Popups).Count -eq 0)

    # A submenu: Right opens it, Left closes only it, and Right on a plain line goes on.
    Show-Bar
    if (-not (Bar-Open $script:titles[0].X)) {
        Check "$name a menu opens for the submenu test" $false
    } else {
        $sub = Submenu-Line (Menu-Of (Popups)[0])
        if ($sub -lt 0) {
            Skip "$name submenu" 'the first menu has no submenu'
        } else {
            $rootText = $script:titles[0].Text
            $opened = $false
            # Nothing may be selected on opening, or line 0 may be: one Down more or less covers both.
            foreach ($extra in @(1, 0, 2)) {
                for ($k = 0; $k -lt $sub + $extra; $k++) { Post-Key 0x28 }
                Post-Key 0x27
                if (Wait-Fast { if ((Popups).Count -ge 2) { $true } } 800) { $opened = $true; break }
                # Not a submenu there: Right went to another title; Left brings this one back (a fresh menu).
                Post-Key 0x25
                [void](Wait-Text $rootText 1000)
            }
            Check "$name Right opens the submenu under the selection" $opened
            if ($opened) {
                Check "$name the title is unchanged while a submenu is open" ((Popup-Texts) -contains $rootText)
                Post-Key 0x25
                Check "$name Left closes only the submenu" ([bool](Wait-Fast { if ((Popups).Count -eq 1) { $true } } 1000))
                Check "$name and the title is still the same" ((Popup-Texts) -contains $rootText)
                $next = 1
                $switched = $false
                for ($k = 0; $k -lt 10 -and -not $switched; $k++) {
                    Post-Key 0x28
                    Post-Key 0x27
                    if (Wait-Fast { if ((Popups).Count -ge 2) { $true } } 400) {
                        Post-Key 0x25   # another submenu line: close it and move on
                        continue
                    }
                    $switched = [bool](Wait-Text $script:titles[$next].Text 800)
                }
                Check "$name Right on a plain line goes on to the next title" $switched
            } else { Check 'block under $opened' $false 'the window, menu or file it waits for was missing' }
        }
        for ($k = 0; $k -lt 3 -and (Popups).Count -gt 0; $k++) { Post-Key 0x1B; Start-Sleep -Milliseconds 120 }
    }

    # Ten rounds over all titles, forth and back: nothing piles up, nothing nests.
    Show-Bar
    $title0 = Title
    $size0 = (Client-Size) -join 'x'
    if (-not (Bar-Open $script:titles[0].X)) {
        Check "$name a menu opens for the rounds" $false
        return
    }
    $ok = Switch-Rounds 1
    $base = [Mb]::Gui([uint32]$script:proc.Id)
    if ($ok) { $ok = Switch-Rounds 9 }
    $end = [Mb]::Gui([uint32]$script:proc.Id)
    Check "$name ten rounds of switching" ([bool]$ok)
    Check "$name one popup after them" ((Popups).Count -eq 1)
    if ($base[0] -lt 0 -or $end[0] -lt 0) {
        Skip "$name GDI objects after the rounds" 'GetGuiResources is not permitted'
        Skip "$name USER objects after the rounds" 'GetGuiResources is not permitted'
    } else {
        Check "$name GDI objects do not pile up (10 rounds)" (($end[0] - $base[0]) -le 10) ("gdi {0} -> {1}" -f $base[0], $end[0])
        Check "$name USER objects do not pile up (10 rounds)" (($end[1] - $base[1]) -le 10) ("user {0} -> {1}" -f $base[1], $end[1])
    }
    Post-Key 0x1B
    Check "$name Esc closes the menu" ([bool](Wait-Fast { (Popups).Count -eq 0 } 2000))
    Check "$name title and window unchanged (no fullscreen, other picture or zoom)" ((Title) -eq $title0 -and ((Client-Size) -join 'x') -eq $size0) (Title)

    # F10 shows the bar; Esc closes the menu, a second Esc lets go of the bar, and F10 works again.
    [void][In]::PostMessage($script:win, 0x0104, [IntPtr]0x79, [IntPtr]0)   # WM_SYSKEYDOWN F10 = an Alt tap
    Start-Sleep -Milliseconds 150
    Check "$name F10 opens the bar" ([bool](Bar-Open $script:titles[0].X))
    Post-Key 0x1B
    Check "$name Esc closes the menu of the bar" ([bool](Wait-Fast { (Popups).Count -eq 0 } 1500))
    [void][In]::PostMessage($script:win, 0x0100, [IntPtr]0x1B, [IntPtr]0)   # a second Esc lets go of the bar
    Start-Sleep -Milliseconds 150
    [void][In]::PostMessage($script:win, 0x0104, [IntPtr]0x79, [IntPtr]0)
    Start-Sleep -Milliseconds 150
    Check "$name after two Escs F10 shows the bar again" ([bool](Bar-Open $script:titles[0].X))
    for ($k = 0; $k -lt 3 -and (Popups).Count -gt 0; $k++) { Post-Key 0x1B; Start-Sleep -Milliseconds 120 }
    [void][In]::PostMessage($script:win, 0x0100, [IntPtr]0x1B, [IntPtr]0)
    Start-Sleep -Milliseconds 150
    if ($after) { & $after }
}

try {
    if (Wanted 'viewer') {
        Test-App 'viewer' $exes.viewer @("`"$(Join-Path $pics 'a.png')`"", '--new-window', '--windowed') {
            $before = Title
            Key 0x27 600
            Check 'viewer: Right still shows the next picture' ((Title) -ne $before) (Title)
        }
    }
    if (Wanted 'gallery') { Test-App 'gallery' $exes.gallery @("`"$pics`"", '--new-window', '--windowed') $null }
    if (Wanted 'editor') { Test-App 'editor' $exes.editor @("`"$(Join-Path $pics 'a.png')`"", '--new-window', '--windowed') $null }
}
catch { Write-Host "  ERROR  $_" -ForegroundColor Red; $script:fail++ }
finally {
    Stop-Started
    foreach ($p in $script:started) {
        if ($p -and -not $p.HasExited) { try { $p.Kill(); [void]$p.WaitForExit(3000) } catch {} }
    }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
Write-Host ""
Write-Host "pass=$script:pass fail=$script:fail"
if ($script:fail -gt 0) { exit 1 }

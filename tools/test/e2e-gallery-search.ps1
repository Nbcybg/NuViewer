# NuGallery's search: the three scopes (this folder / with subfolders / the whole computer), a junction that must not
# double the hits, Esc stopping a long walk, Back to the folder, opening a hit in NuViewer, and the advanced dialog
# (combined boxes, a wrong box keeps it open, Clear). Messages only (no real mouse / keyboard), fresh scratch state.
#   tools\test\e2e-gallery-search.ps1 [-Dir <folder with nugallery.exe>] [-Shots <folder for the pictures>]
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'debug' } else { Join-Path $PSScriptRoot '..\..\target\debug' }),
    [string]$Shots = (Join-Path $env:TEMP 'nv-gallery-search')
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
$g = Join-Path $Dir 'nugallery.exe'
if (-not (Test-Path $g)) { throw "missing $g" }
if (Get-Process nugallery -ErrorAction SilentlyContinue) { Write-Host 'a NuGallery is already running (maybe yours): close it first so the test gets its own window'; exit 2 }
New-Item -ItemType Directory -Force $Shots | Out-Null

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Win {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr m, uint id, uint flags);
    // The Unicode one: a Thai letter in WM_CHAR must arrive as it is (lib.ps1's PostMessage is the ANSI one).
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, EntryPoint = "PostMessageW")]
    public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
    // Visible popup menus (#32768) of a process, topmost first.
    public static List<IntPtr> Popups(uint pid) {
        var l = new List<IntPtr>();
        EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); var c = new StringBuilder(64); GetClassName(h, c, 64);
            if (q == pid && c.ToString() == "#32768" && IsWindowVisible(h)) l.Add(h); return true; }, IntPtr.Zero);
        return l;
    }
    // Top-level windows of one class of a process (the advanced search form is "NuViewerForm").
    public static List<IntPtr> Windows(uint pid, string cls) {
        var l = new List<IntPtr>();
        EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); var c = new StringBuilder(64); GetClassName(h, c, 64);
            if (q == pid && c.ToString() == cls) l.Add(h); return true; }, IntPtr.Zero);
        return l;
    }
}
'@

# ---- scratch trees ---------------------------------------------------------------------------------------------------
$root = Join-Path $env:TEMP 'nug_search_root'
$other = Join-Path $env:TEMP 'nug_search_other'
$long = Join-Path $env:TEMP 'nug_search_long'
if (Test-Path (Join-Path $root 'link')) { [IO.Directory]::Delete((Join-Path $root 'link')) }
foreach ($d in @($root, $other, $long)) { if (Test-Path $d) { [IO.Directory]::Delete($d, $true) } ; New-Item -ItemType Directory $d | Out-Null }
foreach ($d in @('a\b\c')) { New-Item -ItemType Directory (Join-Path $root $d) -Force | Out-Null }

# A picture of a known size, padded after its end marker so it is over 100 KB too (decoders ignore the tail).
function New-Pic([string]$path, [int]$w, [int]$h, [bool]$pad) {
    Make-Picture $path $w $h 40
    if ($pad) {
        $fs = [IO.File]::Open($path, 'Append')
        try { $fs.Write((New-Object byte[] 120000), 0, 120000) } finally { $fs.Close() }
    }
}
$thai1 = -join ([int[]](0x0E20, 0x0E32, 0x0E29, 0x0E32) | ForEach-Object { [char]$_ })   # "language"
$thai2 = -join ([int[]](0x0E23, 0x0E39, 0x0E1B) | ForEach-Object { [char]$_ })            # "picture"
# root: 12 PNGs (4 padded) at 320x240, a broken video, a Thai-named PNG
for ($i = 1; $i -le 12; $i++) { New-Pic (Join-Path $root ('p{0:00}.png' -f $i)) 320 240 ($i -le 4) }
[IO.File]::WriteAllBytes((Join-Path $root 'root-broken.mp4'), (New-Object byte[] 400))
New-Pic (Join-Path $root "root-$thai2-$thai1.png") 320 240 $false
# a: 12 PNGs (4 padded) at 640x480
for ($i = 1; $i -le 12; $i++) { New-Pic (Join-Path $root ('a\q{0:00}.png' -f $i)) 640 480 ($i -le 4) }
# a\b: 12 PNGs (4 padded) at 100x50
for ($i = 1; $i -le 12; $i++) { New-Pic (Join-Path $root ('a\b\r{0:00}.png' -f $i)) 100 50 ($i -le 4) }
# a\b\c: a text file and a Thai-named picture
Set-Content (Join-Path $root 'a\b\c\c-note.txt') 'just some words' -Encoding ASCII
New-Pic (Join-Path $root "a\b\c\c-$thai2.png") 320 240 $false
# other: two files
New-Pic (Join-Path $other 'o1.png') 32 32 $false
Set-Content (Join-Path $other 'o2.txt') 'elsewhere' -Encoding ASCII
# A junction back to the root: the walk lists it but must never go into it (or every file would be found twice).
& cmd /C mklink /J (Join-Path $root 'link') $root | Out-Null
# A deep tree for the Esc check: $long_top x 20 folders (the walk delay makes it slow enough).
$long_top = 30
for ($i = 0; $i -lt $long_top; $i++) {
    $top = Join-Path $long ('t{0:00}' -f $i)
    [IO.Directory]::CreateDirectory($top) | Out-Null
    for ($j = 0; $j -lt 20; $j++) { [IO.Directory]::CreateDirectory((Join-Path $top ('u{0:00}' -f $j))) | Out-Null }
}

# ---- scratch state and settings --------------------------------------------------------------------------------------
$st = Join-Path $env:TEMP 'nug_search_state'
if (Test-Path $st) { Remove-Item $st -Recurse -Force }
New-Item -ItemType Directory $st | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'
Set-Content $env:NUGALLERY_STATE "dir = $root`r`nview = details`r`nshow = all`r`npin_top = 1`r`n" -Encoding ASCII
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'
New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'
# Two milliseconds per entry, so the walk of the long tree is still running when the script presses Esc.
$env:NUGALLERY_TEST_WALK_MS = '2'
# The whole-computer search walks these two instead of the real computer.
$env:NUGALLERY_TEST_ROOTS = "$root;$other"

function Start-Gallery([string]$where) {
    $p = Start-Process $g -ArgumentList @("`"$where`"", '--windowed', '--new-window') -PassThru
    $w = Wait-Until { $p.Refresh(); if ($p.MainWindowHandle -ne 0 -and $p.MainWindowTitle -like '*NuGallery*') { $p.MainWindowHandle } } 25000
    Start-Sleep -Milliseconds 1200
    $script:win = $w
    return $p
}
$script:gp = Start-Gallery $root
try {
    function GT { $script:gp.Refresh(); $script:gp.MainWindowTitle }
    function Items { if ((GT) -match '(\d+) items?') { [int]$Matches[1] } else { -1 } }
    function Search-Line { if ((GT) -match ' SEARCH\[scope=(\w+) searching=(\d) found=(\d+) unreadable=(\d+) stopped=(\d) criteria=([^\]]*)\]') { @($Matches[1], [int]$Matches[2], [int]$Matches[3], [int]$Matches[4], [int]$Matches[5], $Matches[6]) } else { $null } }
    function Scope-Rect { if ((GT) -match ' SCOPE\[(-?\d+)\|(-?\d+)\|(-?\d+)\|(-?\d+)\|(-?\d+)\]') { @([int]$Matches[1], [int]$Matches[2], [int]$Matches[3], [int]$Matches[4], [int]$Matches[5]) } else { $null } }
    function Folder-Text { if ((GT) -match ' FOLDER\[([^\]]*)\]') { $Matches[1] } else { '' } }
    # A toolbar button's rectangle by name (scope / show / sort), from the test line's TB[...].
    function Btn-Rect([string]$name) {
        if ((GT) -match ' TB\[([^\]]*)\]') {
            foreach ($part in ($Matches[1] -split ';')) {
                if ($part -match "^$name@(-?\d+),(-?\d+),(-?\d+),(-?\d+)$") { return @([int]$Matches[1], [int]$Matches[2], [int]$Matches[3], [int]$Matches[4]) }
            }
        }
        return $null
    }
    function Click-Btn([string]$name) {
        # A pointer on the toolbar makes the menu bar slide in (the toolbar moves 28 px down): go back to the
        # list first and let it hide, so the rectangle read from the title is the one on screen.
        [void][In]::PostMessage($script:win, 0x0200, [IntPtr]0, (Pack 300 300))
        Start-Sleep -Milliseconds 450
        $r = Btn-Rect $name
        if ($r) { Click ([int](($r[0] + $r[2]) / 2)) ([int](($r[1] + $r[3]) / 2)) }
        return $null -ne $r
    }
    function Show-Id { if ((GT) -match ' SHOW\[(\w+)\]') { $Matches[1] } else { '' } }
    # Choose a scope / Show line and check the marker really changed (once again if it did not).
    function Choose-Scope([string]$label, [string]$id) {
        for ($k = 0; $k -lt 2; $k++) {
            if (Click-Btn 'scope') {
                $mw = Menu-Window
                if ($mw -and (Menu-Choose $mw $label)) {
                    if (Wait-Until { $s = Search-Line; if ($s -and $s[0] -eq $id) { $true } } 3000) { return $true }
                }
            }
        }
        return $false
    }
    function Choose-Show([string]$label, [string]$id) {
        for ($k = 0; $k -lt 2; $k++) {
            if (Click-Btn 'show') {
                $mw = Menu-Window
                if ($mw -and (Menu-Choose $mw $label)) {
                    if (Wait-Until { if ((Show-Id) -eq $id) { $true } } 3000) { return $true }
                }
            }
        }
        return $false
    }
    function Inject([int]$vk, [int]$mods = 0, [int]$wait = 150) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
    function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][Win]::PostMessageW($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 25 }; Start-Sleep -Milliseconds 150 }
    function Focus-Box { Inject 0x46 1 150; Inject 0x41 1 60; Inject 0x2E 0 100 }   # Ctrl+F, select all, delete
    function Box { if ((GT) -match ' BOX\[(\w+)\]') { $Matches[1] } else { '' } }
    function Shot([string]$file) { $b = Grab; $b.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }
    function Shot-Window([IntPtr]$h, [string]$file) {
        $r = New-Object In+RECT; [void][In]::GetWindowRect($h, [ref]$r)
        $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
        $gr = [System.Drawing.Graphics]::FromImage($bmp); $dc = $gr.GetHdc()
        [void][In]::PrintWindow($h, $dc, 2); $gr.ReleaseHdc($dc); $gr.Dispose()
        $bmp.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    }
    # --- menus ---
    function Menus { [Win]::Popups([uint32]$script:gp.Id) }
    function Menu-Window { Wait-Until { $m = Menus; if ($m.Count -ge 1) { $m[0] } } 4000 }
    function Menu-Lines($w) { $h = [In]::SendMessage($w, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero); $n = [In]::GetMenuItemCount($h); if ($n -lt 1) { return @() }; @(0..($n - 1) | ForEach-Object { [In]::MenuText($h, $_) }) }
    function Menu-Key($w, [int]$vk, [int]$wait = 80) { [void][In]::SendMessage($w, 0x0100, [IntPtr]$vk, [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
    function Menu-Hilite($w) { $h = [In]::SendMessage($w, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero); $n = [In]::GetMenuItemCount($h); for ($i = 0; $i -lt $n; $i++) { if ([Win]::GetMenuState($h, [uint32]$i, 0x400) -band 0x80) { return $i } }; return -1 }
    function Menu-Highlight($w, [int]$pos, [int]$n) { for ($k = 0; $k -le $n; $k++) { if ((Menu-Hilite $w) -eq $pos) { return $true }; Menu-Key $w 0x28 50 }; return $false }
    function Menu-Choose($w, [string]$text) {
        $lines = Menu-Lines $w
        $pos = -1
        for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -like "$text*") { $pos = $i; break } }
        if ($pos -lt 0 -or -not (Menu-Highlight $w $pos $lines.Count)) { Menu-Key $w 0x1B; return $false }
        Menu-Key $w 0x0D 500
        return $true
    }

    Write-Host "`n[1] This folder: typing filters at once"
    Focus-Box
    Typed 'p0'
    $ok = Wait-Until { if ((Items) -eq 9) { $true } } 4000
    Check 'this folder finds the 9 files whose name has p0' ([bool]$ok) ("items=" + (Items) + " title=" + (GT))
    Shot '01-this-folder.png'
    # "This folder" chosen while results are shown keeps the word as the live filter of the folder.
    Check 'subfolders chosen (this folder keeps the word)' (Choose-Scope 'This folder and its subfolders' 'subfolders')
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 0 -and $s[2] -eq 9) { $true } } 12000
    Check 'the subfolder walk finds the same 9' ([bool]$ok) (GT)
    Check 'this folder chosen again' (Choose-Scope 'This folder' 'folder')
    Start-Sleep -Milliseconds 1200
    Check 'back in this folder the word still filters (9 items)' ((Items) -eq 9) (Items)
    Check 'and the search listing is left' ((Search-Line)[2] -eq 0) (GT)

    Write-Host "`n[2] Subfolders: the walk starts on Enter"
    Focus-Box
    $sr = Scope-Rect
    Check 'the scope button has a place in the toolbar' ($null -ne $sr) (GT)
    Check 'the scope button is wide enough for its text' ([bool]($sr -and ($sr[4] + 8 -le ($sr[2] - $sr[0])))) (GT)
    if ($sr) {
        [void](Click-Btn 'scope')
        $mw = Menu-Window
        Check 'the scope button opens its menu' ($null -ne $mw)
        if ($mw) {
            $lines = Menu-Lines $mw
            Write-Host "      scope menu: $($lines -join ' | ')"
            Check 'the menu offers the three scopes' ((@($lines | Where-Object { $_ -like 'This folder*' }).Count) -eq 2 -and (@($lines | Where-Object { $_ -like 'Whole computer*' }).Count) -eq 1) ($lines -join '|')
            Check 'and the advanced search' ((@($lines | Where-Object { $_ -like 'Advanced search*' }).Count) -eq 1) ($lines -join '|')
            Shot-Window $mw '02-scope-menu.png'
            Check 'subfolders chosen' (Menu-Choose $mw 'This folder and its subfolders') 'the line was not found'
            Check 'and the marker says so' ([bool](Wait-Until { $s = Search-Line; if ($s -and $s[0] -eq 'subfolders') { $true } } 3000)) (GT)
        }
    }
    Focus-Box
    Check 'emptying the box keeps it open (the next word goes there)' ([bool](Wait-Until { if ((Box) -eq 'search') { $true } } 2000)) (GT)
    Typed 'q0'
    Inject 0x0D 0 250   # Enter
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 0 -and $s[2] -eq 9) { $true } } 8000
    Check 'with subfolders the 9 q0 files under a are found' ([bool]$ok) (GT)

    Write-Host "`n[3] Whole computer: every file once (the junction is not walked)"
    Focus-Box
    Check 'whole computer chosen' (Choose-Scope 'Whole computer' 'computer')
    Focus-Box
    Typed 'png'
    Inject 0x0D 0 250   # Enter
    # 12 + 12 + 12 PNGs, the Thai one in root, the Thai one in c, o1.png: 39 (a junction that was walked would double root's 13)
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[0] -eq 'computer' -and $s[1] -eq 0 -and $s[2] -eq 39) { $true } } 20000
    Check 'the computer search finds every PNG once (the junction is not walked)' ([bool]$ok) (GT)
    if (-not $ok) { $s = Search-Line; Write-Host "      SEARCH: $($s -join ', ')" }
    Check 'and lists all 39' ((Items) -eq 39) (Items)
    Shot '03-computer.png'

    Write-Host "`n[4] Esc stops a long walk and keeps what was found"
    Inject 0x4C 1 200          # Ctrl+L: the address box
    Typed $long
    Inject 0x0D 0 250         # Enter: open that folder
    Check 'the long folder is open' ([bool](Wait-Until { if ((GT).StartsWith('nug_search_long')) { $true } } 5000)) (GT)
    Focus-Box
    Check 'subfolders chosen' (Choose-Scope 'This folder and its subfolders' 'subfolders')
    Focus-Box
    Typed 't0'
    # The walk is slowed (NUGALLERY_TEST_WALK_MS): wait until it runs and has found something, then Esc.
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 1 -and $s[2] -gt 0) { $true } } 12000
    Check 'the long walk is running and has found something' ([bool]$ok) (GT)
    Inject 0x1B 0 500
    $s = Search-Line
    Check 'Esc stopped it (searching=0, stopped=1)' ($s -and $s[1] -eq 0 -and $s[4] -eq 1) (GT)
    $kept = $s[2]
    Start-Sleep -Milliseconds 800
    $s2 = Search-Line
    Check 'the hits stay and do not grow after it' ($s2 -and $s2[2] -eq $kept) ("$kept then $($s2[2])")
    Shot '04-stopped.png'
    Click 300 300             # a click in the list closes the search box
    Inject 0x25 4 200         # Alt+Left: Back
    $ok = Wait-Until { $s = Search-Line; if ((GT).StartsWith('nug_search_long') -and $s -and $s[1] -eq 0 -and $s[2] -eq 0 -and $s[4] -eq 0) { $true } } 6000
    Check 'Back shows the folder again (the search is gone)' ([bool]$ok) (GT)
    Check 'with its folders again' ([bool](Wait-Until { if ((Items) -eq $long_top) { $true } } 4000)) (Items)
    Inject 0x25 4 200         # Back again: the folder before it (root)
    Check 'and the one before it' ([bool](Wait-Until { if ((GT).StartsWith('nug_search_root')) { $true } } 6000)) (GT)

    Write-Host "`n[5] Opening a hit starts NuViewer with it"
    $viewer = Join-Path $Dir 'nuviewer.exe'
    if (-not (Test-Path $viewer) -or (Get-Process nuviewer -ErrorAction SilentlyContinue)) {
        Skip 'a hit opens in NuViewer' 'nuviewer.exe is not next to the gallery, or a NuViewer is already running'
    } else {
        Focus-Box
        Typed $thai1
        $ok = Wait-Until { $x = Search-Line; if ($x -and $x[1] -eq 0 -and $x[2] -eq 1) { $true } } 10000
        Check 'the Thai-named hit is the only one' ([bool]$ok) (GT)
        Inject 0x0D 0 250   # Enter: the walk again with that word, and the box closes
        $ok = Wait-Until { $x = Search-Line; if ($x -and $x[1] -eq 0 -and $x[2] -eq 1) { $true } } 10000
        Inject 0x20 0 300   # Space: open the focused hit
        $nv = Wait-Until { $p = Get-Process nuviewer -ErrorAction SilentlyContinue | Where-Object { Test-OwnedPid $_.Id } | Select-Object -First 1; if ($p) { $p } } 12000
        Check 'NuViewer was started for it' ($null -ne $nv)
        if ($nv) { Stop-Process -Id $nv.Id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Milliseconds 600
    }

    Write-Host "`n[6] The advanced dialog: combined boxes, a wrong box, Clear"
    Focus-Box                 # empty the box (it stays open now; the dialog key works from it)
    Inject 0x46 3 800         # Ctrl+Shift+F
    $dlg = Wait-Until { $w = [Win]::Windows([uint32]$script:gp.Id, 'NuViewerForm'); if ($w.Count -ge 1) { $w[$w.Count - 1] } } 5000
    Check 'Ctrl+Shift+F opens the advanced search' ($null -ne $dlg)
    if ($dlg) {
        Shot-Window $dlg '05-dialog.png'
        $ctl = @{}
        foreach ($c in [In]::Children($dlg)) { if ($c.Id -gt 0) { $ctl[$c.Id] = $c.H } }
        $box = { param($id, $text) [void][In]::SendMessage($ctl[$id], 0x000C, [IntPtr]::Zero, $text) }
        $read = { param($id) $sb = New-Object System.Text.StringBuilder 256; [void][In]::SendMessage($ctl[$id], 0x000D, [IntPtr]256, $sb); $sb.ToString() }
        $press = { param($id) [void][In]::SendMessage($ctl[$id], 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero); Start-Sleep -Milliseconds 700 }
        Check 'its boxes are there' (($ctl.ContainsKey(13)) -and ($ctl.ContainsKey(30)) -and ($ctl.ContainsKey(34)) -and ($ctl.ContainsKey(60))) ($ctl.Keys -join ',')
        # One grid: in each column every first box starts at one x and every second box at another.
        $rc = @{}
        foreach ($id in $ctl.Keys) { $r = New-Object 'In+RECT'; [void][In]::GetWindowRect($ctl[$id], [ref]$r); $rc[$id] = $r }
        $xs = { param($ids) @($ids | ForEach-Object { $rc[$_].L } | Sort-Object -Unique) }
        $left1 = @(10, 11, 12, 13, 30, 32)
        $left2 = @(31, 33)
        $right1 = @(34, 36, 40, 42, 44, 46, 48)
        $right2 = @(35, 37, 41, 45, 47)
        Check 'the left column boxes start at one x' ((& $xs $left1).Count -eq 1) ((& $xs $left1) -join ',')
        Check 'the left column second boxes start at one x' ((& $xs $left2).Count -eq 1) ((& $xs $left2) -join ',')
        Check 'the right column boxes start at one x' ((& $xs $right1).Count -eq 1) ((& $xs $right1) -join ',')
        Check 'the right column second boxes start at one x' ((& $xs $right2).Count -eq 1) ((& $xs $right2) -join ',')
        [void][In]::SendMessage($ctl[10], 0x014E, [IntPtr]1, [IntPtr]::Zero)   # Where = with subfolders
        & $box 13 'png'
        & $box 30 '100 KB'
        & $box 34 '300'
        & $press 60
        $s = Wait-Until { $x = Search-Line; if ($x -and $x[1] -eq 0 -and $x[2] -eq 8) { $x } } 12000
        Check 'size + width + extension together find the 8 padded PNGs' ($null -ne $s) (GT)
        Check 'the dialog closed after a good search' (([Win]::Windows([uint32]$script:gp.Id, 'NuViewerForm')).Count -eq 0)
        Shot '06-dialog-results.png'
        # Open it again: it shows the criteria in force.
        Inject 0x46 3 800
        $dlg = Wait-Until { $w = [Win]::Windows([uint32]$script:gp.Id, 'NuViewerForm'); if ($w.Count -ge 1) { $w[$w.Count - 1] } } 5000
        $ctl = @{}
        foreach ($c in [In]::Children($dlg)) { if ($c.Id -gt 0) { $ctl[$c.Id] = $c.H } }
        Check 'opening it again shows the criteria in force' ((& $read 13) -eq 'png' -and (& $read 30) -ne '') ((& $read 13) + ' / ' + (& $read 30))
        & $box 30 'banana'
        & $press 60
        Start-Sleep -Milliseconds 400
        Check 'a box that cannot be read keeps the dialog open' (([Win]::Windows([uint32]$script:gp.Id, 'NuViewerForm')).Count -eq 1)
        Check 'and the error is shown in it' ((& $read 50) -ne '') (& $read 50)
        & $press 61   # Clear
        Check 'Clear empties the boxes' ((& $read 13) -eq '' -and (& $read 30) -eq '') ("'" + (& $read 13) + "' / '" + (& $read 30) + "'")
        [void][In]::SendMessage($dlg, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_CLOSE
        Start-Sleep -Milliseconds 500
    }

    Write-Host "`n[6b] The Folder column, Show only, and a search that follows it"
    Inject 0x23 0 500   # End: the last of the 8 hits is q04.png (in a)
    Check 'a hit below the start folder shows start\a in the Folder column' ((Folder-Text) -eq 'nug_search_root\a') (Folder-Text)
    [void](Click-Btn 'scope'); $mw = Menu-Window; if ($mw) { [void](Menu-Choose $mw 'Clear search') }
    Check 'the search is cleared' ([bool](Wait-Until { $s = Search-Line; if ($s -and $s[2] -eq 0) { $true } } 4000)) (GT)
    Start-Sleep -Milliseconds 1400
    Check 'Pictures only chosen' (Choose-Show 'Pictures only' 'pictures')
    Focus-Box
    Typed 'c-note'
    Inject 0x0D 0 250
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 0 -and $s[2] -eq 1) { $true } } 12000
    Check 'the text file is a hit' ([bool]$ok) (GT)
    Check 'but Pictures only hides it' ((Items) -eq 0) (Items)
    # Changing Show while results are listed walks again: the hidden hit comes back.
    [void](Click-Btn 'show'); $mw = Menu-Window; if ($mw) { [void](Menu-Choose $mw 'All files') }
    Check 'All files is back' ([bool](Wait-Until { if ((Show-Id) -eq 'all') { $true } } 3000)) (GT)
    $ok = Wait-Until { if ((Items) -eq 1) { $true } } 12000
    Check 'All files brings it back (the walk ran again)' ([bool]$ok) (Items)
    # Criteria that name a type are not hidden by Show: Documents with Pictures only still finds the text file.
    [void](Click-Btn 'show'); $mw = Menu-Window; if ($mw) { [void](Menu-Choose $mw 'Pictures only') }
    Check 'Pictures only again' ([bool](Wait-Until { if ((Show-Id) -eq 'pictures') { $true } } 3000)) (GT)
    Inject 0x46 3 800
    $dlg = Wait-Until { $w = [Win]::Windows([uint32]$script:gp.Id, 'NuViewerForm'); if ($w.Count -ge 1) { $w[$w.Count - 1] } } 5000
    if ($dlg) {
        $ctl = @{}
        foreach ($c in [In]::Children($dlg)) { if ($c.Id -gt 0) { $ctl[$c.Id] = $c.H } }
        & $press 61   # Clear the old criteria
        & $box 11 'c-note'
        [void][In]::SendMessage($ctl[24], 0x00F1, [IntPtr]1, [IntPtr]::Zero)   # BM_SETCHECK: Documents
        [void][In]::SendMessage($ctl[10], 0x014E, [IntPtr]1, [IntPtr]::Zero)   # Where = with subfolders
        & $press 60
        $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 0 -and $s[2] -eq 1) { $true } } 12000
        Check 'Documents with Pictures only still finds the text file' ([bool]$ok) (GT)
        Check 'and it is listed' ((Items) -eq 1) (Items)
    }
    [void](Click-Btn 'show'); $mw = Menu-Window; if ($mw) { [void](Menu-Choose $mw 'All files') }
    Start-Sleep -Milliseconds 900

    Write-Host "`n[7] Thumbnails view: a width criteria filters this folder"
    Check 'this folder chosen' (Choose-Scope 'This folder' 'folder')
    Start-Sleep -Milliseconds 500
    Inject 0x31 1 500   # Ctrl+1: thumbnails
    Focus-Box           # empty the box
    Inject 0x46 3 800  # the dialog
    $dlg = Wait-Until { $w = [Win]::Windows([uint32]$script:gp.Id, 'NuViewerForm'); if ($w.Count -ge 1) { $w[$w.Count - 1] } } 5000
    if ($dlg) {
        $ctl = @{}
        foreach ($c in [In]::Children($dlg)) { if ($c.Id -gt 0) { $ctl[$c.Id] = $c.H } }
        & $press 61      # Clear
        & $box 34 '300'  # width from
        & $press 60
        # root: 13 PNGs at 320 px wide (12 p + the Thai one), the broken video and 2 folders have no width.
        $ok = Wait-Until { if ((Items) -eq 13) { $true } } 25000
        Check 'width >= 300 in the thumbnails view keeps the 13 PNGs of this folder' ([bool]$ok) (Items)
        Shot '07-criteria-thumbs.png'
    }

    Write-Host "`n[8] A file deleted on disk, then F5"
    # Clear what section 7 left (the width criteria) so the counts below are plain.
    [void](Click-Btn 'scope'); $mw = Menu-Window; if ($mw) { [void](Menu-Choose $mw 'Clear search') }
    Check 'the search is cleared' ([bool](Wait-Until { $s = Search-Line; if ($s -and $s[2] -eq 0) { $true } } 4000)) (GT)
    Inject 0x32 1 500   # details, so a row is one file
    Check 'subfolders chosen for the F5 check' (Choose-Scope 'This folder and its subfolders' 'subfolders')
    Focus-Box
    Typed 'q0'
    Inject 0x0D 0 250
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 0 -and $s[2] -eq 9) { $true } } 20000
    Check 'the 9 q0 files are listed' ([bool]$ok) (GT)
    Check 'and the details columns of the hits are filled' ([bool](Wait-Until { if ((GT) -match 'FACTS\[9/9 done\]') { $true } } 10000)) (GT)
    Remove-Item (Join-Path $root 'a\q05.png') -Force
    Inject 0x24 0 250   # Home
    for ($k = 0; $k -lt 4; $k++) { Inject 0x28 0 120 }   # Down to q05.png (q01 is the first)
    Check 'the deleted file is the focused row' ((GT) -match '1 selected: q05\.png') (GT)
    Inject 0x74 0 300   # F5: the walk again
    $ok = Wait-Until { $s = Search-Line; if ($s -and $s[1] -eq 0 -and $s[2] -eq 8) { $true } } 20000
    Check 'F5 walked again and the count is one less' ([bool]$ok) (GT)

    Write-Host "`n[9] Views of the results"
    Inject 0x31 1 500   # Ctrl+1 thumbnails
    Shot '08-results-thumbs.png'
    Inject 0x32 1 500   # Ctrl+2 details
    Shot '09-results-details.png'
}
finally {
    # The viewer the gallery started is this run's too (the gallery no longer knows it once it is killed).
    Get-Process nuviewer -ErrorAction SilentlyContinue | Where-Object { Test-OwnedPid $_.Id } | Stop-Process -Force -ErrorAction SilentlyContinue
    if ($script:gp -and -not $script:gp.HasExited) { $script:gp.Kill() }
    if (Test-Path (Join-Path $root 'link')) { [IO.Directory]::Delete((Join-Path $root 'link')) }
    foreach ($d in @($root, $other, $long)) { Remove-Item $d -Recurse -Force -ErrorAction SilentlyContinue }
    Remove-Item $st -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "`npass=$($script:pass) fail=$($script:fail) skip=$($script:skip).  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }

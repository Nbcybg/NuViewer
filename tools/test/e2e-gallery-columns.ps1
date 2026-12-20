# NuGallery's details view: the facts columns (dimensions, length, fps, frames, codec, tags), sorting by a column
# with a header click, the header's menu that hides a column (kept after a restart), and the columns that are dropped
# when the window is narrow. Messages only (no real mouse / keyboard), fresh scratch state / settings / caches.
#   tools\test\e2e-gallery-columns.ps1 [-Dir <folder with nugallery.exe>] [-Shots <folder for the pictures>]
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'debug' } else { Join-Path $PSScriptRoot '..\..\target\debug' }),
    [string]$Shots = (Join-Path $env:TEMP 'nv-gallery-columns'),
    # A real MP4 (make one with: cargo run -p nv-media --example mkclip -- clip.mp4). The clip checks are skipped
    # with a note when it is not given.
    [string]$Clip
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
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr m, uint id, uint flags);
    // Visible popup menus (#32768) of a process, topmost first.
    public static List<IntPtr> Popups(uint pid) {
        var l = new List<IntPtr>();
        EnumWindows((h, p) => { uint q; GetWindowThreadProcessId(h, out q); var c = new StringBuilder(64); GetClassName(h, c, 64);
            if (q == pid && c.ToString() == "#32768" && IsWindowVisible(h)) l.Add(h); return true; }, IntPtr.Zero);
        return l;
    }
}
'@

# ---- scratch folder: one file of every kind the columns describe ------------------------------------------------------
$root = Join-Path $env:TEMP 'nug_columns'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory $root | Out-Null
Make-Picture (Join-Path $root 'a-320x240.png') 320 240 100
Make-Picture (Join-Path $root 'b-640x480.png') 640 480 100
Make-Picture (Join-Path $root 'c-100x50.png') 100 50 40
$bmp = New-Object System.Drawing.Bitmap 200, 120
$gr = [System.Drawing.Graphics]::FromImage($bmp); $gr.Clear([System.Drawing.Color]::FromArgb(60, 120, 180)); $gr.Dispose()
$bmp.Save((Join-Path $root 'd-photo.jpg'), [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose()
# An animated GIF: 3 frames of 100 ms, 4x4 (written here, the container is all the facts reader looks at).
$gif = New-Object System.Collections.Generic.List[byte]
$gif.AddRange([byte[]](0x47, 0x49, 0x46, 0x38, 0x39, 0x61))          # GIF89a
$gif.AddRange([byte[]](4, 0, 4, 0, 0x80, 0, 0))                     # 4x4, a global colour table of 2
$gif.AddRange([byte[]](0, 0, 0, 255, 255, 255))
for ($i = 0; $i -lt 3; $i++) {
    $gif.AddRange([byte[]](0x21, 0xF9, 4, 0, 10, 0, 0, 0))          # graphic control: delay 10/100 s
    $gif.AddRange([byte[]](0x2C, 0, 0, 0, 0, 4, 0, 4, 0, 0))        # image descriptor 4x4
    $gif.Add(2)
    $gif.AddRange([byte[]](2, 0x44, 0x01, 0))                       # one data sub-block, then the end
}
$gif.Add(0x3B)
[IO.File]::WriteAllBytes((Join-Path $root 'e-anim.gif'), $gif.ToArray())
# A WAV: 0.1 s of silence, 8 kHz, 16 bit mono.
$samples = New-Object byte[] 1600
$wav = New-Object System.Collections.Generic.List[byte]
$wav.AddRange([Text.Encoding]::ASCII.GetBytes('RIFF'))
$wav.AddRange([BitConverter]::GetBytes([int](36 + $samples.Length)))
$wav.AddRange([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
$wav.AddRange([BitConverter]::GetBytes([int]16))
$wav.AddRange([BitConverter]::GetBytes([int16]1))
$wav.AddRange([BitConverter]::GetBytes([int16]1))
$wav.AddRange([BitConverter]::GetBytes([int]8000))
$wav.AddRange([BitConverter]::GetBytes([int]16000))
$wav.AddRange([BitConverter]::GetBytes([int16]2))
$wav.AddRange([BitConverter]::GetBytes([int16]16))
$wav.AddRange([Text.Encoding]::ASCII.GetBytes('data'))
$wav.AddRange([BitConverter]::GetBytes([int]$samples.Length))
$wav.AddRange($samples)
[IO.File]::WriteAllBytes((Join-Path $root 'f-tone.wav'), $wav.ToArray())
# A broken video: random bytes (nothing to read, so its facts stay empty).
$junk = New-Object byte[] 300
(New-Object System.Random 7).NextBytes($junk)
[IO.File]::WriteAllBytes((Join-Path $root 'g-broken.mp4'), $junk)
Set-Content (Join-Path $root 'h-notes.txt') 'just some words' -Encoding ASCII
# A JPEG with an XMP sidecar: dc:subject with two keywords, one Thai (written as code points: this file stays ASCII).
$bmp = New-Object System.Drawing.Bitmap 120, 90
$gr = [System.Drawing.Graphics]::FromImage($bmp); $gr.Clear([System.Drawing.Color]::FromArgb(180, 80, 40)); $gr.Dispose()
$bmp.Save((Join-Path $root 'i-tagged.jpg'), [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose()
$thai = -join ([int[]](0x0E20, 0x0E32, 0x0E29, 0x0E32) | ForEach-Object { [char]$_ })   # "phasa": language
$sidecar = "<x:xmpmeta xmlns:x=`"adobe:ns:meta/`"><rdf:RDF xmlns:rdf=`"http://www.w3.org/1999/02/22-rdf-syntax-ns#`"><rdf:Description xmlns:dc=`"http://purl.org/dc/elements/1.1/`"><dc:subject><rdf:Bag><rdf:li>beach</rdf:li><rdf:li>$thai</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"
[IO.File]::WriteAllText((Join-Path $root 'i-tagged.jpg.xmp'), $sidecar, (New-Object System.Text.UTF8Encoding $false))
# A real video, when one was given.
if ($Clip -and (Test-Path $Clip)) { Copy-Item $Clip (Join-Path $root 'j-clip.mp4') }

# ---- scratch state and settings: details view, every file ----------------------------------------------
$st = Join-Path $env:TEMP 'nug_columns_state'
if (Test-Path $st) { Remove-Item $st -Recurse -Force }
New-Item -ItemType Directory $st | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'
Set-Content $env:NUGALLERY_STATE "dir = $root`r`nview = details`r`nshow = all`r`n" -Encoding ASCII
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'
New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'   # the title then says which columns show and where, what was read, how it is sorted

function Start-Gallery {
    $p = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
    $w = Wait-Until { $p.Refresh(); if ($p.MainWindowHandle -ne 0 -and $p.MainWindowTitle -like '*NuGallery*') { $p.MainWindowHandle } } 25000
    Start-Sleep -Milliseconds 1200
    $script:win = $w
    return $p
}
$script:gp = Start-Gallery
try {
    function GT { $script:gp.Refresh(); $script:gp.MainWindowTitle }
    function Inject([int]$vk, [int]$mods = 0, [int]$wait = 250) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
    function Cols { if ((GT) -match ' COLS\[([^\]]*)\]') { $Matches[1] } else { '' } }
    function Col-Count { @((Cols) -split ',' | Where-Object { $_ -ne '' }).Count }
    function Col-Range([string]$id) { if ((Cols) -match ("(?:^|,)" + $id + "@(\d+)-(\d+)")) { @([int]$Matches[1], [int]$Matches[2]) } else { $null } }
    # The COLS line: the columns in drawing order, and each one's left and right edge.
    function Col-Ids { @((Cols) -split ',' | Where-Object { $_ -ne '' } | ForEach-Object { ($_ -split '@')[0] }) }
    function Col-Left([int]$i) { $p = ((Cols) -split ',')[$i]; if ($p -match '@(\d+)-') { [int]$Matches[1] } else { 0 } }
    function Col-Right([int]$i) { $p = ((Cols) -split ',')[$i]; if ($p -match '-(\d+)$') { [int]$Matches[1] } else { 0 } }
    # The design order is the details view's: name and type first, then the numbers. Only the columns on
    # screen are asked for (a narrow window drops some, Rating starts hidden).
    function Check-Cols([string]$when) {
        $ids = @(Col-Ids)
        $design = @('name', 'folder', 'type', 'size', 'modified', 'dimensions', 'length', 'fps', 'frames', 'codec', 'rating', 'tags')
        $want = @($design | Where-Object { $ids -contains $_ })
        Check "the columns are in the design order $when" (($ids -join ',') -eq ($want -join ',')) ($ids -join ',')
        $over = @()
        for ($i = 1; $i -lt $ids.Count; $i++) {
            if ((Col-Left $i) -lt (Col-Right ($i - 1))) { $over += "$($ids[$i - 1])/$($ids[$i])" }
        }
        Check "no column overlaps the one before it $when" ($over.Count -eq 0) ($over -join ' ')
    }
    function Facts { if ((GT) -match ' FACTS\[(\d+)/(\d+)( done)?\]') { @([int]$Matches[1], [int]$Matches[2], [bool]$Matches[3]) } else { $null } }
    function FSort { if ((GT) -match ' FSORT\[([^\]]*)\]') { $Matches[1] } else { '' } }
    function FRow { if ((GT) -match ' FROW\[([^\]]*)\]') { $Matches[1] } else { '' } }
    function Focused { if ((GT) -match '1 selected: ([^???]+)') { $Matches[1].Trim() } else { '' } }
    function Focus-Row([int]$i) { Inject 0x24 0 200; for ($k = 0; $k -lt $i; $k++) { Inject 0x28 0 120 } }
    function Resize([int]$w) { [void][Win]::SetWindowPos($script:win, [IntPtr]::Zero, 0, 0, $w, 800, 0x0006); Start-Sleep -Milliseconds 800 }
    function Shot([string]$file) { $b = Grab; $b.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }
    # --- menus (the same way the other gallery scripts drive them) ---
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

    Write-Host "`n[1] Details view and the facts columns"
    Check 'the details view is up (the state file asked for it)' ([bool](Wait-Until { if (Cols) { $true } } 8000)) (GT)
    $default = Cols
    Write-Host "      columns: $default"
    foreach ($c in 'name', 'type', 'size', 'modified', 'dimensions', 'length', 'fps', 'frames', 'codec', 'tags') {
        Check "the $c column shows by default" ($default -match "(?:^|,)$c@") $default
    }
    Check 'the rating column starts hidden' (-not ($default -match '(?:^|,)rating@')) $default
    Check 'the folder column is not offered in a plain folder' (-not ($default -match '(?:^|,)folder@')) $default
    Check-Cols 'at first'

    Write-Host "`n[2] The facts are read in the background"
    $f = Wait-Until { $x = Facts; if ($x -and $x[2]) { $x } } 30000
    Check 'every file was read (FACTS[n/n done])' ($null -ne $f) (GT)
    if ($f) { Write-Host "      read $($f[0]) of $($f[1])" }

    Focus-Row 0
    Check 'the first row is the 320x240 PNG' ((Focused) -like 'a-320x240.png*') (Focused)
    Check 'the PNG shows its dimensions' ((FRow) -match 'size=320x240') (FRow)
    Focus-Row 1
    Check 'the 640x480 PNG shows its dimensions' ((FRow) -match 'size=640x480') (FRow)
    Focus-Row 2
    Check 'the 100x50 PNG shows its dimensions' ((FRow) -match 'size=100x50') (FRow)
    Focus-Row 3
    Check 'the JPEG shows its dimensions' ((FRow) -match 'size=200x120') (FRow)
    Focus-Row 4
    Check 'the animated GIF is 4x4 with 3 frames at 10 fps' (((FRow) -match 'size=4x4') -and ((FRow) -match 'frames=3') -and ((FRow) -match 'fps=10')) (FRow)
    Focus-Row 6
    Check 'the broken MP4 has no facts at all (empty, not a guess)' ((Focused) -like 'g-broken.mp4*' -and (FRow) -eq '') (Focused + ' / ' + (FRow))
    Focus-Row 8
    $fr = FRow
    Check 'the tagged JPEG is focused' ((Focused) -like 'i-tagged.jpg*') (Focused)
    Check 'Tags shows the sidecar keywords, the Thai one too' ($fr.Contains('tags=') -and $fr.Contains('beach') -and $fr.Contains($thai)) $fr
    if ($Clip -and (Test-Path $Clip)) {
        Focus-Row 10
        $fr = FRow
        Check 'the clip row is focused' ((Focused) -like 'j-clip.mp4*') (Focused)
        Check 'the clip shows its dimensions' ($fr -match 'size=320x240') $fr
        Check 'the clip shows its length' ($fr -match 'len=0:02') $fr
        $fps = if ($fr -match 'fps=([\d.]+)') { [double]$Matches[1] } else { 0 }
        Check 'the clip shows 25 fps' ([math]::Abs($fps - 25) -lt 0.5) $fr
        Check 'the clip shows 50 frames' ($fr -match 'frames=50') $fr
        Check 'the clip names its codec' ($fr -match 'codec=H\.264') $fr
    } else {
        Skip 'the video clip (dimensions, length, fps, frames, codec)' 'no -Clip given (make one with: cargo run -p nv-media --example mkclip -- clip.mp4)'
    }
    Shot '10-details.png'

    Write-Host "`n[3] A header click sorts by dimensions, again reverses"
    $dim = Col-Range 'dimensions'
    Check 'the dimensions column has a place in the header' ($null -ne $dim) (Cols)
    $hy = [int](14 * ([In]::GetDpiForWindow($script:win) / 96.0))
    $hx = if ($dim) { [int](($dim[0] + $dim[1]) / 2) } else { 400 }
    if ($dim) {
        Click $hx $hy
        $ok = Wait-Until { if ((FSort) -eq 'dimensions:asc') { $true } } 4000
        Check 'a click on Dimensions sorts by it, ascending' ([bool]$ok) (FSort)
        Focus-Row 0
        Check 'the smallest picture is first' ((Focused) -like 'e-anim.gif*') (Focused)
        Click $hx $hy
        $ok = Wait-Until { if ((FSort) -eq 'dimensions:desc') { $true } } 4000
        Check 'a second click reverses it' ([bool]$ok) (FSort)
        Focus-Row 0
        Check 'the largest picture is first now' ((Focused) -like 'b-640x480.png*') (Focused)
        # The last row of all: the files without dimensions end with the sidecar (the name breaks the tie).
        Focus-Row ((Facts)[1] - 1)
        Check 'a file without dimensions stays last when descending' ((Focused) -like 'i-tagged.jpg.xmp*') (Focused)
    }

    Write-Host "`n[4] The header's menu hides a column, and it stays hidden"
    [void][In]::PostMessage($script:win, 0x0205, [IntPtr]0, (Pack ([int]($hx - 3)) $hy))
    $mw = Menu-Window
    Check 'a right click on the header opens a menu' ($null -ne $mw)
    if ($mw) {
        $lines = Menu-Lines $mw
        Write-Host "      menu: $($lines -join ' | ')"
        Check 'the menu lists every column with a check' ((@($lines | Where-Object { $_ -like 'Tags*' }).Count) -eq 1) ($lines -join '|')
        Check 'and All columns / Default columns' ((@($lines | Where-Object { $_ -like 'All columns*' }).Count) -eq 1 -and (@($lines | Where-Object { $_ -like 'Default columns*' }).Count) -eq 1)
        Check 'Tags was hidden by the menu' (Menu-Choose $mw 'Tags') 'the Tags line was not found'
    }
    Check 'the tags column is gone' ([bool](Wait-Until { if (-not ((Cols) -match '(?:^|,)tags@')) { $true } } 4000)) (Cols)

    Write-Host "`n[5] A narrow window keeps fewer columns"
    Resize 1600
    $wide = Col-Count
    Shot '11-wide-1600.png'
    Resize 1000
    $mid = Col-Count
    Shot '12-mid-1000.png'
    Resize 700
    $narrow = Col-Count
    Shot '13-narrow-700.png'
    Write-Host "      columns: $wide at 1600 px, $mid at 1000 px, $narrow at 700 px"
    Check '1600 px has more columns than 700 px' ($narrow -lt $wide) "$wide / $narrow"
    Check 'the name column always stays' ((Cols) -match 'name@')
    Check-Cols 'in a narrow window'

    Write-Host "`n[6] A restart keeps the hidden column"
    if (-not $script:gp.HasExited) { $script:gp.Kill(); [void]$script:gp.WaitForExit(4000) }
    $script:gp = Start-Gallery
    [void](Wait-Until { if (Cols) { $true } } 10000)
    Check 'the tags column is still hidden after a restart' (-not ((Cols) -match '(?:^|,)tags@')) (Cols)
    Check 'the details view is still the view' ((GT) -match 'COLS\[')
}
finally {
    if ($script:gp -and -not $script:gp.HasExited) { $script:gp.Kill() }
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $st -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "`npass=$($script:pass) fail=$($script:fail) skip=$($script:skip).  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }

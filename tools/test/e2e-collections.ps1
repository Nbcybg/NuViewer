# Collections ("Picks") in NuGallery: a .lst opens as a listing, its entries can be rated, deleted with undo, added to
# another collection, reread after a hand edit, and checked / cleaned for missing files. Windowed, with its own scratch
# settings / state / collections folder; window messages in, window titles and files out (never the real mouse or keyboard).
# Needs nugallery.exe (and nuviewer.exe next to it for the gallery to start normally):
#   tools\test\e2e-collections.ps1  [-Dir <that folder>]
param([string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }))
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Dlg {
    public delegate bool EP(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EP cb, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    // A visible top-level window of class `cls` that belongs to process `pid` ("#32770" = a message box).
    public static IntPtr Of(uint pid, string cls) { IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == cls) { found = h; return false; } } return true; }, IntPtr.Zero); return found; }
}
'@
$g = Join-Path $Dir 'nugallery.exe'
$root = Join-Path $env:TEMP 'nug_collections'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
$one = Join-Path $root 'one'; $two = Join-Path $root 'two'
New-Item -ItemType Directory $one, $two | Out-Null
$aaa = Join-Path $one 'aaa.png'; $bbb = Join-Path $one 'bbb.png'; $ccc = Join-Path $two 'ccc.png'; $gone = Join-Path $two 'gone.png'
Make-Picture $aaa 300 200 60
Make-Picture $bbb 320 210 60 ([System.Drawing.Color]::FromArgb(30,160,60))
Make-Picture $ccc 280 190 50 ([System.Drawing.Color]::FromArgb(40,70,200))
$st = Join-Path $env:TEMP 'nug_collections_state'
if (Test-Path $st) { Remove-Item $st -Recurse -Force }
New-Item -ItemType Directory $st | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'
$colDir = Join-Path $env:LOCALAPPDATA 'NuViewer\collections'; New-Item -ItemType Directory $colDir -Force | Out-Null
$lst = Join-Path $colDir 'Picks.lst'
Set-Content -Path $lst -Value @($aaa, $bbb, $ccc, $gone) -Encoding UTF8

$gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
$script:win = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 15000
Start-Sleep -Milliseconds 1200
function GT { $gp.Refresh(); $gp.MainWindowTitle }
function Inject([int]$vk, [int]$mods = 0, [int]$wait = 400) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][In]::PostMessage($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 20 }; Start-Sleep -Milliseconds 200 }
function Items { if ((GT) -match '. (\d+) items?') { [int]$Matches[1] } else { -1 } }
function Lines { if (Test-Path $lst) { @(Get-Content $lst) } else { @() } }

# --- open the .lst from the address bar: it is a collection, not the folder it sits in
Inject 0x4C 1
Typed $lst
Inject 0x0D 0 1500
Check 'a .lst opens as a collection (4 items)' ((Items) -eq 4) (GT)
Check 'the title says which collection and how many are missing' ((GT) -match 'COL\[Picks\|4\|0\]') (GT)

# --- checking missing is a background job; the entries stay in the file and are flagged
Inject 0xFFFB 0 600
$ok = Wait-Until { (GT) -match 'COL\[Picks\|4\|1\]' } 6000
Check 'check missing flags the gone file' ($ok) (GT)
Check 'and the .lst still has it' ((Lines) -contains $gone) ((Lines) -join ',')

# --- rating works in a collection (an XMP sidecar next to the picture)
Click 100 100
Inject 0x35 2 800
Check 'Shift+5 writes the rating sidecar' ((Get-ChildItem $one -Filter '*.xmp').Count -ge 1) ((Get-ChildItem $one).Name -join ',')
Check 'the collection file is unchanged by a rating' ((Lines) -contains $aaa)

# --- copy works on an entry from another folder (clipboard, then paste in a folder)
Click 100 100
Inject 0x43 1 400
Inject 0x4C 1
Typed $two
Inject 0x0D 0 1200
Inject 0x56 1 1500
Check 'an entry copies out of a collection' (Test-Path (Join-Path $two 'aaa.png')) ((Get-ChildItem $two).Name -join ',')
Inject 0x4C 1
Typed $lst
Inject 0x0D 0 1500
# The missing flags are a view state: after going away and back, ask once more.
Inject 0xFFFB 0 600
[void](Wait-Until { (GT) -match 'COL\[Picks\|4\|1\]' } 6000)

# --- delete (Recycle Bin, asks first), the line stays and is flagged; Ctrl+Z brings it back and clears the flag
Inject 0x2E 0 400
$box = Wait-Until { $b = [Dlg]::Of($gp.Id, '#32770'); if ($b -ne [IntPtr]::Zero) { $b } } 4000
Check 'Delete asks first' ($null -ne $box)
if ($box) { [void][In]::PostMessage($box, 0x0111, [IntPtr]6, [IntPtr]::Zero) }   # IDYES
[void](Wait-Until { -not (Test-Path $aaa) } 8000)
Start-Sleep -Milliseconds 700
Check 'the deleted picture is gone from the disk' (-not (Test-Path $aaa))
Check 'but its line stays in the collection' ((Lines) -contains $aaa) ((Lines) -join ',')
Check 'the deleted entry is flagged missing' ((GT) -match 'COL\[Picks\|4\|2\]') (GT)
Inject 0x5A 1 1800
[void](Wait-Until { Test-Path $aaa } 8000)
Start-Sleep -Milliseconds 500
Check 'Ctrl+Z restores the picture' (Test-Path $aaa)
Check 'and the missing flag goes away' ((GT) -match 'COL\[Picks\|4\|1\]') (GT)

# --- add the selection to a new collection
Inject 0x41 1 400
Inject 0xFFFA 0 400
Typed 'More'
Inject 0x0D 0 1000
$more = Join-Path $colDir 'More.lst'
Check 'a new collection file is made' (Test-Path $more) ((Get-ChildItem $colDir).Name -join ',')
$ml = if (Test-Path $more) { @(Get-Content $more) } else { @() }
Check 'it has the three existing files' ($ml.Count -eq 3) ($ml -join ',')
Check 'the missing path is not added' (-not ($ml -contains $gone)) ($ml -join ',')

# --- a hand edit plus F5 is read back (and the paths keep their spelling)
$ddd = Join-Path $two 'ddd.png'
Make-Picture $ddd 260 180 40
Add-Content -Path $lst -Value $ddd -Encoding UTF8
Inject 0x74 0 1200
Check 'F5 rereads a hand-edited .lst (5 now)' ((Items) -eq 5) (GT)
Check 'the paths keep the spelling they had' ((Lines) -contains $aaa) ((Lines) -join ',')
Add-Content -Path $lst -Value $aaa.ToUpper() -Encoding UTF8
Inject 0x74 0 1200
Check 'a duplicate in another case is still one entry' ((Items) -eq 5) (GT)
Inject 0xFFFB 0 600
[void](Wait-Until { (GT) -match 'COL\[Picks\|5\|1\]' } 6000)

# --- clean missing: only the gone line goes, after a confirmation
Inject 0xFFFC 0 500
$box = Wait-Until { $b = [Dlg]::Of($gp.Id, '#32770'); if ($b -ne [IntPtr]::Zero) { $b } } 4000
if ($box) { [void][In]::PostMessage($box, 0x0111, [IntPtr]6, [IntPtr]::Zero) }   # IDYES
[void](Wait-Until { (GT) -match 'COL\[Picks\|4\|0\]' } 6000)
Check 'clean removes the missing line only' ((-not ((Lines) -contains $gone)) -and ((Lines) -contains $aaa)) ((Lines) -join ',')
Check 'the other lines are all still there' ((Lines).Count -eq 4) ((Lines) -join ',')

$gp.Kill(); Start-Sleep -Milliseconds 400
Stop-Started
Write-Host "pass=$script:pass fail=$script:fail"
if ($script:fail) { exit 1 }

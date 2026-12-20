# Duplicate cleanup in NuGallery's Similar pictures view: the filter groups the duplicates, the
# Keep-best window previews a group, deletes the rest through the Recycle Bin and Ctrl+Z brings the
# whole batch back; the "mark rejected" alternative writes XMP -1 and is undone too.
# Windowed, with its own scratch settings / state / thumbnail cache; window messages in, window
# titles and files out (never the real mouse or keyboard).
# Needs nugallery.exe:
#   tools\test\e2e-duplicates.ps1  [-Dir <that folder>]
param([string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }))
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Top {
    public delegate bool EP(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EP cb, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    // A visible top-level window of class `cls` that belongs to process `pid`.
    public static IntPtr Of(uint pid, string cls) { IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == cls) { found = h; return false; } } return true; }, IntPtr.Zero); return found; }
}
'@
$g = Join-Path $Dir 'nugallery.exe'
$root = Join-Path $env:TEMP 'nug_duplicates'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory $root | Out-Null
# Three identical pictures and one unrelated one (identical pixels = identical dHash; a flat
# picture hashes differently from one with a square's edges).
$red = [System.Drawing.Color]::FromArgb(200, 30, 30)
foreach ($n in 'dup1.png', 'dup2.png', 'dup3.png') { Make-Picture (Join-Path $root $n) 300 200 60 $red }
Make-Picture (Join-Path $root 'other.png') 320 210 0
$st = Join-Path $env:TEMP 'nug_duplicates_state'
if (Test-Path $st) { Remove-Item $st -Recurse -Force }
New-Item -ItemType Directory $st | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'

$gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
$script:win = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 15000
Start-Sleep -Milliseconds 1200
function GT { $gp.Refresh(); $gp.MainWindowTitle }
function Inject([int]$vk, [int]$mods = 0, [int]$wait = 500) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
function Items { if ((GT) -match '. (\d+) items?') { [int]$Matches[1] } else { -1 } }
function Form-Wait { Wait-Until { $f = [Top]::Of($gp.Id, 'NuViewerForm'); if ($f -ne [IntPtr]::Zero) { $f } } 8000 }
function Ctl([IntPtr]$form, [int]$id) { [In]::Children($form) | Where-Object { $_.Id -eq $id } | Select-Object -First 1 }
function Press([IntPtr]$form, [int]$id) { $c = Ctl $form $id; [void][In]::PostMessage($c.H, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero); Start-Sleep -Milliseconds 700 }
function Files { (Get-ChildItem $root -File).Count }

Check 'the folder opened with 4 pictures' ((Items) -eq 4) (GT)

# --- the Similar pictures filter: Exact duplicates (the test key cycles Off -> Exact -> Similar)
Inject 0xFFFE 0 800
$ok = Wait-Until { (GT) -match 'SIM\[exact hashes=4 done=(1|true)\]' } 20000
Check 'the exact filter hashed the folder' ($ok -ne $null) (GT)
Check 'it shows the three identical pictures' ((Items) -eq 3) (GT)

# --- Keep the best: the window previews the group and deletes the other two
Click 100 100
Inject 0xFFFD 0 800
$f = Form-Wait
Check 'the Keep-best window opens' ($f -ne [IntPtr]::Zero)
if ($f) {
    $list = (Ctl $f 11).H
    $rows = [In]::SendMessage($list, 0x018B, [IntPtr]::Zero, [IntPtr]::Zero)
    Check 'it previews the whole group' ($rows -eq 3) "rows=$rows"
    $sel = [In]::SendMessage($list, 0x0188, [IntPtr]::Zero, [IntPtr]::Zero).ToInt32()
    Check 'the keeper is highlighted in the list' ($sel -ge 0) "selected=$sel"
    # Picking a row by hand switches the rule to Manual (the last entry). Pick a row that is not the
    # keeper: choosing the row already kept changes nothing, so the rule would stay as it was.
    $pick = ([int]$sel + 1) % [math]::Max([int]$rows, 1)
    [void][In]::SendMessage($list, 0x0186, [IntPtr]$pick, [IntPtr]::Zero)                 # LB_SETCURSEL
    [void][In]::SendMessage($f, 0x0111, [IntPtr](11 -bor (1 -shl 16)), [IntPtr]$list)      # WM_COMMAND, LBN_SELCHANGE
    Start-Sleep -Milliseconds 300
    $combo = (Ctl $f 10).H
    $rule = [In]::SendMessage($combo, 0x0147, [IntPtr]::Zero, [IntPtr]::Zero).ToInt32()   # CB_GETCURSEL
    Check 'picking a row by hand switches to Manual' ($rule -eq 5) "rule=$rule"
    Press $f 1
} else { Check 'it previews the whole group' $false 'did not run: $f' }
[void](Wait-Until { (Files) -eq 2 } 15000)
Start-Sleep -Milliseconds 700
Check 'the rest went to the Recycle Bin' ((Files) -eq 2) "files=$((Get-ChildItem $root -File).Name -join ',')"
Check 'one of the duplicates was kept' ((Get-ChildItem $root -Filter 'dup*.png').Count -eq 1) ((Get-ChildItem $root).Name -join ',')

# --- Ctrl+Z: the whole batch comes back as one step
Inject 0x5A 1 1800
[void](Wait-Until { (Files) -eq 4 } 15000)
Start-Sleep -Milliseconds 500
Check 'Ctrl+Z brings the whole batch back' ((Files) -eq 4) "files=$((Get-ChildItem $root -File).Name -join ',')"
[void](Wait-Until { (GT) -match 'SIM\[exact hashes=4 done=(1|true)\]' } 20000)

# --- the alternative: mark the others rejected (XMP -1), also one undo step
Click 100 100
Inject 0xFFFD 0 800
$f = Form-Wait
if ($f) {
    $chk = (Ctl $f 15).H
    [void][In]::SendMessage($chk, 0x00F1, [IntPtr]1, [IntPtr]::Zero)   # BM_SETCHECK
    Press $f 1
}
$ok = Wait-Until { (Get-ChildItem $root -Filter '*.xmp').Count -ge 2 } 15000
Check 'mark rejected wrote sidecars' ($ok -ne $null) ((Get-ChildItem $root -Filter '*.xmp').Name -join ',')
$xmp = Get-ChildItem $root -Filter '*.xmp' | Select-Object -First 1
Check 'the sidecar says rejected (-1)' ($xmp -and (Select-String -Path $xmp.FullName -Pattern 'xmp:Rating="-1"' -Quiet)) ($(if ($xmp) { Get-Content $xmp.FullName -Raw } else { '' }))
Inject 0x5A 1 1800
$back = Wait-Until { $x = Get-ChildItem $root -Filter '*.xmp' | Select-Object -First 1; if ($x -and -not (Select-String -Path $x.FullName -Pattern 'xmp:Rating="-1"' -Quiet)) { 1 } } 8000
Check 'Ctrl+Z takes the reject marks back' ($back -ne $null)

$gp.Kill(); Start-Sleep -Milliseconds 400
Stop-Started
Write-Host "pass=$script:pass fail=$script:fail"
if ($script:fail) { exit 1 }

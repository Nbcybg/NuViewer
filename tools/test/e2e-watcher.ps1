# NuGallery auto refresh (folder watcher): files changed outside the gallery by another program appear by
# themselves, a burst is a few refreshes (not one per file), and the switch in the settings turns it off.
# Windowed, with its own scratch settings / state / thumbnail cache; window messages in, window titles and
# files out (never the real mouse or keyboard). Needs nugallery.exe (and nuviewer.exe next to it):
#   tools\test\e2e-watcher.ps1  [-Dir <that folder>] [-Burst <files>]
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }),
    [int]$Burst = 400
)
. (Join-Path $PSScriptRoot 'lib.ps1')

$g = Join-Path $Dir 'nugallery.exe'
$root = Join-Path $env:TEMP 'nug_watch'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory $root | Out-Null
1..4 | ForEach-Object { Make-Picture (Join-Path $root ("pic{0}.png" -f $_)) (180 + $_ * 10) 150 40 }
$st = Join-Path $env:TEMP 'nug_watch_state'
if (Test-Path $st) { Remove-Item $st -Recurse -Force }
New-Item -ItemType Directory $st | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'

function Start-Gallery {
    $script:gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
    $script:win = Wait-Until { $script:gp.Refresh(); if ($script:gp.MainWindowHandle -ne 0 -and $script:gp.MainWindowTitle -like '*NuGallery*') { $script:gp.MainWindowHandle } } 15000
    Start-Sleep -Milliseconds 1200
}
function GT { $script:gp.Refresh(); $script:gp.MainWindowTitle }
function Items { if ((GT) -match '. (\d+) items?') { [int]$Matches[1] } else { -1 } }
# The test line in the title: WATCH[state events=.. own=.. refreshes=.. overflow=..]
function Watch {
    if ((GT) -match 'WATCH\[(\w+) events=(\d+) own=(\d+) refreshes=(\d+) overflow=(\d+)\]') {
        @{ state = $Matches[1]; events = [int]$Matches[2]; own = [int]$Matches[3]; refreshes = [int]$Matches[4]; overflow = [int]$Matches[5] }
    } else { @{ state = '?'; events = -1; own = -1; refreshes = -1; overflow = -1 } }
}
function Inject([int]$vk, [int]$mods = 0, [int]$wait = 400) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][In]::PostMessage($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 20 }; Start-Sleep -Milliseconds 200 }
function Search([string]$text) { Inject 0x46 1; Typed $text }
function Stop-Gallery { if ($script:gp -and -not $script:gp.HasExited) { $script:gp.Kill(); [void]$script:gp.WaitForExit(3000) } }

Start-Gallery
Check 'the folder opens with 4 items' ((Items) -eq 4) (GT)
Check 'the watcher runs for the folder' ((Watch).state -eq 'on') (GT)

# --- a file made by another program appears by itself (no F5)
Make-Picture (Join-Path $root 'pic5.png') 240 150 40
Check 'an added file appears by itself' ($null -ne (Wait-Until { (Items) -eq 5 } 8000)) (GT)

# --- a rename outside: the list is read again and has the new name (the old one is gone)
Rename-Item (Join-Path $root 'pic5.png') 'renamed.png'
$seen = Wait-Until { (GT) -match 'refreshes=(\d+)' -and [int]$Matches[1] -ge 2 } 8000
Check 'a rename triggers a refresh' ($null -ne $seen) (GT)
Search 'renamed'
Check 'the new name is in the list (the old one is not)' ((Items) -eq 1) (GT)
Key 0x1B 400

# --- a delete outside
Remove-Item (Join-Path $root 'renamed.png')
Check 'a deleted file disappears by itself' ($null -ne (Wait-Until { (Items) -eq 4 } 8000)) (GT)

# --- a rating writes its .xmp itself: the watcher reports it, but it is not an outside change to rescan for
Click 100 100
$own0 = (Watch).own; $r0 = (Watch).refreshes
Inject 0x35 2 800   # Shift+5
Start-Sleep -Milliseconds 1000
Check 'our own .xmp write does not refresh the folder' ((Watch).refreshes -eq $r0) (GT)
Check 'and the watcher did report it (it was filtered, not missed)' ((Watch).own -gt $own0) (GT)

# --- a case-only rename (NTFS keeps the file; Explorer shows the new case)
$caseBefore = (Watch).refreshes
[IO.File]::Move((Join-Path $root 'pic1.png'), (Join-Path $root 'PIC1.png'))
$caseSeen = Wait-Until { (Watch).refreshes -gt $caseBefore } 8000
Check 'a case-only rename is noticed and does not lose the file' ($null -ne $caseSeen -and (Items) -eq 4) (GT)

# --- a file still being copied: the gallery may read it while it is half-written, but it settles once the copy ends
$bytes = [IO.File]::ReadAllBytes((Join-Path $root 'pic2.png'))
$dst = Join-Path $root 'partial.png'
$fs = [IO.File]::Create($dst)
$half = [int]($bytes.Length / 2)
$fs.Write($bytes, 0, $half); $fs.Flush()
Start-Sleep -Milliseconds 900   # longer than the debounce: a refresh may happen on the half file
$fs.Write($bytes, $half, $bytes.Length - $half); $fs.Close()
Check 'the partial copy is complete on disk' ((Get-Item $dst).Length -eq $bytes.Length)
Start-Sleep -Milliseconds 1200   # let the last write event's debounce fire first
$settled = (Watch).refreshes
Start-Sleep -Milliseconds 1200
Check 'nothing keeps refreshing after the copy ends' ((Watch).refreshes -eq $settled) "refreshes=$((Watch).refreshes) settled=$settled"
Check 'the copied file is listed once' ((Items) -eq 5) (GT)

# --- a burst of files: bounded queue + debounce = a few refreshes, not one per file
$before = Items
$r0 = (Watch).refreshes
$o0 = (Watch).overflow
$png = [IO.File]::ReadAllBytes((Join-Path $root 'pic2.png'))
$t0 = Get-Date
for ($i = 0; $i -lt $Burst; $i++) { [IO.File]::WriteAllBytes((Join-Path $root ("burst{0:00000}.png" -f $i)), $png) }
$made = ((Get-Date) - $t0).TotalSeconds
$t1 = Get-Date
$ok = $null -ne (Wait-Until { (Items) -eq ($before + $Burst) } 180000)
$settle = ((Get-Date) - $t1).TotalSeconds
$w = Watch
Check "a burst of $Burst files ends in at most 5 refreshes" ($ok -and (($w.refreshes - $r0) -le 5)) "items=$(Items)/$($before + $Burst) refreshes=$($w.refreshes - $r0) overflow=$($w.overflow - $o0) written in $([math]::Round($made, 2)) s"
Write-Host "  burst: $Burst files written in $([math]::Round($made, 2)) s; gallery updated $([math]::Round($settle, 2)) s after the last write; refreshes=$($w.refreshes - $r0), events=$($w.events), queue overflows=$($w.overflow - $o0)"

# --- the folder is deleted while it is open: the gallery goes up to its parent and stays alive
$sub = Join-Path $root 'sub'
New-Item -ItemType Directory $sub | Out-Null
Inject 0x4C 1
Typed $sub
Inject 0x0D 0 1800
Check 'the subfolder is open' ((GT) -like '*sub*') (GT)
Remove-Item $sub -Recurse -Force -ErrorAction SilentlyContinue
$up = Wait-Until { (GT) -notlike '*sub*' } 10000
Check 'a folder deleted while open: the gallery goes up to the parent' ($null -ne $up) (GT)
Check 'and it is still running' (-not $gp.HasExited)

# --- the switch: watch_folder = false means F5 only
Stop-Gallery
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`nwatch_folder=0`r`n" -Encoding ASCII
Start-Gallery
Check 'the setting turns the watcher off' ((Watch).state -eq 'off') (GT)
$n0 = Items
Make-Picture (Join-Path $root 'nobody-watches.png') 200 150 40
Start-Sleep -Milliseconds 1500
Check 'nothing appears while watching is off' ((Items) -eq $n0) (GT)
Inject 0x74 0 1500   # F5
Check 'F5 still reads the folder' ((Items) -eq ($n0 + 1)) (GT)

Stop-Gallery
Stop-Started
Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "pass=$script:pass fail=$script:fail"
if ($script:fail) { exit 1 }

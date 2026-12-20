# Quick upscale from the right-click menus, and NuTasks (nuviewer.exe --tasks) that does the work in the background:
# the result files, the originals left alone, a broken file that doesn't stop the batch, work that goes on after the
# gallery is closed, a killed NuTasks that resumes, Pause / Cancel selected in its window, and its leaving by itself.
# Window messages only (no real mouse or keyboard); own settings, own queue, nothing of yours is touched.
param(
    [string]$Bin = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }),
    [string]$Work = (Join-Path $env:TEMP "nv_e2e_upscale_$PID")
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -Name Win -Namespace Up -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool IsWindow(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool EnumWindows(EP cb, System.IntPtr l);
[DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] public static extern int GetClassName(System.IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
public delegate bool EP(System.IntPtr h, System.IntPtr l);
// The visible menu windows of a process (the open popup and its open submenus).
public static System.Collections.Generic.List<System.IntPtr> Menus(uint pid) {
    var r = new System.Collections.Generic.List<System.IntPtr>();
    EnumWindows((h, l) => {
        uint p; GetWindowThreadProcessId(h, out p);
        if (p == pid && IsWindowVisible(h)) { var s = new System.Text.StringBuilder(64); GetClassName(h, s, 64); if (s.ToString() == "#32768") r.Add(h); }
        return true;
    }, System.IntPtr.Zero);
    return r;
}
'@
$Bin = (Resolve-Path $Bin).Path
Write-Host "programs: $Bin"

New-Item -ItemType Directory -Force $Work | Out-Null
$saved = @{}
foreach ($n in 'NUVIEWER_SETTINGS', 'NUGALLERY_STATE', 'NUVIEWER_TASKS_DIR', 'NUTASKS_TEST', 'NUTASKS_IDLE_SECS', 'NUVIEWER_NO_PREWARM', 'LOCALAPPDATA', 'NUVIEWER_REAL_LOCALAPPDATA') { $saved[$n] = [Environment]::GetEnvironmentVariable($n) }
$env:NUVIEWER_REAL_LOCALAPPDATA = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path $Work 'local'
$env:NUVIEWER_SETTINGS = Join-Path $Work 'settings.ini'
$env:NUGALLERY_STATE = Join-Path $Work 'gallery.ini'
$env:NUVIEWER_TASKS_DIR = Join-Path $Work 'tasks'
$env:NUTASKS_TEST = '1'
$env:NUTASKS_IDLE_SECS = '4'
$env:NUVIEWER_NO_PREWARM = '1'
# language = en: the menu labels the test looks for are English, whatever the display language of this PC is.
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen = 0`nfit_enlarge = 0`nupscale_factor = 3`nupscale_algo = nearest`nlanguage = en" -Encoding ASCII

$started = New-Object System.Collections.ArrayList
function Run([string]$exe, [string[]]$argv) { $p = Start-Process (Join-Path $Bin $exe) -ArgumentList $argv -PassThru; [void]$started.Add($p); $p }
function Main-Window($p) { Wait-Until { $p.Refresh(); if ($p.MainWindowHandle -ne 0) { $p.MainWindowHandle } } 12000 }
# The NuTasks processes of this run: those started with --tasks from the tested folder.
function Tasks-Processes { @(Get-CimInstance Win32_Process -Filter "Name='nuviewer.exe'" | Where-Object { $_.CommandLine -like '*--tasks*' -and $_.ExecutablePath -eq (Join-Path $Bin 'nuviewer.exe') }) }
function Queue-Text { $f = Join-Path $env:NUVIEWER_TASKS_DIR 'queue.txt'; if (Test-Path $f) { Get-Content $f -Raw -Encoding UTF8 } else { '' } }
function Size-Of([string]$f) { $i = [System.Drawing.Image]::FromFile($f); $s = "$($i.Width)x$($i.Height)"; $i.Dispose(); $s }

# --- menus ---
function Menu-Window { Wait-Until { $m = [In]::FindWindow('#32768', [NullString]::Value); if ($m -ne [IntPtr]::Zero -and [Up.Win]::IsWindowVisible($m)) { $m } } 5000 }
function Menu-Lines($menuWindow) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $n = [In]::GetMenuItemCount($h)
    for ($i = 0; $i -lt $n; $i++) { [In]::MenuText($h, $i) }
}
# Send a key straight to the menu window: its own window procedure handles it at once. A key posted to the
# owner window is only sometimes picked up by the menu's message loop (measured: 3 of 6 runs).
function Menu-Key($menuWindow, [int]$vk, [int]$wait = 60) { [void][In]::SendMessage($menuWindow, 0x0100, [IntPtr]$vk, [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
# Choose the line that starts with $text in the open menu: the arrow keys go over every line but the separators.
# With -Sub the line is a submenu: Right opens it (nothing in it is selected yet), then Down + Enter take its first item.
function Menu-Choose($target, $menuWindow, [string]$text, [switch]$Sub) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $n = [In]::GetMenuItemCount($h)
    $steps = 0
    for ($i = 0; $i -lt $n; $i++) {
        $l = [In]::MenuText($h, $i)
        if ($l -eq '') { continue }
        $steps++
        if ($l -like "$text*") { break }
    }
    1..$steps | ForEach-Object { Menu-Key $menuWindow 0x28 }
    if ($Sub) {
        Menu-Key $menuWindow 0x27 400
        $subMenu = [Up.Win]::Menus([In]::PidOf($target)) | Where-Object { $_ -ne $menuWindow } | Select-Object -First 1
        if ($subMenu) { Menu-Key $subMenu 0x28 100; Menu-Key $subMenu 0x0D } else { Menu-Key $menuWindow 0x1B }
    } else {
        Menu-Key $menuWindow 0x0D
    }
}
# The lines of the submenu at $pos of an open popup menu (empty if that line has none).
function Menu-SubLines($menuWindow, [int]$pos) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $sub = [In]::GetSubMenu($h, $pos)
    if ($sub -eq [IntPtr]::Zero) { return @() }
    $n = [In]::GetMenuItemCount($sub)
    return @(0..($n - 1) | ForEach-Object { [In]::MenuText($sub, $_) })
}
function Close-Menu($target) { [void][In]::PostMessage($target, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero); Start-Sleep -Milliseconds 300 }

try {
    # ---------------------------------------------------------------- 1. NuGallery, several pictures, one of them broken
    $pics = Join-Path $Work 'pics'; New-Item -ItemType Directory -Force $pics | Out-Null
    Make-Picture (Join-Path $pics 'a.png') 400 300 60
    Make-Picture (Join-Path $pics 'b.png') 320 200 40 ([System.Drawing.Color]::FromArgb(20, 60, 200))
    Set-Content (Join-Path $pics 'c.png') 'this is not a picture' -Encoding ASCII
    $hashes = Get-ChildItem $pics | ForEach-Object { "$($_.Name)=$((Get-FileHash $_.FullName).Hash)" }

    $g = Run 'nugallery.exe' @("`"$pics`"", '--new-window', '--windowed')
    $gw = Main-Window $g
    $script:viewer = $g; $script:win = $gw
    Start-Sleep -Milliseconds 1500
    Click 175 180
    # The tiles are a grid whose columns move with the window size and the thumbnail size, so fixed points for the
    # second and third tile go stale (x=639 falls in the empty 4th column at 1264 px and 176 px cells).
    # Ctrl+A (the gallery's select all) is sent as the test key message, the same one e2e-fixes.ps1 uses.
    [void][In]::PostMessage($gw, 0x8001, [IntPtr](0x41 -bor (1 -shl 16)), [IntPtr]::Zero)
    Start-Sleep -Milliseconds 300
    Check 'three pictures are selected' ((Title) -like '*3 selected*') (Title)
    [void][In]::PostMessage($gw, 0x0205, [IntPtr]::Zero, (Pack 175 180))
    $menu = Menu-Window
    $lines = @(Menu-Lines $menu)
    # "Quick upscale" and "Upscale model" live in the "Upscale" submenu since the gallery menu was grouped.
    $up = [Array]::IndexOf($lines, ($lines | Where-Object { $_ -like 'Upscale*' } | Select-Object -First 1))
    $subLines = if ($up -ge 0) { @(Menu-SubLines $menu $up) } else { @() }
    Check 'the gallery menu has "Quick upscale (3x Nearest)"' ([bool]($subLines -like "Quick upscale (3$([char]0x00D7) Nearest)*")) ("Upscale: " + ($subLines -join ' | '))
    Menu-Choose $gw $menu 'Upscale' -Sub
    $ax = Join-Path $pics 'a_x3.png'; $bx = Join-Path $pics 'b_x3.png'
    $null = Wait-Until { (Queue-Text) -match "item`tfail" -and (Test-Path $ax) -and (Test-Path $bx) } 30000
    Check 'a_x3.png is three times as large' ((Test-Path $ax) -and (Size-Of $ax) -eq '1200x900')
    Check 'b_x3.png is three times as large (the broken file did not stop the batch)' ((Test-Path $bx) -and (Size-Of $bx) -eq '960x600')
    Check 'the broken file is listed as failed' ((Queue-Text) -match "item`tfail`t[^`t]*c\.png`t\S") (Queue-Text)
    $now = Get-ChildItem $pics | Where-Object { $_.Name -in 'a.png', 'b.png', 'c.png' } | ForEach-Object { "$($_.Name)=$((Get-FileHash $_.FullName).Hash)" }
    Check 'the originals are untouched' (($now -join ';') -eq ($hashes -join ';'))
    $seen = Wait-Until { if ((Title) -like '*5 items*') { $true } } 10000
    Check 'the gallery shows the new pictures without F5' ([bool]$seen) (Title)
    $g.Kill(); [void]$g.WaitForExit(3000)
    Start-Sleep -Seconds 6
    $n = @(Tasks-Processes).Count   # @() here: Windows PowerShell 5.1 gives a single process object no Count
    Check 'with a failure nobody has seen, NuTasks stays although the idle time is over' ($n -eq 1) "processes=$n"

    # ---------------------------------------------------------------- 2. its window; then it leaves by itself
    $null = Run 'nuviewer.exe' @('--tasks', '--show')
    $form = Wait-Until { $h = [In]::FindWindow('NuViewerForm', 'NuTasks'); if ($h -ne [IntPtr]::Zero) { $h } } 8000
    Check '--show opens the window of the NuTasks that is running' ([bool]$form)
    Check 'a second start does not make a second NuTasks' ($null -ne (Wait-Until { if (@(Tasks-Processes).Count -eq 1) { $true } } 4000))
    if ($form) {
        Start-Sleep -Milliseconds 900
        $kids = [In]::Children($form)
        $head = ($kids | Where-Object Id -eq 101).Text
        Check 'the window says how it ended' ($head -like 'Finished*2 done, 1 failed*') $head
        $list = ($kids | Where-Object Id -eq 104).H
        $rows = 0..2 | ForEach-Object { [In]::ListText($list, $_) }
        Check 'every picture has a line, the failed one with its reason' ((@($rows -like '*done*').Count -eq 2) -and (@($rows -like 'c.png*FAILED: ?*').Count -eq 1)) ($rows -join ' | ')
        $script:win = $form; $shot = Grab; $shot.Save((Join-Path $Work 'window-finished.png')); $shot.Dispose()
        [void][In]::PostMessage($form, 0x0111, [IntPtr]2, [IntPtr]::Zero)   # Hide
    } else { Check 'the window says how it ended' $false 'did not run: $form' }
    $gone = Wait-Until { if (@(Tasks-Processes).Count -eq 0) { $true } } 15000
    Check 'once looked at and idle, NuTasks leaves by itself' ([bool]$gone)

    # ---------------------------------------------------------------- 3. work goes on without the asking program; a killed NuTasks resumes
    $big = Join-Path $Work 'big'; New-Item -ItemType Directory -Force $big | Out-Null
    Make-Picture (Join-Path $big 'seed.png') 2400 1600 400
    1..8 | ForEach-Object { Copy-Item (Join-Path $big 'seed.png') (Join-Path $big "p$_.png") }
    $inbox = Join-Path $env:NUVIEWER_TASKS_DIR 'inbox'; New-Item -ItemType Directory -Force $inbox | Out-Null
    $request = "upscale`t3`tlanczos`n" + ((1..8 | ForEach-Object { Join-Path $big "p$_.png" }) -join "`n")
    [IO.File]::WriteAllText((Join-Path $inbox '1.job'), $request, (New-Object Text.UTF8Encoding $false))
    $null = Run 'nuviewer.exe' @('--tasks')
    $null = Wait-Until { if (Test-Path (Join-Path $big 'p1_x3.png')) { $true } } 40000
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    Start-Sleep -Milliseconds 600
    $madeAtKill = @(Get-ChildItem $big -Filter '*_x3.png').Count
    Check "killed in the middle ($madeAtKill of 8 made): the queue on disk still lists the rest" (($madeAtKill -ge 1) -and ($madeAtKill -lt 8) -and ((Queue-Text) -match "item`t(wait|run)")) (Queue-Text)
    Check 'no half-written file is left' (@(Get-ChildItem $big | Where-Object { $_.Name -notmatch '^(seed|p\d)(_x3)?\.png$' }).Count -eq 0) ((Get-ChildItem $big).Name -join ' ')

    # ---------------------------------------------------------------- 4. Pause, Cancel selected, Resume in the window
    Stop-Started -Folder $Bin   # the killed NuTasks of part 3 must really be gone, or part 4 would find it instead of a fresh one
    $null = Run 'nuviewer.exe' @('--tasks', '--show')
    $form = Wait-Until { $h = [In]::FindWindow('NuViewerForm', 'NuTasks'); if ($h -ne [IntPtr]::Zero) { $h } } 8000
    Check 'started again, it takes the work up where it was' ([bool]$form)
    Start-Sleep -Milliseconds 500
    $script:win = $form; $shot = Grab; $shot.Save((Join-Path $Work 'window-working.png')); $shot.Dispose()
    [void][In]::PostMessage($form, 0x0111, [IntPtr]108, [IntPtr]::Zero)   # Pause
    Start-Sleep -Seconds 1
    $kids = [In]::Children($form)
    $list = ($kids | Where-Object Id -eq 104).H
    # The line of p8.png (still waiting). It is looked for by name: the earlier batch with its failure is still listed above.
    $count = [int][In]::SendMessage($list, 0x018B, [IntPtr]::Zero, [IntPtr]::Zero)   # LB_GETCOUNT
    $at = @(0..($count - 1) | Where-Object { [In]::ListText($list, $_) -like 'p8.png*' })[0]
    [void][In]::SendMessage($list, 0x0186, [IntPtr]$at, [IntPtr]::Zero)   # LB_SETCURSEL
    [void][In]::PostMessage($form, 0x0111, [IntPtr]106, [IntPtr]::Zero)  # Cancel selected
    $null = Wait-Until { if ((Queue-Text) -notmatch "item`trun") { $true } } 40000
    $a = @(Get-ChildItem $big -Filter '*_x3.png').Count; Start-Sleep -Seconds 4; $b = @(Get-ChildItem $big -Filter '*_x3.png').Count
    Check "paused: the picture in hand is finished, no new one is started ($a, then $b)" ($a -eq $b -and $b -lt 7)
    $head = ([In]::Children($form) | Where-Object Id -eq 101).Text
    Check 'the window says it is paused' ($head -like 'Paused*') $head
    Check 'the selected picture is cancelled' ((Queue-Text) -match "item`tcancel`t[^`t]*p8\.png") (Queue-Text)
    [void][In]::PostMessage($form, 0x0111, [IntPtr]108, [IntPtr]::Zero)   # Resume
    [void][In]::PostMessage($form, 0x0111, [IntPtr]2, [IntPtr]::Zero)     # Hide: it works without the window
    $done = Wait-Until { if (@(Get-ChildItem $big -Filter '*_x3.png').Count -ge 7 -and (Queue-Text) -notmatch "item`t(wait|run)") { $true } } 90000
    Check 'resumed: the other seven are made, the cancelled one is not' ([bool]$done -and -not (Test-Path (Join-Path $big 'p8_x3.png')))
    Check 'each result has the full size' ((Size-Of (Join-Path $big 'p7_x3.png')) -eq '7200x4800')
    Check 'then it leaves by itself' ([bool](Wait-Until { if (@(Tasks-Processes).Count -eq 0) { $true } } 15000))

    # ---------------------------------------------------------------- 5. the menus of NuViewer and NuEditor
    foreach ($app in 'nuviewer.exe', 'nueditor.exe') {
        $dir = Join-Path $Work ([IO.Path]::GetFileNameWithoutExtension($app)); New-Item -ItemType Directory -Force $dir | Out-Null
        $one = Join-Path $dir 'one.png'; Make-Picture $one 300 200 50
        $p = Run $app @("`"$one`"", '--new-window', '--windowed')
        $w = Main-Window $p
        Start-Sleep -Milliseconds 2000
        [void][In]::PostMessage($w, 0x0205, [IntPtr]::Zero, (Pack 400 300))
        $menu = Menu-Window
        $lines = @(Menu-Lines $menu)
        Check "$app : the right-click menu has Quick upscale" ([bool]($lines -like 'Quick upscale (3*Nearest)*')) ($lines -join ' | ')
        Menu-Choose $w $menu 'Quick upscale'
        $made = Join-Path $dir 'one_x3.png'
        $null = Wait-Until { if (Test-Path $made) { $true } } 20000
        Check "$app : choosing it makes one_x3.png" ((Test-Path $made) -and (Size-Of $made) -eq '900x600')
        if (-not $p.HasExited) { $p.Kill(); [void]$p.WaitForExit(3000) }
    }
}
finally {
    foreach ($p in $started) { if (-not $p.HasExited) { try { $p.Kill() } catch {} } }
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Stop-Started -Folder $Bin
    foreach ($n in $saved.Keys) { [Environment]::SetEnvironmentVariable($n, $saved[$n]) }
}
Write-Host ""
Write-Host "passed $script:pass, failed $script:fail   (files: $Work)"
if ($script:fail -gt 0) { exit 1 }

# Upscale by model, with the real AI engine and models (the "upscale" folder next to the tested programs): the right-click
# menus, the window (preview of a part, stop, close in the middle), a batch through NuTasks, the engine never being left
# behind, and what is said when there is no engine. Needs a graphics card with Vulkan.
# Window messages only (no real mouse or keyboard); own settings, own queue, nothing of yours is touched.
param(
    [string]$Bin = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }),
    [string]$Work = (Join-Path $env:TEMP "nv_e2e_upscale_model_$PID")
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
namespace Um {
    public static class Win {
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
        [DllImport("user32.dll")] public static extern bool EnumWindows(EP cb, IntPtr l);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
        [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
        [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr m, uint id, uint flags);
        public delegate bool EP(IntPtr h, IntPtr l);
        // The visible menu windows of a process (the open popup and its open submenus).
        public static List<IntPtr> Menus(uint pid) {
            var r = new List<IntPtr>();
            EnumWindows((h, l) => {
                uint p; GetWindowThreadProcessId(h, out p);
                if (p == pid && IsWindowVisible(h)) { var s = new StringBuilder(64); GetClassName(h, s, 64); if (s.ToString() == "#32768") r.Add(h); }
                return true;
            }, IntPtr.Zero);
            return r;
        }
    }
}
'@
$Bin = (Resolve-Path $Bin).Path
if (-not (Test-Path (Join-Path $Bin 'upscale\realesrgan-ncnn-vulkan.exe'))) { Write-Host "SKIP: no engine in $Bin\upscale"; exit 0 }
Write-Host "programs: $Bin"

New-Item -ItemType Directory -Force $Work | Out-Null
$names = 'NUVIEWER_SETTINGS', 'NUGALLERY_STATE', 'NUVIEWER_TASKS_DIR', 'NUTASKS_TEST', 'NUTASKS_IDLE_SECS', 'NUVIEWER_NO_PREWARM', 'NUVIEWER_UPSCALE_DIR', 'LOCALAPPDATA', 'NUVIEWER_REAL_LOCALAPPDATA'
$saved = @{}; foreach ($n in $names) { $saved[$n] = [Environment]::GetEnvironmentVariable($n) }
$env:NUVIEWER_REAL_LOCALAPPDATA = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path $Work 'local'
$env:NUVIEWER_SETTINGS = Join-Path $Work 'settings.ini'
$env:NUGALLERY_STATE = Join-Path $Work 'gallery.ini'
$env:NUVIEWER_TASKS_DIR = Join-Path $Work 'tasks'
$env:NUTASKS_TEST = '1'
$env:NUTASKS_IDLE_SECS = '4'
$env:NUVIEWER_NO_PREWARM = '1'
Remove-Item Env:NUVIEWER_UPSCALE_DIR -ErrorAction SilentlyContinue
# language = en: the menu labels the test looks for are English, whatever the display language of this PC is.
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen = 0`nfit_enlarge = 0`nlanguage = en" -Encoding ASCII

$title = "NuViewer $([char]0x2014) Upscale by model"
$started = New-Object System.Collections.ArrayList
function Run([string]$exe, [string[]]$argv) { $p = Start-Process (Join-Path $Bin $exe) -ArgumentList $argv -PassThru; [void]$started.Add($p); $p }
function Main-Window($p) { Wait-Until { $p.Refresh(); if ($p.MainWindowHandle -ne 0) { $p.MainWindowHandle } } 12000 }
function Ours([string]$name, [string]$argument) { @(Get-CimInstance Win32_Process -Filter "Name='$name'" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($Bin, [StringComparison]::OrdinalIgnoreCase) -and $_.CommandLine -like "*$argument*" }) }
function Engines { @(Ours 'realesrgan-ncnn-vulkan.exe' '') }
function Tasks-Processes { @(Ours 'nuviewer.exe' '--tasks') }
function Window-Processes { @(Ours 'nuviewer.exe' '--upscale-window') }
function Queue-Text { $f = Join-Path $env:NUVIEWER_TASKS_DIR 'queue.txt'; if (Test-Path $f) { Get-Content $f -Raw -Encoding UTF8 } else { '' } }
function Size-Of([string]$f) { $i = [System.Drawing.Image]::FromFile($f); $s = "$($i.Width)x$($i.Height)"; $i.Dispose(); $s }
# Four quarters in four colours: a result that holds only one quarter of the picture is caught.
$quarter = @(@(200, 40, 40), @(40, 180, 60), @(40, 70, 200), @(210, 190, 50))
function Make-Quarters([string]$path, [int]$w, [int]$h) {
    $b = New-Object Drawing.Bitmap $w, $h; $g = [Drawing.Graphics]::FromImage($b)
    0..3 | ForEach-Object { $c = $quarter[$_]; $g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb($c[0], $c[1], $c[2]))), [int](($_ % 2) * $w / 2), [int]([math]::Floor($_ / 2) * $h / 2), [int]($w / 2), [int]($h / 2)) }
    $g.Dispose(); $b.Save($path, [Drawing.Imaging.ImageFormat]::Png); $b.Dispose()
}
function Quarters-Whole([string]$path) {
    # A missing result is a failed check, not an exception that ends the script.
    if (-not (Test-Path $path)) { return $false }
    $b = [Drawing.Bitmap]::FromFile($path); $ok = $true
    0..3 | ForEach-Object { $p = $b.GetPixel([int]($b.Width * (1 + 2 * ($_ % 2)) / 4), [int]($b.Height * (1 + 2 * [math]::Floor($_ / 2)) / 4)); $c = $quarter[$_]; if ([math]::Abs($p.R - $c[0]) -gt 45 -or [math]::Abs($p.G - $c[1]) -gt 45 -or [math]::Abs($p.B - $c[2]) -gt 45) { $ok = $false } }
    $b.Dispose(); $ok
}

# --- menus ---
function Menu-Window { Wait-Until { $m = [In]::FindWindow('#32768', [NullString]::Value); if ($m -ne [IntPtr]::Zero -and [Um.Win]::IsWindowVisible($m)) { $m } } 5000 }
function Menu-Lines($menuWindow) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $n = [In]::GetMenuItemCount($h)
    for ($i = 0; $i -lt $n; $i++) { [In]::MenuText($h, $i) }
}
# The lines of the submenu at $pos of an open popup menu (empty if that line has none).
function Menu-SubLines($menuWindow, [int]$pos) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $sub = [In]::GetSubMenu($h, $pos)
    if ($sub -eq [IntPtr]::Zero) { return @() }
    $n = [In]::GetMenuItemCount($sub)
    return @(0..($n - 1) | ForEach-Object { [In]::MenuText($sub, $_) })
}
# Send a key straight to the menu window: its own window procedure handles it at once. A key posted to the
# owner window is only sometimes picked up by the menu's message loop (measured: 3 of 6 runs).
function Menu-Key($menuWindow, [int]$vk, [int]$wait = 60) { [void][In]::SendMessage($menuWindow, 0x0100, [IntPtr]$vk, [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
# The position of the highlighted line of an open menu (-1 if none).
function Menu-Hilite($menuWindow) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $n = [In]::GetMenuItemCount($h)
    for ($i = 0; $i -lt $n; $i++) { if ([Um.Win]::GetMenuState($h, [uint32]$i, 0x400) -band 0x80) { return $i } }   # MF_BYPOSITION, MF_HILITE
    return -1
}
# Down until line $pos is highlighted. A menu that opens under the mouse already has a line highlighted, so
# "nothing is selected at first, press Down $pos times" is not reliable (measured: it chose the wrong line).
function Menu-Highlight($menuWindow, [int]$pos, [int]$n) {
    for ($k = 0; $k -le $n; $k++) {
        if ((Menu-Hilite $menuWindow) -eq $pos) { return $true }
        Menu-Key $menuWindow 0x28 50
    }
    return $false
}
# Choose the line that starts with $text in the open menu: the arrow keys go over every line but the separators.
# With -Sub the line is a submenu: Right opens it, then the $Item-th line of the submenu is chosen.
function Menu-Choose($target, $menuWindow, [string]$text, [switch]$Sub, [int]$Item = 1) {
    $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)   # MN_GETHMENU
    $n = [In]::GetMenuItemCount($h)
    $pos = -1
    for ($i = 0; $i -lt $n; $i++) { if ([In]::MenuText($h, $i) -like "$text*") { $pos = $i; break } }
    if ($pos -lt 0 -or -not (Menu-Highlight $menuWindow $pos $n)) { Menu-Key $menuWindow 0x1B; return }
    if ($Sub) {
        Menu-Key $menuWindow 0x27 300
        # The submenu window appears a little after Right; under load 400 ms was not always enough (measured 1 of 6).
        $subMenu = Wait-Until { $s = [Um.Win]::Menus([In]::PidOf($target)) | Where-Object { $_ -ne $menuWindow } | Select-Object -First 1; if ($s) { $s } } 5000
        if ($subMenu) {
            $sh = [In]::SendMessage($subMenu, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero)
            $sn = [In]::GetMenuItemCount($sh)
            $shown = @(0..($sn - 1) | Where-Object { [In]::MenuText($sh, $_) -ne '' })
            if ($Item -ge 1 -and $Item -le $shown.Count -and (Menu-Highlight $subMenu $shown[$Item - 1] $sn)) { Menu-Key $subMenu 0x0D } else { Menu-Key $subMenu 0x1B }
        } else { Menu-Key $menuWindow 0x1B }
    } else {
        Menu-Key $menuWindow 0x0D
    }
}

# --- the Upscale by model window ---
function Model-Window([int]$ms = 30000) { Wait-Until { $h = [In]::FindWindow('NuViewerForm', $title); if ($h -ne [IntPtr]::Zero) { $h } } $ms }
function Kid($form, [int]$id) { [In]::Children($form) | Where-Object Id -eq $id | Select-Object -First 1 }
function Words($form, [int]$id) { (Kid $form $id).Text }
function Enabled($form, [int]$id) { [Um.Win]::IsWindowEnabled((Kid $form $id).H) }
function Push($form, [int]$id) { [void][In]::PostMessage($form, 0x0111, [IntPtr]$id, [IntPtr]::Zero) }
function Pick($form, [int]$id, [int]$index) { [void][In]::SendMessage((Kid $form $id).H, 0x014E, [IntPtr]$index, [IntPtr]::Zero); Start-Sleep -Milliseconds 400 }
function Type-In($form, [int]$id, [string]$text) { [void][In]::SendMessage((Kid $form $id).H, 0x000C, [IntPtr]::Zero, $text); Start-Sleep -Milliseconds 400 }
function Wait-Status($form, [string]$like, [int]$ms = 90000) { Wait-Until { $t = Words $form 102; if ($t -like $like) { $t } } $ms }
function Shot($form, [string]$name) { $script:win = $form; $s = Grab; $s.Save((Join-Path $Work "$name.png")); $s.Dispose() }
$ID_STATUS = 102; $ID_STOP = 104; $ID_FILE = 105; $ID_MODEL = 107; $ID_ABOUT = 108; $ID_KIND = 109; $ID_VALUE = 110; $ID_RESULT = 111; $ID_PREVIEW = 114; $ID_GO = 115

try {
    # ---------------------------------------------------------------- 1. from NuGallery: the window for two pictures
    $pics = Join-Path $Work 'pics'; New-Item -ItemType Directory -Force $pics | Out-Null
    Make-Quarters (Join-Path $pics 'a.png') 320 240
    Make-Quarters (Join-Path $pics 'b.png') 200 160
    $g = Run 'nugallery.exe' @("`"$pics`"", '--new-window', '--windowed')
    $gw = Main-Window $g; $script:viewer = $g; $script:win = $gw
    # The tiles must be laid out before a click can pick one: while the folder is being read the title says
    # "opening..." and a click lands on nothing, so the right-click after it opens no menu at all (measured once).
    $null = Wait-Until { if ($null -ne $gw -and (Title) -like '*items*' -and (Title) -notlike '*opening*') { $true } } 10000
    Start-Sleep -Milliseconds 500
    Click 175 180
    # Both pictures are selected with Ctrl+A (the gallery's select all), sent as the test key message e2e-upscale.ps1
    # uses: a posted Ctrl+click on the second tile did not always add it, so the batch held only one picture.
    [void][In]::PostMessage($gw, 0x8001, [IntPtr](0x41 -bor (1 -shl 16)), [IntPtr]::Zero)
    $two = Wait-Until { if ((Title) -like '*2 selected*') { $true } } 5000
    Check 'both pictures are selected' ([bool]$two) (Title)
    if (-not $two) { Write-Host '  stopping: the gallery never said "2 selected", so the batch would hold only one picture' -ForegroundColor Red; exit 1 }
    [void][In]::PostMessage($gw, 0x0205, [IntPtr]::Zero, (Pack 175 180))
    $menu = Menu-Window; $lines = @(Menu-Lines $menu)
    # "Quick upscale" and "Upscale by model" live in the "Upscale" submenu since the gallery menu was grouped
    # (nugallery/src/menus.rs, Item::sub("Upscale", ...)); "Upscale by model" is its second item.
    $up = [Array]::IndexOf($lines, ($lines | Where-Object { $_ -like 'Upscale*' } | Select-Object -First 1))
    $subLines = if ($up -ge 0) { @(Menu-SubLines $menu $up) } else { @() }
    Check 'the gallery menu has "Upscale by model..."' ([bool]($subLines -like 'Upscale by model*')) ("Upscale: " + ($subLines -join ' | '))
    Menu-Choose $gw $menu 'Upscale' -Sub -Item 2
    $form = Model-Window
    Check 'it opens the window' ([bool]$form)
    if (-not $form) { Write-Host '  stopping: the "Upscale by model" window did not open (the menu choice did not reach NuGallery)' -ForegroundColor Red; exit 1 }
    $null = Wait-Status $form 'Ready' 15000
    # A text read from another process can come back empty while the window's thread is busy: poll, never read once.
    $go = Wait-Until { $t = Words $form $ID_GO; if ($t -eq 'Upscale 2 pictures') { $t } } 5000
    Check 'for both pictures' ([bool]$go) "$(Words $form $ID_GO)"
    $start = Wait-Until { if (((Words $form $ID_ABOUT) -like 'Anime and line art*') -and ((Words $form $ID_RESULT) -like '320*1280*960 px*runs at 4*')) { $true } } 5000
    Check 'it starts with anime 6B at 4x' ([bool]$start) "$(Words $form $ID_RESULT)"

    # ---------------------------------------------------------------- 2. size choices and previews
    Type-In $form $ID_VALUE '1'
    # The window recomputes on its 100 ms tick, so one read after 400 ms can still be the old state.
    $grey = Wait-Until { if (-not (Enabled $form $ID_PREVIEW)) { $true } } 5000
    Check 'a size that can''t be used greys the Preview button' ([bool]$grey) "$(Words $form $ID_RESULT)"
    Type-In $form $ID_VALUE '2'
    $shrink = Wait-Until { $t = Words $form $ID_RESULT; if ($t -like '*640*480 px*runs at 4*then the filter shrinks*') { $t } } 5000
    Check '2x: the model runs at 4x and the filter shrinks' ([bool]$shrink) "$(Words $form $ID_RESULT)"
    Push $form $ID_PREVIEW
    $said = Wait-Status $form 'Preview *'
    Check 'the preview is made' ($said -like 'Preview made*') $said
    Shot $form 'window-preview'
    Pick $form $ID_MODEL 3
    $earlier = Wait-Until { $t = Words $form $ID_RESULT; if ($t -like '*earlier choices*') { $t } } 5000
    Check 'after another model is chosen the window says the preview is of the earlier choice' ([bool]$earlier) "$(Words $form $ID_RESULT)"
    Push $form $ID_PREVIEW
    # The status still holds the first preview's "Preview made..." until the new run starts: wait for the new run.
    $null = Wait-Status $form 'Running *' 30000
    $said = Wait-Status $form 'Preview made*'
    $fresh = Wait-Until { $t = Words $form $ID_RESULT; if ($t -and $t -notlike '*earlier choices*') { $t } } 5000
    Check 'animevideo v3 previews too' ([bool]$said -and [bool]$fresh) "$said"
    Pick $form $ID_FILE 0
    Check 'no engine process is left after the previews' ($null -ne (Wait-Until { if (@(Engines).Count -eq 0) { $true } } 5000))

    # ---------------------------------------------------------------- 3. send the batch to NuTasks
    Pick $form $ID_MODEL 0
    Push $form $ID_GO
    Check 'the window closes' ($null -ne (Wait-Until { if (@(Window-Processes).Count -eq 0) { $true } } 8000))
    $tw = Wait-Until { $h = [In]::FindWindow('NuViewerForm', 'NuTasks'); if ($h -ne [IntPtr]::Zero) { $h } } 8000
    Check 'NuTasks opens its window for this long work' ([bool]$tw)
    $ax = Join-Path $pics 'a_anime6b_x2.png'; $bx = Join-Path $pics 'b_anime6b_x2.png'
    $null = Wait-Until { if ((Test-Path $ax) -and (Test-Path $bx)) { $true } } 90000
    Check 'both results have twice the size' ((Test-Path $ax) -and (Test-Path $bx) -and (Size-Of $ax) -eq '640x480' -and (Size-Of $bx) -eq '400x320')
    Check 'and hold the whole picture (a 4x model asked for 2x would keep only a quarter)' ((Quarters-Whole $ax) -and (Quarters-Whole $bx))
    Check 'the choice is remembered' ([bool](Select-String -Path $env:NUVIEWER_SETTINGS -Pattern '^upscale_model = anime6b:times:2:lanczos' -Quiet))
    Check 'the gallery shows the new pictures' ($null -ne (Wait-Until { if ((Title) -like '*4 items*') { $true } } 10000)) (Title)
    if ($tw) { [void][In]::PostMessage($tw, 0x0111, [IntPtr]2, [IntPtr]::Zero) }
    $g.Kill(); [void]$g.WaitForExit(3000)
    Check 'NuTasks leaves when it is done' ($null -ne (Wait-Until { if (@(Tasks-Processes).Count -eq 0) { $true } } 20000))

    # ---------------------------------------------------------------- 4. stop and close in the middle of a preview
    $big = Join-Path $Work 'big'; New-Item -ItemType Directory -Force $big | Out-Null
    Make-Quarters (Join-Path $big 'large.png') 1600 1200
    $list = Join-Path $Work 'one.lst'; [IO.File]::WriteAllText($list, (Join-Path $big 'large.png'), (New-Object Text.UTF8Encoding $false))
    $w = Run 'nuviewer.exe' @('--upscale-window', "`"$list`"")
    $form = Model-Window
    if (-not $form) { Write-Host '  stopping: the "Upscale by model" window did not open for the list' -ForegroundColor Red; exit 1 }
    $null = Wait-Status $form 'Ready' 15000
    Pick $form $ID_MODEL 1   # Remacri: the slowest, so there is time to stop it
    Push $form $ID_PREVIEW
    $seen = Wait-Until { if (@(Engines).Count -ge 1) { $true } } 15000
    Push $form $ID_STOP
    Check 'Stop ends the engine' ([bool]$seen -and $null -ne (Wait-Until { if (@(Engines).Count -eq 0) { $true } } 5000))
    Check 'and the window says so' ($null -ne (Wait-Status $form 'Preview stopped' 4000)) (Words $form $ID_STATUS)
    Push $form $ID_PREVIEW
    $seen = Wait-Until { if (@(Engines).Count -ge 1) { $true } } 15000
    [void][In]::PostMessage($form, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)   # the close box
    Check 'closing the window during a preview ends the engine and the window' ([bool]$seen -and $null -ne (Wait-Until { if (@(Engines).Count -eq 0 -and @(Window-Processes).Count -eq 0) { $true } } 10000))
    $left = @(Get-ChildItem (Join-Path $env:NUVIEWER_TASKS_DIR 'preview') -ErrorAction SilentlyContinue).Count
    Check 'no temporary pictures are left' ($left -eq 0) "left: $left"
    Check 'a list from elsewhere is not deleted' (Test-Path $list)

    # ---------------------------------------------------------------- 5. NuTasks: progress, a skipped picture, killed in the middle
    $inbox = Join-Path $env:NUVIEWER_TASKS_DIR 'inbox'; New-Item -ItemType Directory -Force $inbox | Out-Null
    Remove-Item (Join-Path $env:NUVIEWER_TASKS_DIR 'queue.txt') -ErrorAction SilentlyContinue
    Make-Quarters (Join-Path $big 'tiny.png') 100 80
    [IO.File]::WriteAllText((Join-Path $inbox '1.job'), "model`tx4plus:long:1600:lanczos`n$big\large.png`n$big\tiny.png`n", (New-Object Text.UTF8Encoding $false))
    $null = Run 'nuviewer.exe' @('--tasks')
    $null = Wait-Until { if ((Queue-Text) -match "item`tdone`t[^`t]*tiny") { $true } } 60000
    Check 'a picture already as large as asked is skipped with its reason; the next one is made' (((Queue-Text) -match "item`tfail`t[^`t]*large\.png`t[^`n]*would not make it larger") -and (Test-Path (Join-Path $big 'tiny_x4plus_1600px.png'))) (Queue-Text)
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    Start-Sleep -Milliseconds 500
    Remove-Item (Join-Path $env:NUVIEWER_TASKS_DIR 'queue.txt')
    [IO.File]::WriteAllText((Join-Path $inbox '2.job'), "model`tx4plus:times:2:lanczos`n$big\large.png`n", (New-Object Text.UTF8Encoding $false))
    $null = Run 'nuviewer.exe' @('--tasks', '--show')
    $tw = Wait-Until { $h = [In]::FindWindow('NuViewerForm', 'NuTasks'); if ($h -ne [IntPtr]::Zero) { $h } } 8000
    $row = Wait-Until { if ($tw) { $list2 = ([In]::Children($tw) | Where-Object Id -eq 104).H; $t = [In]::ListText($list2, 0); if ($t -like '*working*%*') { $t } } } 90000
    Check 'the window shows how far the model is, in percent' ([bool]$row) "$row"
    if ($tw) { Shot $tw 'tasks-model-working' }
    $running = @(Engines).Count
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    Check "NuTasks killed in the middle takes its engine with it (engines before: $running)" ($running -ge 1 -and $null -ne (Wait-Until { if (@(Engines).Count -eq 0) { $true } } 5000))
    Check 'the picture is still to be done, and no result is left half made' (((Queue-Text) -match "item`trun`t[^`t]*large\.png") -and -not (Test-Path (Join-Path $big 'large_x4plus_x2.png')))
    $null = Run 'nuviewer.exe' @('--tasks')
    $out = Join-Path $big 'large_x4plus_x2.png'
    # 10 min: the x4plus model runs on 1600x1200 at 4x, and another agent's test may share the graphics card.
    $null = Wait-Until { if (Test-Path $out) { $true } } 600000
    Check 'started again, it makes the picture' ((Test-Path $out) -and (Size-Of $out) -eq '3200x2400' -and (Quarters-Whole $out))
    $null = Wait-Until { if (@(Tasks-Processes).Count -eq 0) { $true } } 20000
    $left = @(Get-ChildItem (Join-Path $env:NUVIEWER_TASKS_DIR 'work') -ErrorAction SilentlyContinue).Count
    Check 'no temporary pictures are left from the work, also not from the killed run' ($left -eq 0) "left: $left"
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }

    # ---------------------------------------------------------------- 6. without the engine
    $env:NUVIEWER_UPSCALE_DIR = Join-Path $Work 'no-engine'
    $w = Run 'nuviewer.exe' @('--upscale-window', "`"$list`"")
    $form = Model-Window
    if (-not $form) { Write-Host '  stopping: the "Upscale by model" window did not open without the engine' -ForegroundColor Red; exit 1 }
    $null = Wait-Status $form 'Ready' 15000
    # Polled, not read once: a text read from another process can come back empty while the window's thread is busy.
    $noEngine = Wait-Until { if (((Words $form $ID_ABOUT) -like '*is not there*') -and -not (Enabled $form $ID_PREVIEW) -and -not (Enabled $form $ID_GO)) { $true } } 5000
    Check 'without the engine the window says so and offers no preview' ([bool]$noEngine) "about: '$(Words $form $ID_ABOUT)' preview: $(Enabled $form $ID_PREVIEW) go: $(Enabled $form $ID_GO)"
    [void][In]::PostMessage($form, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
    $null = Wait-Until { if (@(Window-Processes).Count -eq 0) { $true } } 8000
    Remove-Item (Join-Path $env:NUVIEWER_TASKS_DIR 'queue.txt') -ErrorAction SilentlyContinue
    [IO.File]::WriteAllText((Join-Path $inbox '3.job'), "model`tanime6b:times:2:lanczos`n$big\tiny.png`n$pics\a.png`n", (New-Object Text.UTF8Encoding $false))
    $null = Run 'nuviewer.exe' @('--tasks')
    $null = Wait-Until { if ((Queue-Text) -match "paused`t1`tThe AI engine") { $true } } 20000
    Check 'NuTasks stops the queue and keeps the pictures instead of failing every one' (((Queue-Text) -match "paused`t1`tThe AI engine can't work") -and ([regex]::Matches((Queue-Text), "item`twait").Count -eq 2)) (Queue-Text)
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    Remove-Item Env:NUVIEWER_UPSCALE_DIR

    # ---------------------------------------------------------------- 7. the menus of NuViewer and NuEditor
    foreach ($app in 'nuviewer.exe', 'nueditor.exe') {
        $p = Run $app @("`"$pics\a.png`"", '--new-window', '--windowed')
        $w = Main-Window $p
        Start-Sleep -Milliseconds 2000
        [void][In]::PostMessage($w, 0x0205, [IntPtr]::Zero, (Pack 400 300))
        $menu = Menu-Window; $lines = @(Menu-Lines $menu)
        Check "$app : the right-click menu has Upscale by model" ([bool]($lines -like 'Upscale by model*')) ($lines -join ' | ')
        Menu-Choose $w $menu 'Upscale by model'
        $form = Model-Window
        # Polled, not read once: a text read from another process can come back empty while the window's thread is busy.
        $readyGo = Wait-Until { if ($form -and (Words $form 102) -eq 'Ready' -and (Words $form $ID_GO) -eq 'Upscale') { $true } } 30000
        Check "$app : choosing it opens the window for this picture" ([bool]$readyGo) "form: $([bool]$form) status: '$(if ($form) { Words $form 102 })' go: '$(if ($form) { Words $form $ID_GO })'"
        if ($form) { [void][In]::PostMessage($form, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
        $null = Wait-Until { if (@(Window-Processes).Count -eq 0) { $true } } 8000
        if (-not $p.HasExited) { $p.Kill(); [void]$p.WaitForExit(3000) }
    }
}
finally {
    Stop-Started
    foreach ($p in $started) { if (-not $p.HasExited) { try { $p.Kill() } catch {} } }
    @(Tasks-Processes) + @(Window-Processes) + @(Engines) | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($n in $saved.Keys) { [Environment]::SetEnvironmentVariable($n, $saved[$n]) }
}
Write-Host ""
Write-Host "passed $script:pass, failed $script:fail   (files: $Work)"
if ($script:fail -gt 0) { exit 1 }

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
Add-Type -Name Win -Namespace Um -MemberDefinition '[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h); [DllImport("user32.dll")] public static extern bool IsWindowEnabled(System.IntPtr h);'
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
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen = 0`nfit_enlarge = 0" -Encoding ASCII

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
    $b = [Drawing.Bitmap]::FromFile($path); $ok = $true
    0..3 | ForEach-Object { $p = $b.GetPixel([int]($b.Width * (1 + 2 * ($_ % 2)) / 4), [int]($b.Height * (1 + 2 * [math]::Floor($_ / 2)) / 4)); $c = $quarter[$_]; if ([math]::Abs($p.R - $c[0]) -gt 45 -or [math]::Abs($p.G - $c[1]) -gt 45 -or [math]::Abs($p.B - $c[2]) -gt 45) { $ok = $false } }
    $b.Dispose(); $ok
}

# --- menus ---
function Menu-Window { Wait-Until { $m = [In]::FindWindow('#32768', [NullString]::Value); if ($m -ne [IntPtr]::Zero -and [Um.Win]::IsWindowVisible($m)) { $m } } 5000 }
function Menu-Lines($menuWindow) { $h = [In]::SendMessage($menuWindow, 0x01E1, [IntPtr]::Zero, [IntPtr]::Zero); $n = [In]::GetMenuItemCount($h); for ($i = 0; $i -lt $n; $i++) { [In]::MenuText($h, $i) } }
function Menu-Choose($target, $lines, [string]$text) {
    $steps = 0
    foreach ($l in $lines) { if ($l -ne '') { $steps++ }; if ($l -like "$text*") { break } }
    1..$steps | ForEach-Object { [void][In]::PostMessage($target, 0x0100, [IntPtr]0x28, [IntPtr]::Zero); Start-Sleep -Milliseconds 40 }
    [void][In]::PostMessage($target, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero)
}

# --- the Upscale by model window ---
function Model-Window([int]$ms = 15000) { Wait-Until { $h = [In]::FindWindow('NuViewerForm', $title); if ($h -ne [IntPtr]::Zero) { $h } } $ms }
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
    Start-Sleep -Milliseconds 1500
    Click 175 180
    [void][In]::PostMessage($gw, 0x0201, [IntPtr]9, (Pack 407 180)); [void][In]::PostMessage($gw, 0x0202, [IntPtr]8, (Pack 407 180)); Start-Sleep -Milliseconds 300
    [void][In]::PostMessage($gw, 0x0205, [IntPtr]::Zero, (Pack 175 180))
    $menu = Menu-Window; $lines = @(Menu-Lines $menu)
    Check 'the gallery menu has "Upscale by model..."' ([bool]($lines -like 'Upscale by model*')) ($lines -join ' | ')
    Menu-Choose $gw $lines 'Upscale by model'
    $form = Model-Window
    Check 'it opens the window' ([bool]$form)
    $null = Wait-Status $form 'Ready' 15000
    Check 'for both pictures' ((Words $form $ID_GO) -eq 'Upscale 2 pictures') (Words $form $ID_GO)
    Check 'it starts with anime 6B at 4x' (((Words $form $ID_ABOUT) -like 'Anime and line art*') -and ((Words $form $ID_RESULT) -like '320*1280*960 px*runs at 4*')) "$(Words $form $ID_RESULT)"

    # ---------------------------------------------------------------- 2. size choices and previews
    Type-In $form $ID_VALUE '1'
    Check 'a size that can''t be used greys the Preview button' (-not (Enabled $form $ID_PREVIEW)) (Words $form $ID_RESULT)
    Type-In $form $ID_VALUE '2'
    Check '2x: the model runs at 4x and the filter shrinks' ((Words $form $ID_RESULT) -like '*640*480 px*runs at 4*then the filter shrinks*') (Words $form $ID_RESULT)
    Push $form $ID_PREVIEW
    $said = Wait-Status $form 'Preview *'
    Check 'the preview is made' ($said -like 'Preview made*') $said
    Shot $form 'window-preview'
    Pick $form $ID_MODEL 3
    Check 'after another model is chosen the window says the preview is of the earlier choice' ((Words $form $ID_RESULT) -like '*earlier choices*') (Words $form $ID_RESULT)
    Push $form $ID_PREVIEW
    $said = Wait-Status $form 'Preview made*'
    Check 'animevideo v3 previews too' ([bool]$said -and (Words $form $ID_RESULT) -notlike '*earlier choices*') "$said"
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
    $null = Wait-Until { if (Test-Path $out) { $true } } 240000
    Check 'started again, it makes the picture' ((Test-Path $out) -and (Size-Of $out) -eq '3200x2400' -and (Quarters-Whole $out))
    $null = Wait-Until { if (@(Tasks-Processes).Count -eq 0) { $true } } 20000
    $left = @(Get-ChildItem (Join-Path $env:NUVIEWER_TASKS_DIR 'work') -ErrorAction SilentlyContinue).Count
    Check 'no temporary pictures are left from the work, also not from the killed run' ($left -eq 0) "left: $left"
    Tasks-Processes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }

    # ---------------------------------------------------------------- 6. without the engine
    $env:NUVIEWER_UPSCALE_DIR = Join-Path $Work 'no-engine'
    $w = Run 'nuviewer.exe' @('--upscale-window', "`"$list`"")
    $form = Model-Window
    $null = Wait-Status $form 'Ready' 15000
    Check 'without the engine the window says so and offers no preview' (((Words $form $ID_ABOUT) -like '*is not there*') -and -not (Enabled $form $ID_PREVIEW) -and -not (Enabled $form $ID_GO)) (Words $form $ID_ABOUT)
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
        Menu-Choose $w $lines 'Upscale by model'
        $form = Model-Window
        Check "$app : choosing it opens the window for this picture" ([bool]$form -and $null -ne (Wait-Status $form 'Ready' 15000) -and (Words $form $ID_GO) -eq 'Upscale')
        if ($form) { [void][In]::PostMessage($form, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
        $null = Wait-Until { if (@(Window-Processes).Count -eq 0) { $true } } 8000
        if (-not $p.HasExited) { $p.Kill(); [void]$p.WaitForExit(3000) }
    }
}
finally {
    foreach ($p in $started) { if (-not $p.HasExited) { try { $p.Kill() } catch {} } }
    @(Tasks-Processes) + @(Window-Processes) + @(Engines) | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($n in $saved.Keys) { [Environment]::SetEnvironmentVariable($n, $saved[$n]) }
}
Write-Host ""
Write-Host "passed $script:pass, failed $script:fail   (files: $Work)"
if ($script:fail -gt 0) { exit 1 }

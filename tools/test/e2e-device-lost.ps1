# A lost graphics device in NuViewer: the driver restarts (a TDR, a driver update) and every D3D call
# fails from then on. The viewer must make a new device by itself and put everything back without a
# key press, keeping the view (zoom, pan, turn), the panels and the user's state.
#
# The loss is injected with the test hook: WM_NV_INJECT_KEY (0x8001) with key 0xFFFD, which runs
# Renderer::simulate_loss() exactly as a real device removal would (the 0xFFFE panic hook beside it is
# used by other scripts the same way). Window messages only; own settings, nothing of yours is touched.
#
#   tools\test\e2e-device-lost.ps1 -Dir target\debug
#   tools\test\e2e-device-lost.ps1 -Dir target\debug -Clip C:\clips\test.mp4
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }),
    [string]$Clip = '',
    [string]$Work = (Join-Path $env:TEMP "nv_e2e_lost_$PID")
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
$script:Exe = Join-Path (Resolve-Path $Dir).Path 'nuviewer.exe'
Write-Host "program: $script:Exe"
New-Item -ItemType Directory -Force $Work | Out-Null
$saved = @{}
foreach ($n in 'NUVIEWER_SETTINGS', 'NUVIEWER_NO_PREWARM', 'LOCALAPPDATA', 'NUVIEWER_REAL_LOCALAPPDATA', 'NUGALLERY_STATE', 'NV_HDR_ASSUME') { $saved[$n] = [Environment]::GetEnvironmentVariable($n) }
$env:NUVIEWER_REAL_LOCALAPPDATA = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path $Work 'local'
$env:NUGALLERY_STATE = Join-Path $Work 'gallery.ini'
$env:NUVIEWER_NO_PREWARM = '1'
Remove-Item Env:NV_HDR_ASSUME -ErrorAction SilentlyContinue

# A key (or a test key) as nv-win's WM_NV_INJECT_KEY delivers it: 1 = Ctrl, 2 = Shift, 4 = Alt.
function Inject([int]$vk, [int]$mods = 0, [int]$wait = 500) {
    [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero)
    Start-Sleep -Milliseconds $wait
}
# The loss, as if the driver had taken the device away. Nothing else is pressed afterwards.
function Lose { Inject 0xFFFD 0 0 }

function Near($a, $b, [int]$tol = 6) {
    ([math]::Abs($a.R - $b.R) -le $tol) -and ([math]::Abs($a.G - $b.G) -le $tol) -and ([math]::Abs($a.B - $b.B) -le $tol)
}
function Centre-Colour { $b = Grab; $c = $b.GetPixel([int]($b.Width / 2), [int]($b.Height / 2)); $b.Dispose(); $c }
function Wait-Same($want, [int]$ms = 4000, [int]$tol = 6) {
    Wait-Until { Near (Centre-Colour) $want $tol } $ms
}
# Share of sampled pixels that differ between two grabs (same size), optionally only inside a part of it.
function Diff-Ratio($a, $b, [int]$tol = 8, [double]$x0 = 0.0, [double]$x1 = 1.0, [double]$y0 = 0.0, [double]$y1 = 1.0, [int]$step = 4) {
    if ($a.Width -ne $b.Width -or $a.Height -ne $b.Height) { return 1.0 }
    $n = 0; $bad = 0
    for ($y = [int]($a.Height * $y0); $y -lt [int]($a.Height * $y1); $y += $step) {
        for ($x = [int]($a.Width * $x0); $x -lt [int]($a.Width * $x1); $x += $step) {
            $p = $a.GetPixel($x, $y); $q = $b.GetPixel($x, $y); $n++
            if ([math]::Abs($p.R - $q.R) -gt $tol -or [math]::Abs($p.G - $q.G) -gt $tol -or [math]::Abs($p.B - $q.B) -gt $tol) { $bad++ }
        }
    }
    if ($n -eq 0) { return 1.0 }
    return $bad / $n
}
# How many different colours a sampled grid of the window holds (a drawn picture has more than the plain canvas).
function Colours([int]$step = 12) {
    $b = Grab; $set = New-Object 'System.Collections.Generic.HashSet[int]'
    for ($y = 0; $y -lt $b.Height; $y += $step) { for ($x = 0; $x -lt $b.Width; $x += $step) { [void]$set.Add($b.GetPixel($x, $y).ToArgb()) } }
    $b.Dispose(); return $set.Count
}
# A picture that is not symmetric: two markers far from the middle, so a kept zoom or turn can be told apart.
function Make-Marker([string]$path, [int]$w, [int]$h) {
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::FromArgb(40, 40, 60))
    $g.FillRectangle((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(0, 255, 0))), 40, 30, 90, 60)
    $g.FillRectangle((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 220, 0))), ($w - 160), ($h - 90), 80, 50)
    $g.Dispose(); $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}
function Settings([string]$hdr) { Use-Settings (Join-Path $Work "settings-$hdr.ini") "start_fullscreen = 0`nsidebar = 0`nfilm_strip = 0`nhdr_output = $hdr" }

$canvas = [System.Drawing.Color]::FromArgb(26, 26, 26)
try {
    $pics = Join-Path $Work 'pics'; New-Item -ItemType Directory -Force $pics | Out-Null
    $red_c = [System.Drawing.Color]::FromArgb(200, 30, 30)
    $blue_c = [System.Drawing.Color]::FromArgb(30, 60, 200)
    $red = Join-Path $pics 'a-red.png'; Make-Picture $red 640 400 0 $red_c
    $blue = Join-Path $pics 'b-blue.png'; Make-Picture $blue 640 400 0 $blue_c
    $pattern = Join-Path $pics 'c-pattern.png'; Make-Marker $pattern 640 400
    $obj = Join-Path $pics 'd-triangle.obj'
    @('v 0 0 0', 'v 1 0 0', 'v 0 1 0', 'v 0 0 1', 'f 1 2 3', 'f 1 2 4', 'f 1 3 4', 'f 2 3 4') | Set-Content -Path $obj -Encoding ASCII

    # ---- the 8-bit output: the picture comes back by itself, the next one works, fullscreen survives ----
    Settings 'off'
    Check 'the viewer opens the red picture' (Open-Viewer $red)
    $red_on = Centre-Colour
    Check 'the red picture is drawn' (-not (Near $red_on $canvas 12)) "$red_on"
    Lose
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $back = Wait-Same $red_on 4000
    $ms = $sw.ElapsedMilliseconds
    Check 'after the loss the same colour is back within 4 s, without a key press' (($null -ne $back) -and ($ms -le 4000)) "$ms ms"
    Key 0x27 900   # next picture
    Check 'the next picture opens afterwards' ((Title) -like '*b-blue.png*') (Title)
    $blue_on = Wait-Until { $c = Centre-Colour; if (-not (Near $c $red_on)) { $c } } 4000
    Check 'and is drawn' ($null -ne $blue_on) "$(Centre-Colour)"
    Key 0x25 900   # back
    Key 0x7A 1200; Key 0x7A 1200   # F11 in and out of fullscreen
    Check 'F11 twice after the recovery leaves the picture right' ($null -ne (Wait-Same $red_on 4000)) "$(Centre-Colour)"

    # ---- loss in fullscreen ----
    Key 0x7A 1400   # into fullscreen
    Lose
    Check 'a loss in fullscreen also brings the picture back' ($null -ne (Wait-Same $red_on 4000)) "$(Centre-Colour)"
    Key 0x7A 1400   # back to a window

    # ---- the view is kept: zoomed and turned before the loss, the same place after ----
    Check 'the pattern picture opens' (Open-Viewer $pattern)
    Key 0x32 500       # 2x
    Inject 0xDD 5 800  # Ctrl+Alt+]: turn right
    Start-Sleep -Milliseconds 500
    $before = Grab
    Lose
    Start-Sleep -Milliseconds 4500   # the picture back and the toast gone
    $after = Grab
    $diff = Diff-Ratio $before $after 10 0.2 0.8 0.2 0.55
    Check 'zoomed and turned: the same picture place after the loss' ($diff -lt 0.02) ("differing share {0:P2}" -f $diff)
    $before.Dispose(); $after.Dispose()

    # ---- the panels come back too: info panel and film strip differ in less than 1% of the pixels ----
    Check 'the plain picture opens' (Open-Viewer $red)
    Key 0x49 900   # I: info panel
    Key 0x4C 1200  # L: film strip (pinned)
    Start-Sleep -Milliseconds 1500   # let the strip's thumbnails arrive
    $before = Grab
    Lose
    Start-Sleep -Milliseconds 5000   # recovered, and the toast has gone (3.2 s)
    $after = Grab
    $diff = Diff-Ratio $before $after 8
    Check 'info panel and film strip: the window is the same within 1% after the loss' ($diff -lt 0.01) ("differing share {0:P2}" -f $diff)
    $before.Dispose(); $after.Dispose()

    # ---- two losses with the floating-point buffer: HDR is given up, the colours stay right ----
    Settings 'float'
    Check 'with the floating-point buffer the viewer opens' (Open-Viewer $red)
    $red_on = Centre-Colour
    Check 'the picture is drawn with float' (-not (Near $red_on $canvas 12)) "$red_on"
    Lose
    Check 'the first loss with float recovers' ($null -ne (Wait-Same $red_on 4000)) "$(Centre-Colour)"
    Start-Sleep -Milliseconds 500
    Lose
    Check 'a second loss within ten minutes still gives the right colour' ($null -ne (Wait-Same $red_on 4000 10)) "$(Centre-Colour)"
    Close-Viewer

    # ---- a 3D model comes back ----
    Settings 'off'
    Check 'the 3D model opens' (Open-Viewer $obj)
    $shown = Wait-Until { if ((Colours 10) -gt 4) { $true } } 5000
    Check 'the model is drawn' ([bool]$shown) "$(Colours 10) colours"
    Lose
    $shown = Wait-Until { if ((Title) -like '*3D*' -and ((Colours 10) -gt 4)) { $true } } 5000
    Check 'the model is back after the loss' ([bool]$shown) (Title)
    Close-Viewer

    # ---- a video comes back (only with -Clip) ----
    if ($Clip -and (Test-Path $Clip)) {
        Settings 'off'
        Check 'the video opens' (Open-Viewer $Clip)
        $shown = Wait-Until { if ((Colours 10) -gt 4) { $true } } 8000
        Check 'the video is drawn' ([bool]$shown) "$(Colours 10) colours"
        Lose
        $shown = Wait-Until { if ((Colours 10) -gt 4) { $true } } 8000
        Check 'the video picture is back after the loss' ([bool]$shown) "$(Colours 10) colours"
        Close-Viewer
    } else {
        Skip 'the video comes back' 'no -Clip <file> given'
    }

    # ---- the gallery's thumbnails ----
    # There is no way to the built-in grid any more: G hands the folder to NuGallery (or only says it is not
    # installed), and --gallery does the same. The film strip's thumbnails were checked above.
    Skip 'the gallery thumbnails come back' 'no way to the built-in grid: G and --gallery hand over to NuGallery'

    # ---- the same loss in NuGallery (thumbnail and details view, once while scrolled), NuEditor and NuImporter ----
    # Each program is started with scratch settings / state, injected the loss with WM_NV_INJECT_KEY + 0xFF20, and its
    # window is compared pixel by pixel before and after. A program that was not built is skipped.
    $Sub = Join-Path $Work 'devices'
    New-Item -ItemType Directory -Force $Sub | Out-Null
    $Bin = Split-Path $script:Exe
    $script:devProcs = @()

    $Gal = Join-Path $Bin 'nugallery.exe'
    if (-not (Test-Path $Gal)) {
        Skip 'NuGallery survives a loss' 'nugallery.exe is not next to nuviewer.exe'
    } else {
        $gdir = Join-Path $Sub 'gallery40'
        New-Item -ItemType Directory -Force $gdir | Out-Null
        $gcols = @([System.Drawing.Color]::FromArgb(200,30,30),[System.Drawing.Color]::FromArgb(30,160,60),[System.Drawing.Color]::FromArgb(40,70,200),[System.Drawing.Color]::FromArgb(210,170,20),[System.Drawing.Color]::FromArgb(150,40,160))
        # Enough pictures that the thumbnail view is longer than the window: with a few there is nothing to scroll.
        for ($i = 0; $i -lt 40; $i++) { Make-Picture (Join-Path $gdir ("g{0:00}.png" -f ($i + 1))) (240 + 40 * ($i % 7)) 240 60 $gcols[$i % 5] }
        $env:NUVIEWER_SETTINGS = Join-Path $Sub 'gallery-settings.ini'
        Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen = 0`n" -Encoding ASCII
        foreach ($view in 'thumbs', 'details') {
            $env:NUGALLERY_STATE = Join-Path $Sub "gallery-$view-state.ini"
            Set-Content $env:NUGALLERY_STATE "dir = $gdir`r`nview = $view`r`nshow = all`r`n" -Encoding ASCII
            $gp = Start-Process $Gal -ArgumentList @("`"$gdir`"", '--windowed', '--new-window') -PassThru
            $script:devProcs += $gp
            $gw = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 20000
            if ($null -eq $gw) {
                Check "NuGallery ($view) opens" $false
            } else {
                $script:win = $gw
                # The details view reads the facts of the folder in the background: give it longer before the first grab.
                if ($view -eq 'details') { Start-Sleep -Milliseconds 2600 } else { Start-Sleep -Milliseconds 1600 }
                Key 0x28 400   # Down: the first item is focused and selected (no coordinates to guess)
                Start-Sleep -Milliseconds 900
                $gp.Refresh(); $t0 = $gp.MainWindowTitle
                if ($view -eq 'thumbs') {
                    # Bigger cells, then the wheel down: the loss happens while the view is scrolled.
                    $cs = Client-To-Screen 300 300
                    Wheel 120 $cs[0] $cs[1] $true
                    Wheel 120 $cs[0] $cs[1] $true
                    $pre = Grab
                    Start-Sleep -Milliseconds 700   # bigger cells ask for bigger thumbnails: let them arrive before the first grab
                    $pre.Dispose(); $pre = Grab
                    Wheel -120 $cs[0] $cs[1]
                    Start-Sleep -Milliseconds 700
                    $post = Grab
                    $moved = Diff-Ratio $pre $post 8
                    Check 'NuGallery: the view really scrolled before the loss' ($moved -gt 0.01) ("differing share {0:P2}" -f $moved)
                    $pre.Dispose(); $post.Dispose()
                    Start-Sleep -Milliseconds 2000
                }
                $before = Grab
                Inject 0xFF20 0 4500
                Start-Sleep -Milliseconds 2000
                $after = Grab
                $diff = Diff-Ratio $before $after 8
                Check "NuGallery ($view): the window is the same within 1% after the loss" ($diff -lt 0.01) ("differing share {0:P2}" -f $diff)
                $gp.Refresh(); $t1 = $gp.MainWindowTitle
                $sel = if ($t0 -match '1 selected: (\S+)') { $Matches[1] } else { '' }
                Check 'NuGallery: the selection is kept' ($sel -ne '' -and $t1 -like "*1 selected: $sel*") "$t0 -> $t1"
                $before.Dispose(); $after.Dispose()
                [void][In]::PostMessage($script:win, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
                if (-not $gp.WaitForExit(4000)) { $gp.Kill() }
            }
        }
    }

    $Ed = Join-Path $Bin 'nueditor.exe'
    if (-not (Test-Path $Ed)) {
        Skip 'NuEditor survives a loss' 'nueditor.exe is not next to nuviewer.exe'
    } else {
        $pic = Join-Path $Sub 'edit.png'
        Make-Marker $pic 900 600
        $env:NUVIEWER_SETTINGS = Join-Path $Sub 'editor-settings.ini'
        Set-Content $env:NUVIEWER_SETTINGS "" -Encoding ASCII
        $oldApp = $env:APPDATA; $oldLocal = $env:LOCALAPPDATA; $oldBackup = $env:NUEDITOR_BACKUP_DIR; $oldPreset = $env:NUEDITOR_PRESET_DIR; $oldEdTest = $env:NUEDITOR_TEST
        $env:APPDATA = Join-Path $Sub 'appdata'; $env:LOCALAPPDATA = Join-Path $Sub 'localappdata'
        $env:NUEDITOR_BACKUP_DIR = Join-Path $Sub 'editor-backups'; $env:NUEDITOR_PRESET_DIR = Join-Path $Sub 'presets'
        $env:NUEDITOR_TEST = '1'
        New-Item -ItemType Directory -Force $env:APPDATA, $env:LOCALAPPDATA, $env:NUEDITOR_BACKUP_DIR, $env:NUEDITOR_PRESET_DIR | Out-Null
        $ep = $null
        try {
            $ep = Start-Process $Ed -ArgumentList @("`"$pic`"", '--new-window', '--windowed') -PassThru
            $script:devProcs += $ep
            $ew = Wait-Until { $ep.Refresh(); if ($ep.MainWindowHandle -ne 0 -and $ep.MainWindowTitle -like '*edit.png*' -and $ep.MainWindowTitle -like '*first image*') { $ep.MainWindowHandle } } 20000
            if ($null -eq $ew) {
                Check 'NuEditor opens the picture' $false
            } else {
                $script:win = $ew
                Start-Sleep -Milliseconds 800
                $hash0 = (Get-FileHash $pic -Algorithm MD5).Hash
                $plain = Grab   # the unedited picture, to compare the undo against
                # Exposure is the first row of the open Light group (the place e2e-editor clicks).
                $d = [double][In]::GetDpiForWindow($script:win) / 96.0
                $cr = New-Object In+RECT; [void][In]::GetClientRect($script:win, [ref]$cr)
                $tx0 = $cr.R - 300.0 * $d + 14.0 * $d
                $tx1 = $cr.R - 14.0 * $d
                $sx = [int]($tx0 + ($tx1 - $tx0) * 0.8)   # near the top end: a big change
                $sy = [int]((116.0 + 30.0) * $d)
                Btn-Down $sx $sy
                Btn-Up $sx $sy
                Start-Sleep -Milliseconds 600
                $ep.Refresh(); $et0 = $ep.MainWindowTitle
                $marked = [string][char]0x25CF
                Check 'NuEditor: the slider edit is made (the title marks it)' ($et0.Contains($marked)) $et0
                $before = Grab
                Inject 0xFF20 0 4500
                Start-Sleep -Milliseconds 1200
                $after = Grab
                $diff = Diff-Ratio $before $after 8
                Check 'NuEditor: the same picture within 1% after the loss' ($diff -lt 0.01) ("differing share {0:P2}" -f $diff)
                $ep.Refresh(); $et1 = $ep.MainWindowTitle
                Check 'NuEditor: the edit is still there after the loss' ($et1.Contains($marked)) $et1
                Check 'NuEditor: no file on disk changed' ((Get-FileHash $pic -Algorithm MD5).Hash -eq $hash0)
                # The undo history survived too: Ctrl+Z takes the edit back (the title's mark goes) and the
                # picture is the unedited one again.
                Inject 0x5A 1 700
                Start-Sleep -Milliseconds 400
                $ep.Refresh(); $et2 = $ep.MainWindowTitle
                Check 'NuEditor: Ctrl+Z still undoes the edit after the loss' (-not $et2.Contains($marked)) $et2
                $undone = Grab
                # The picture area only (left of the panel, below the title bar): the title text and a row
                # highlight would otherwise count as a change.
                $udiff = Diff-Ratio $plain $undone 10 0.0 0.68 0.06 0.95
                Check 'NuEditor: after undo the picture is the unedited one again' ($udiff -lt 0.01) ("differing share {0:P2}" -f $udiff)
                Check 'NuEditor: no .nuedit pair file was written' (-not (Test-Path "$pic.nuedit"))
                Check 'NuEditor: still no file on disk changed' ((Get-FileHash $pic -Algorithm MD5).Hash -eq $hash0)
                $before.Dispose(); $after.Dispose(); $plain.Dispose(); $undone.Dispose()
                $ep.Kill()
            }
        } finally {
            $env:APPDATA = $oldApp; $env:LOCALAPPDATA = $oldLocal; $env:NUEDITOR_BACKUP_DIR = $oldBackup; $env:NUEDITOR_PRESET_DIR = $oldPreset; $env:NUEDITOR_TEST = $oldEdTest
            if ($ep -and -not $ep.HasExited) { $ep.Kill() }
        }
    }

    $Imp = Join-Path $Bin 'nuimporter.exe'
    if (-not (Test-Path $Imp)) {
        Skip 'NuImporter survives a loss' 'nuimporter.exe is not next to nuviewer.exe'
    } else {
        $idir = Join-Path $Sub 'imports'
        New-Item -ItemType Directory -Force $idir | Out-Null
        $env:NUVIEWER_SETTINGS = Join-Path $Sub 'importer-settings.ini'
        Set-Content $env:NUVIEWER_SETTINGS "import_after = save`nimport_dir = $idir`nimport_format = png`n" -Encoding ASCII
        $env:LOCALAPPDATA = Join-Path $Sub 'importer-local'
        New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
        $ip = Start-Process $Imp -PassThru
        $script:devProcs += $ip
        $iw = Wait-Until { $ip.Refresh(); if ($ip.MainWindowHandle -ne 0 -and $ip.MainWindowTitle -like '*NuImporter*') { $ip.MainWindowHandle } } 20000
        if ($null -eq $iw) {
            Check 'NuImporter opens' $false
        } else {
            $script:win = $iw
            Start-Sleep -Milliseconds 1600
            $before = Grab
            Inject 0xFF20 0 4500
            Start-Sleep -Milliseconds 1200
            $after = Grab
            $diff = Diff-Ratio $before $after 8
            Check 'NuImporter: the window is the same within 1% after the loss' ($diff -lt 0.01) ("differing share {0:P2}" -f $diff)
            # Still answers: F1 puts the help over the preview (and F1 takes it away).
            Key 0x70 800
            $help = Grab
            $hd = Diff-Ratio $after $help 8
            Check 'NuImporter still answers a key after the loss (F1 help)' ($hd -gt 0.005) ("differing share {0:P2}" -f $hd)
            Key 0x70 500
            $before.Dispose(); $after.Dispose(); $help.Dispose()
            [void][In]::PostMessage($script:win, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
            Check 'NuImporter closes after the loss' ($ip.WaitForExit(4000))
            if (-not $ip.HasExited) { $ip.Kill() }
        }
    }
}
finally {
    Close-Viewer
    foreach ($p in $script:devProcs) { if ($p -and -not $p.HasExited) { $p.Kill() } }
    Remove-Item -Recurse -Force (Join-Path $Work 'devices') -ErrorAction SilentlyContinue
    foreach ($n in $saved.Keys) { [Environment]::SetEnvironmentVariable($n, $saved[$n]) }
}
Write-Host ""
Write-Host "pass=$script:pass fail=$script:fail  (files: $Work)"
if ($script:fail -gt 0) { exit 1 }




# NuGallery: a broken and an empty picture are not drawn like a normal one. Their tile gets a warning sign (the only
# red block on the screen), and the hover hint names the error with its NV code. Fresh scratch state / settings / caches.
#   tools\test\e2e-gallery-thumbs.ps1 [-Dir <folder with nugallery.exe>] [-Shots <folder for the pictures>]
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'debug' } else { Join-Path $PSScriptRoot '..\..\target\debug' }),
    [string]$Shots = (Join-Path $env:TEMP 'nv-gallery-thumbs')
)
. (Join-Path $PSScriptRoot 'lib.ps1')
$g = Join-Path $Dir 'nugallery.exe'
if (-not (Test-Path $g)) { throw "missing $g" }
if (Get-Process nugallery -ErrorAction SilentlyContinue) { Write-Host 'a NuGallery is already running (maybe yours): close it first so the test gets its own window'; exit 2 }
New-Item -ItemType Directory -Force $Shots | Out-Null
$root = Join-Path $env:TEMP 'nug_thumbs'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
foreach ($f in 'mix', 'good', 'broken') { New-Item -ItemType Directory (Join-Path $root $f) -Force | Out-Null }
Make-Picture (Join-Path $root 'good\good.png') 320 240 90 ([System.Drawing.Color]::FromArgb(30,60,200))
Make-Picture (Join-Path $root 'mix\good.png') 320 240 90 ([System.Drawing.Color]::FromArgb(30,60,200))
[IO.File]::WriteAllBytes((Join-Path $root 'mix\broken.jpg'), [byte[]](0xFF,0xD8,0xFF,0xE0,1,2,3,4,5))   # 9 bytes, not a JPEG
[IO.File]::WriteAllBytes((Join-Path $root 'mix\zero.png'), [byte[]]@())                                # 0 bytes
[IO.File]::WriteAllBytes((Join-Path $root 'broken\broken.jpg'), [byte[]](0xFF,0xD8,0xFF,0xE0,1,2,3,4,5))
$st = Join-Path $env:TEMP 'nug_thumbs_state'; New-Item -ItemType Directory $st -Force | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'   # the title then says how many thumbnails failed

function Shot([string]$file) { $b = Grab; $b.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }
# Pixels of the warning colour (a red block; nothing else in these folders is red).
function Red-Pixels {
    $b = Grab
    $n = 0
    for ($y = 0; $y -lt $b.Height; $y += 2) {
        for ($x = 0; $x -lt $b.Width; $x += 2) {
            $c = $b.GetPixel($x, $y)
            if ($c.R -gt 190 -and $c.G -lt 160 -and $c.B -lt 160 -and ($c.R - [math]::Max($c.G, $c.B)) -gt 50) { $n++ }
        }
    }
    $b.Dispose()
    return $n
}

$gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
try {
    $script:win = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 25000
    Start-Sleep -Milliseconds 1200
    function GT { $gp.Refresh(); $gp.MainWindowTitle }
    function Inject([int]$vk, [int]$mods = 0, [int]$wait = 400) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
    function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][In]::PostMessage($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 25 }; Start-Sleep -Milliseconds 200 }
    function Go([string]$path) { Inject 0x4C 1 200; Typed $path; Inject 0x0D 0 1200 }   # Ctrl+L, the path, Enter

    Write-Host "`n[1] A folder with a broken and an empty picture"
    Go (Join-Path $root 'mix')
    $warn = Wait-Until { if ((GT) -match 'BROKEN\[(\d+)\]' -and [int]$Matches[1] -ge 2) { $true } } 25000
    Check 'both bad files are known as failed thumbnails' ([bool]$warn) (GT)
    Start-Sleep -Milliseconds 700
    Shot '11-mix.png'
    $red = Red-Pixels
    Write-Host "      warning pixels: $red"
    Check 'the bad tiles carry a warning sign' ($red -gt 100) "red pixels $red"

    Write-Host "`n[2] The hint over a bad file names the error code"
    Go (Join-Path $root 'broken')
    [void](Wait-Until { (GT) -match 'BROKEN\[' } 8000)
    $d = [In]::GetDpiForWindow($script:win) / 96.0
    $cs = Client-Size
    # grid.rs: a row of 176 px cells with 10 px gaps and a 16 px margin, centred.
    $cell = 176 * $d
    $cols = [math]::Floor(($cs[0] - 32 * $d + 10 * $d) / ($cell + 10 * $d))
    if ($cols -lt 1) { $cols = 1 }
    $left = [math]::Floor(($cs[0] - ($cols * $cell + ($cols - 1) * 10 * $d)) / 2)
    [void][In]::PostMessage($script:win, 0x0200, [IntPtr]0, (Pack ([int]($left + $cell / 2)) ([int](16 * $d + $cell / 2))))
    $tip = Wait-Until { if ((GT).Contains('TIP[') -and (GT) -match 'NV-\d{4}') { GT } } 4000
    Check 'the hover hint gives the NV error code' ([bool]$tip) (GT)
    Shot '11-hint.png'

    Write-Host "`n[3] A folder of good pictures has no warning"
    Go (Join-Path $root 'good')
    Start-Sleep -Milliseconds 1500
    $red = Red-Pixels
    Write-Host "      warning pixels: $red"
    Check 'a good tile has no warning sign' ($red -eq 0) "red pixels $red"
    Check 'the title lists no broken file here' (-not (GT).Contains('BROKEN[')) (GT)
}
finally {
    if (-not $gp.HasExited) { $gp.Kill() }
    Stop-Started
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "`n$script:pass passed, $script:fail failed, $script:skip skipped.  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }

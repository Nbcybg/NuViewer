# HDR in NuViewer, as far as a standard screen can show it: a Radiance file with four known levels of light is shown tone
# mapped, the exposure keys move it by the right amounts, another picture starts at its own exposure, and the "HDR output"
# setting can use the floating-point buffer or an assumed HDR screen (NV_HDR_ASSUME) without upsetting the window.
# What reaches a real HDR screen is NOT tested here; the numbers in the frame are checked by crates/nv-render/tests.
# Window messages only; own settings, nothing of yours is touched. Run it with Windows' HDR off.
param(
    [string]$Bin = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }),
    [string]$Work = (Join-Path $env:TEMP "nv_e2e_hdr_$PID")
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
$script:Exe = Join-Path (Resolve-Path $Bin).Path 'nuviewer.exe'
Write-Host "program: $script:Exe"
New-Item -ItemType Directory -Force $Work | Out-Null
$saved = @{}; foreach ($n in 'NUVIEWER_SETTINGS', 'NUVIEWER_NO_PREWARM', 'LOCALAPPDATA', 'NUVIEWER_REAL_LOCALAPPDATA', 'NV_HDR_ASSUME') { $saved[$n] = [Environment]::GetEnvironmentVariable($n) }
$env:NUVIEWER_REAL_LOCALAPPDATA = $env:LOCALAPPDATA
$env:LOCALAPPDATA = Join-Path $Work 'local'
$env:NUVIEWER_NO_PREWARM = '1'
Remove-Item Env:NV_HDR_ASSUME -ErrorAction SilentlyContinue

# Four bands of grey light, 200 x 200 each. 16.0 is the brightest, so it is the tone curve's white.
$levels = @(0.5, 2.0, 8.0, 16.0)
function Make-Hdr([string]$path) {
    $head = [Text.Encoding]::ASCII.GetBytes("#?RADIANCE`nFORMAT=32-bit_rle_rgbe`n`n-Y 200 +X 800`n")
    $row = New-Object byte[] 3200
    for ($x = 0; $x -lt 800; $x++) {
        $v = $levels[[math]::Floor($x / 200)]
        $e = [math]::Floor([math]::Log($v, 2)) + 1
        $m = [byte][math]::Round($v / [math]::Pow(2, $e) * 256)
        $row[4 * $x] = $m; $row[4 * $x + 1] = $m; $row[4 * $x + 2] = $m; $row[4 * $x + 3] = [byte]($e + 128)
    }
    $s = [IO.File]::Create($path); $s.Write($head, 0, $head.Length); 1..200 | ForEach-Object { $s.Write($row, 0, $row.Length) }; $s.Dispose()
}
# The grey (0..255) a band must have: `nv_codecs::hdr::tone_value` with `white_at`, then sRGB.
function Expected([double]$v, [double]$stops) {
    $c = $v * [math]::Pow(2, $stops); $w = [math]::Max(1.0, 16.0 * [math]::Pow(2, $stops))
    if ($w -gt 1.0) { $c = $c * (1 + $c / ($w * $w)) / (1 + $c) }
    $c = [math]::Min(1.0, [math]::Max(0.0, $c))
    $s = if ($c -le 0.0031308) { $c * 12.92 } else { 1.055 * [math]::Pow($c, 1 / 2.4) - 0.055 }
    [int][math]::Round($s * 255)
}
function Bands { $b = Grab; $out = 0..3 | ForEach-Object { $b.GetPixel([int]($b.Width / 2 - 300 + 200 * $_), [int]($b.Height / 2)).R }; $b.Dispose(); $out }
function Check-Bands([string]$what, [double]$stops, [int]$within = 3) {
    $want = $levels | ForEach-Object { Expected $_ $stops }
    $got = $null
    $ok = Wait-Until { $script:last = @(Bands); $bad = 0..3 | Where-Object { [math]::Abs($script:last[$_] - $want[$_]) -gt $within }; if (-not $bad) { $true } } 4000
    Check "$what  (expected $($want -join ' '), on screen $($script:last -join ' '))" ([bool]$ok)
}
# A key with Ctrl+Alt held, as nv-win's own test message sends it (WM_APP + 1: the key, and 1 = Ctrl, 4 = Alt).
function CtrlAlt([int]$vk) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor (5 -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds 250 }
function Brighter { CtrlAlt 0xBE }
function Darker { CtrlAlt 0xBC }
function AsFile { CtrlAlt 0xBF }
function Shot([string]$name) { $s = Grab; $s.Save((Join-Path $Work "$name.png")); $s.Dispose() }
function Settings([string]$hdr) { Use-Settings (Join-Path $Work "settings-$hdr.ini") "start_fullscreen = 0`nsidebar = 0`nfilm_strip = 0`nhdr_output = $hdr" }

try {
    $pics = Join-Path $Work 'pics'; New-Item -ItemType Directory -Force $pics | Out-Null
    $hdr = Join-Path $pics 'a-light.hdr'; Make-Hdr $hdr
    Make-Picture (Join-Path $pics 'b-plain.png') 800 200 0 ([System.Drawing.Color]::FromArgb(120, 100, 80))

    Settings 'auto'
    Check 'the HDR file opens' (Open-Viewer $hdr)
    Check-Bands 'as the file is: tone mapped, the four levels apart' 0
    Shot 'hdr-as-file'
    1..4 | ForEach-Object { Darker }
    Check-Bands 'two stops darker' -2
    1..4 | ForEach-Object { Darker }
    Check-Bands 'four stops darker: 16x is exactly white, the others below it, nothing compressed' -4
    Shot 'hdr-4-stops-darker'
    1..10 | ForEach-Object { Brighter }
    Check-Bands 'one stop brighter than the file' 1
    AsFile
    Check-Bands 'Ctrl+Alt+/ goes back to the file''s own' 0

    1..4 | ForEach-Object { Darker }
    Key 0x27 700   # next picture
    Check 'the next picture is the plain one' ((Title) -like '*b-plain.png*') (Title)
    $plain = @(Bands)
    Check 'exposure set for the HDR picture does not touch the plain one' (($plain | Where-Object { [math]::Abs($_ - 120) -gt 1 }).Count -eq 0) ($plain -join ' ')
    Darker; Darker
    $again = @(Bands)
    Check 'the exposure keys do nothing to a plain picture' (($again -join ' ') -eq ($plain -join ' ')) ($again -join ' ')
    Key 0x25 700   # back
    Check-Bands 'back on the HDR picture it is as the file is again' 0

    Key 0x49 600   # I: the info panel
    Shot 'info-panel'
    Close-Viewer

    # The floating-point buffer on a standard screen: it must look the same.
    Settings 'float'
    Check 'with "HDR output: test buffer" the file opens' (Open-Viewer $hdr)
    Check-Bands 'floating-point buffer on a standard screen: the same picture' 0 4
    Darker; Darker
    Check-Bands 'and the exposure works there too' -1 4
    Key 0x7A 1500; Key 0x7A 1500   # fullscreen and back
    AsFile
    Check-Bands 'after fullscreen and back' 0 4
    Key 0x27 700
    $plain = @(Bands)
    Check 'a plain picture in that buffer keeps its colour' (($plain | Where-Object { [math]::Abs($_ - 120) -gt 4 }).Count -eq 0) ($plain -join ' ')
    Close-Viewer

    # An assumed HDR screen: nothing to judge by eye on a standard screen, but the window must keep working.
    $env:NV_HDR_ASSUME = '200'
    Settings 'auto'
    Check 'with an assumed HDR screen the file opens' (Open-Viewer $hdr)
    Darker; Brighter
    Key 0x7A 1500; Key 0x7A 1500
    Key 0x27 700
    Check 'it goes on working: exposure, fullscreen and back, the next picture' (((Title) -like '*b-plain.png*') -and -not $script:viewer.HasExited -and $script:viewer.Responding) (Title)
    Close-Viewer
    Remove-Item Env:NV_HDR_ASSUME

    # Off: the ordinary output.
    Settings 'off'
    Check 'with HDR output off the file opens' (Open-Viewer $hdr)
    Check-Bands 'HDR output off: tone mapped as usual' 0
}
finally {
    Stop-Started
    Close-Viewer
    foreach ($n in $saved.Keys) { [Environment]::SetEnvironmentVariable($n, $saved[$n]) }
}
Write-Host ""
Write-Host "passed $script:pass, failed $script:fail   (files: $Work)"
if ($script:fail -gt 0) { exit 1 }

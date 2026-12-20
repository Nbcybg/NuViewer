# NuGallery routing: a readable CBZ opens page by page in NuViewer without an extraction cache; a plain ZIP still opens as a
# folder. Windowed, scratch settings/state/cache, messages only.
#   tools\test\e2e-cbz-gallery.ps1 [-Dir <folder with nuviewer.exe and nugallery.exe>]
param([string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }))
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$g = Join-Path $Dir 'nugallery.exe'
if (-not (Test-Path $g)) { throw "missing $g" }
if (Get-Process nugallery -ErrorAction SilentlyContinue) { Write-Host 'close the running NuGallery first'; exit 2 }

$root = Join-Path $env:TEMP "nug_cbz_$([Diagnostics.Process]::GetCurrentProcess().Id)"
$build = Join-Path $root 'build'; $media = Join-Path $root 'media'
New-Item -ItemType Directory -Force $build, $media | Out-Null
Make-Picture (Join-Path $build 'page1.png') 200 300 0 ([System.Drawing.Color]::FromArgb(0, 0, 255))
Make-Picture (Join-Path $build 'page2.png') 200 300 0 ([System.Drawing.Color]::FromArgb(0, 255, 0))
$cbz = Join-Path $media 'book.cbz'
$zip = [IO.Compression.ZipFile]::Open($cbz, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($name in 'page2.png', 'page1.png') {
        $entry = $zip.CreateEntry($name, [IO.Compression.CompressionLevel]::Optimal)
        $stream = $entry.Open()
        try { $bytes = [IO.File]::ReadAllBytes((Join-Path $build $name)); $stream.Write($bytes, 0, $bytes.Length) } finally { $stream.Dispose() }
    }
} finally { $zip.Dispose() }
# Same archive, but the central-directory CRC of page 1 is wrong: direct paging must reject it and the gallery must retry
# through its extraction path after the probe job has released the job slot.
$brokenBytes = [IO.File]::ReadAllBytes($cbz)
$central = -1
for ($i = 0; $i -le $brokenBytes.Length - 46; $i++) {
    if ($brokenBytes[$i] -eq 0x50 -and $brokenBytes[$i + 1] -eq 0x4B -and $brokenBytes[$i + 2] -eq 0x01 -and $brokenBytes[$i + 3] -eq 0x02) {
        $nlen = $brokenBytes[$i + 28] -bor ($brokenBytes[$i + 29] -shl 8)
        $name = [Text.Encoding]::ASCII.GetString($brokenBytes, $i + 46, $nlen)
        if ($name -eq 'page1.png') { $central = $i; break }
    }
}
if ($central -lt 0) { throw 'could not find page1 central header' }
$brokenBytes[$central + 16] = $brokenBytes[$central + 16] -bxor 0xFF
[IO.File]::WriteAllBytes((Join-Path $media 'broken.cbz'), $brokenBytes)
Compress-Archive -Path (Join-Path $build '*.png') -DestinationPath (Join-Path $media 'plain.zip')

$st = Join-Path $env:TEMP "nug_cbz_state_$([Diagnostics.Process]::GetCurrentProcess().Id)"
New-Item -ItemType Directory -Force $st | Out-Null
$oldState = $env:NUGALLERY_STATE; $oldSettings = $env:NUVIEWER_SETTINGS; $oldLocal = $env:LOCALAPPDATA
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`ndocuments=false`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$t0 = Get-Date
$gp = Start-Process $g -ArgumentList @("`"$media`"", '--windowed', '--new-window') -PassThru
$viewer = $null
try {
    $gw = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 15000
    $script:win = $gw
    Start-Sleep -Milliseconds 1000
    function GT { $gp.Refresh(); $gp.MainWindowTitle }
    function Inject([int]$vk, [int]$mods = 0, [int]$wait = 400) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
    function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][In]::PostMessage($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 35 }; Start-Sleep -Milliseconds 150 }
    function Select-Named([string]$name) { Inject 0x46 1 250; Inject 0x41 1 100; 1..20 | ForEach-Object { Inject 0x08 0 15 }; Typed $name; Inject 0x0D 0 250; Inject 0x24 0 250 }
    function Items { if ((GT) -match '. (\d+) items?') { [int]$Matches[1] } else { -1 } }

    Write-Host "`n[1] CBZ opens in NuViewer"
    Select-Named 'book.cbz'
    Inject 0x20 0 150
    # One NuViewer per session: when one is already running (another test, or the user's own), the gallery hands the
    # book to it instead of starting a new process, so wait for the window that shows the book rather than a new pid.
    $viewer = Wait-Until {
        Get-Process nuviewer -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Where-Object { $_.Refresh(); $_.MainWindowTitle -like '*page 1/2*' } | Select-Object -First 1
    } 15000
    Check 'NuViewer started' ($null -ne $viewer)
    if ($viewer) {
        $viewer.Refresh(); Start-Sleep -Milliseconds 700; $viewer.Refresh()
        Check 'viewer reports CBZ page 1/2' ($viewer.MainWindowTitle -like '*page 1/2*') $viewer.MainWindowTitle
    } else { Check 'viewer reports CBZ page 1/2' $false 'did not run: $viewer' }
    $done = @(Get-ChildItem (Join-Path $env:LOCALAPPDATA 'NuViewer\arc') -Recurse -Filter '.done' -ErrorAction SilentlyContinue)
    Check 'direct CBZ paging did not create an extraction cache' ($done.Count -eq 0) (($done | ForEach-Object FullName) -join ', ')
    if ($viewer -and $viewer.StartTime -ge $t0) {
        # Only close the viewer this run started: a viewer another test (or the user) already had open is not ours.
        $script:win = $viewer.MainWindowHandle; Key 0x1B 100
        Wait-Until { $viewer.Refresh(); $viewer.HasExited } 5000 | Out-Null
    }

    Write-Host "`n[2] Plain ZIP still opens as a folder"
    $script:win = $gw
    Select-Named 'plain.zip'
    Inject 0x20 0 1800
    Check 'gallery shows the ZIP as a folder with two pages' ((GT) -like '*plain.zip*' -and (Items) -eq 2) (GT)

    Write-Host "`n[3] A damaged CBZ falls back after the probe job"
    Inject 0x08 0 700
    Select-Named 'broken.cbz'
    Inject 0x20 0 2200
    Check 'damaged CBZ opens through the archive-folder fallback' ((GT) -like '*broken.cbz*' -and (Items) -eq 2) (GT)
}
finally {
    Stop-Started
    $progPrefix = [IO.Path]::GetFullPath($Dir).TrimEnd('\') + '\'
    Get-Process nuviewer,nugallery -ErrorAction SilentlyContinue | Where-Object { $_.StartTime -ge $t0 -and $_.Path -and $_.Path.StartsWith($progPrefix, [StringComparison]::OrdinalIgnoreCase) } | Stop-Process -Force -ErrorAction SilentlyContinue
    $env:NUGALLERY_STATE = $oldState; $env:NUVIEWER_SETTINGS = $oldSettings; $env:LOCALAPPDATA = $oldLocal
    Remove-Item -Recurse -Force $root,$st -ErrorAction SilentlyContinue
}
Write-Host ("`n{0} passed, {1} failed, {2} skipped" -f $script:pass, $script:fail, $script:skip)
if ($script:fail -gt 0) { exit 1 }

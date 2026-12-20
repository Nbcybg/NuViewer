# P1: the viewer puts a file (CF_HDROP) and its picture on the Windows clipboard, and takes files from it.
# Run with -STA so System.Windows.Forms.Clipboard works. Nothing here touches the real mouse / keyboard.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -AssemblyName System.Windows.Forms
$exe = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release\nuviewer.exe' } else { 'R:\cargo-target\NuViewer\release\nuviewer.exe' }
if (-not (Test-Path $exe)) { throw "missing $exe" }
$base = Join-Path $env:TEMP ("nv_clip_" + [Diagnostics.Process]::GetCurrentProcess().Id)
if (Test-Path $base) { Remove-Item $base -Recurse -Force }
New-Item -ItemType Directory $base | Out-Null
$local = Join-Path $base 'local'; New-Item -ItemType Directory $local | Out-Null
$env:LOCALAPPDATA = $local
$env:NUVIEWER_SETTINGS = Join-Path $base 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`nconfirm_delete=0`r`n" -Encoding ASCII
$a = Join-Path $base 'copy_me.png'
$b = Join-Path $base 'paste_me.png'
Make-Picture $a 64 48 4 ([System.Drawing.Color]::FromArgb(200, 30, 30))
Make-Picture $b 40 30 3 ([System.Drawing.Color]::FromArgb(20, 90, 200))

$gp = Start-Process $exe -ArgumentList @("`"$a`"", '--windowed') -PassThru
try {
    $h = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0) { $gp.MainWindowHandle } } 15000
    Check 'the viewer opened the picture' ($null -ne $h) ''
    Start-Sleep -Milliseconds 900
    [void][In]::PostMessage($h, 0x8001, [IntPtr](0x43 -bor (1 -shl 16)), [IntPtr]::Zero)  # Ctrl+C
    Start-Sleep -Milliseconds 900
    $files = [System.Windows.Forms.Clipboard]::GetFileDropList()
    $got = @()
    foreach ($f in $files) { $got += $f }
    Check 'Ctrl+C puts the file on the Windows clipboard (CF_HDROP)' (($got -join '|') -match 'copy_me\.png') ($got -join '|')
    $img = [System.Windows.Forms.Clipboard]::GetImage()
    Check 'Ctrl+C puts the picture on the clipboard too (CF_DIB)' ($null -ne $img -and $img.Width -gt 0) $(if ($img) { "$($img.Width)x$($img.Height)" } else { 'no image' })
    if ($img) { $img.Dispose() }

    # The other direction: a file copied by another program (the clipboard API, as Explorer does), pasted into the viewer.
    $coll = New-Object System.Collections.Specialized.StringCollection
    [void]$coll.Add($b)
    [System.Windows.Forms.Clipboard]::SetFileDropList($coll)
    [void][In]::PostMessage($h, 0x8001, [IntPtr](0x56 -bor (1 -shl 16)), [IntPtr]::Zero)  # Ctrl+V
    $ok = Wait-Until { $gp.Refresh(); $gp.MainWindowTitle -match 'paste_me\.png' } 8000
    Check 'Ctrl+V opens a file another program put on the clipboard' ($null -ne $ok) $gp.MainWindowTitle
} finally {
    if (-not $gp.HasExited) { Stop-Process -Id $gp.Id -Force }
    Stop-Started
    Start-Sleep -Milliseconds 300
    Remove-Item $base -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "passed $script:pass, failed $script:fail"
if ($script:fail -gt 0) { exit 1 }

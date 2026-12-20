# PDF zoom refinement: the first render is small and quick; zooming asks for a sharper background render without moving the
# page. Messages in, window pixels out (lib.ps1), so the real mouse and keyboard are never touched.
#   tools\test\e2e-document-detail.ps1 [-Exe path\to\nuviewer.exe]
param([string]$Exe)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Exe) { $Exe = Join-Path $target 'release\nuviewer.exe' }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
$script:Exe = $Exe
. (Join-Path $PSScriptRoot 'lib.ps1')

$sandbox = Join-Path $env:TEMP "nv_doc_detail_$([Diagnostics.Process]::GetCurrentProcess().Id)"
New-Item -ItemType Directory -Force $sandbox | Out-Null
$oldLong = $env:NV_RENDER_LONG
$oldSettings = $env:NUVIEWER_SETTINGS
$env:NV_RENDER_LONG = '512'
$scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$cx = [int]($scr.Width / 2); $cy = [int]($scr.Height / 2)

try {
    # Two pages, 200x100 points: red paper with a green centre marker, then blue paper with the same marker.
    $objs = @(
        '<</Type/Catalog/Pages 2 0 R>>',
        '<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>',
        '<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 5 0 R>>',
        '<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 6 0 R>>'
    )
    foreach ($fill in '1 0 0 rg', '0 0 1 rg') {
        $body = "$fill 0 0 200 100 re f 0 1 0 rg 80 40 40 20 re f"
        $objs += "<</Length $($body.Length)>>`nstream`n$body`nendstream"
    }
    $sb = New-Object System.Text.StringBuilder; [void]$sb.Append("%PDF-1.4`n"); $offs = @()
    for ($i = 0; $i -lt $objs.Count; $i++) { $offs += $sb.Length; [void]$sb.Append("$($i + 1) 0 obj`n$($objs[$i])`nendobj`n") }
    $xref = $sb.Length; [void]$sb.Append("xref`n0 $($objs.Count + 1)`n0000000000 65535 f `n")
    foreach ($o in $offs) { [void]$sb.Append(("{0:D10} 00000 n `n" -f $o)) }
    [void]$sb.Append("trailer`n<</Size $($objs.Count + 1)/Root 1 0 R>>`nstartxref`n$xref`n%%EOF`n")
    $pdf = Join-Path $sandbox 'zoom.pdf'
    [IO.File]::WriteAllBytes($pdf, [Text.Encoding]::ASCII.GetBytes($sb.ToString()))
    Use-Settings (Join-Path $sandbox 'settings.ini') "canvas = 000000`nfit_enlarge = 0`ntop_bar = false"

    Write-Host "`n[1] Small first render"
    Check 'PDF opens' (Open-Viewer $pdf)
    $initialTitle = Wait-Until { $t = Title; if ($t -match '(\d+)x(\d+)') { $t } } 10000
    $initialDims = $null
    if ($initialTitle -match '(\d+)x(\d+)') { $initialDims = @([int]$Matches[1], [int]$Matches[2]) }
    Check 'title reports the first render dimensions' ($null -ne $initialDims) (Title)
    $initialLong = if ($initialDims) { [math]::Max($initialDims[0], $initialDims[1]) } else { 0 }

    Write-Host "`n[2] Zoom requests a sharper page"
    Key 0x41 100        # A: 100% base
    Key 0x35 100        # 5: five times the base view
    $before = Green-Box $cx $cy 420
    $sharp = Wait-Until {
        $t = Title
        if ($t -match '(\d+)x(\d+)' -and [math]::Max([int]$Matches[1], [int]$Matches[2]) -gt ($initialLong * 2)) { $t }
    } 60000
    Start-Sleep -Milliseconds 250
    $after = Green-Box $cx $cy 420
    Check 'zooming rerenders the page at more than twice the first render resolution' ($null -ne $sharp) (Title)
    # The first render is deliberately coarse (NV_RENDER_LONG), so the edges of the green square are a few pixels fuzzy
    # there: the width and the height may differ a little, but the box must not move or change size like a new zoom would.
    $jump = @([math]::Abs($before[0] - $after[0]), [math]::Abs($before[1] - $after[1]))
    $centre = @([math]::Abs($before[2] - $after[2]), [math]::Abs($before[3] - $after[3]))
    Check 'the page keeps the same apparent size after the sharper texture arrives' (($jump[0] -le 8) -and ($jump[1] -le 8) -and ($centre[0] -le 4) -and ($centre[1] -le 4)) "before=$($before -join ',') after=$($after -join ',') jump=$($jump -join ',') centre=$($centre -join ',')"
    $c = Pixel $cx $cy
    Check 'the green centre marker is still under the same screen point' (($c.G -gt 180) -and ($c.R -lt 90)) "$($c.R),$($c.G),$($c.B)"

    Write-Host "`n[3] Turning the page drops the old refinement"
    Key 0x27 100
    $page2 = Wait-Until {
        $t = Title
        if ($t -like '*page 2/2*' -and $t -match '(\d+)x(\d+)' -and [math]::Max([int]$Matches[1], [int]$Matches[2]) -eq $initialLong) { $t }
    } 10000
    Check 'page 2 starts at the normal preview size, not the previous page zoom texture' ($null -ne $page2) (Title)
}
finally {
    Stop-Started
    Close-Viewer
    $env:NV_RENDER_LONG = $oldLong
    $env:NUVIEWER_SETTINGS = $oldSettings
    Remove-Item -Recurse -Force $sandbox -ErrorAction SilentlyContinue
}
Write-Host ("`n{0} passed, {1} failed, {2} skipped" -f $script:pass, $script:fail, $script:skip)
if ($script:fail -gt 0) { exit 1 }

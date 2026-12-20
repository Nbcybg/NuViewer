# Lists the programs of a folder that are still running after an e2e script (it never stops anything):
# a leftover makes the next script fail or refuse to start, so this is meant to be run after each one.
#   tools\test\check-leftovers.ps1 -Dir <folder with the programs>
# Exit code: 0 when nothing of that folder is running, 1 when something is (listed above), 2 on a bad folder.
param([Parameter(Mandatory = $true)][string]$Dir)
$full = Resolve-Path -LiteralPath $Dir -ErrorAction SilentlyContinue
if (-not $full) { Write-Host "no such folder: $Dir"; exit 2 }
$prefix = [IO.Path]::GetFullPath($full.Path).TrimEnd('\') + '\'
$left = 0
foreach ($p in @(Get-Process -ErrorAction SilentlyContinue)) {
    $path = $null
    try { $path = $p.Path } catch {}
    if (-not $path) { continue }
    if ($path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        $left++
        "{0,-6} {1,-16} {2}" -f $p.Id, $p.ProcessName, $path
    }
}
if ($left -eq 0) { "no program of $Dir is running"; exit 0 }
"$left program(s) of $Dir still running (listed above; nothing was stopped)"
exit 1

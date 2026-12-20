# NuGallery: the help page (F1). It shows the keys as a table by topic, C switches to the credits (links stay
# clickable), and while it is open no key reaches the files behind it (Delete, F2, Ctrl+X / V).
# Screenshots in English and Thai at 1280x800. Messages in, window titles and files out (never the real mouse or keyboard).
#   tools\test\e2e-gallery-help.ps1 [-Dir <folder with nugallery.exe>] [-Shots <folder for the pictures>]
param(
    [string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'debug' } else { Join-Path $PSScriptRoot '..\..\target\debug' }),
    [string]$Shots = (Join-Path $env:TEMP 'nv-gallery-help')
)
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class HelpTop {
    public delegate bool EP(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EP cb, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    // The visible top-level window of class `cls` that belongs to the process: NuViewerForm is the gallery,
    // #32770 a message box (the delete question).
    public static IntPtr Of(uint pid, string cls) { IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { var c = new StringBuilder(64); GetClassName(h, c, 64); if (c.ToString() == cls) { found = h; return false; } } return true; }, IntPtr.Zero); return found; }
}
'@
$g = Join-Path $Dir 'nugallery.exe'
if (-not (Test-Path $g)) { throw "missing $g" }
if (Get-Process nugallery -ErrorAction SilentlyContinue) { Write-Host 'a NuGallery is already running (maybe yours): close it first so the test gets its own window'; exit 2 }
New-Item -ItemType Directory -Force $Shots | Out-Null
$root = Join-Path $env:TEMP 'nug_help'
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory $root | Out-Null
for ($i = 1; $i -le 4; $i++) { Make-Picture (Join-Path $root ("pic{0}.png" -f $i)) (240 + $i * 10) 180 50 }
$st = Join-Path $env:TEMP 'nug_help_state'; New-Item -ItemType Directory $st -Force | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:NUVIEWER_SETTINGS = Join-Path $st 'settings.ini'
Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`n" -Encoding ASCII
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
$env:NUGALLERY_TEST = '1'   # the title then says whether the help is open (and which page)

function Shot([string]$file) { $b = Grab; $b.Save((Join-Path $Shots $file), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose() }
function Files { (Get-ChildItem $root -File | Sort-Object Name | ForEach-Object Name) -join ',' }

$gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
try {
    $script:win = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 25000
    Start-Sleep -Milliseconds 1200
    function GT { $gp.Refresh(); $gp.MainWindowTitle }
    function Inject([int]$vk, [int]$mods = 0, [int]$wait = 400) { [void][In]::PostMessage($script:win, 0x8001, [IntPtr]($vk -bor ($mods -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds $wait }
    function Typed([string]$s) { foreach ($c in $s.ToCharArray()) { [void][In]::PostMessage($script:win, 0x0102, [IntPtr][int]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 40 }; Start-Sleep -Milliseconds 200 }
    $before = Files
    Check 'the test folder opened with 4 pictures' ($before.Split(',').Count -eq 4) $before

    Write-Host "`n[1] F1 opens the help table"
    Inject 0x70 0 700
    Check 'the help page is open, on the keys' ((GT).Contains('HELP[open credits=false')) (GT)
    Shot 'help-en.png'

    Write-Host "`n[2] No key reaches the files behind the help"
    Inject 0x2E 0 700      # Delete
    $box = [HelpTop]::Of($gp.Id, '#32770')
    Check 'Delete shows no delete question' ($box -eq [IntPtr]::Zero)
    Check 'Delete kept the help open and the files' ((GT).Contains('HELP[open') -and (Files) -eq $before) (GT)
    Inject 0x71 0 400      # F2 opens the rename box if it is not swallowed
    Typed 'zzz'
    Inject 0x0D 0 600     # Enter would rename the focused file
    Check 'F2 + typing + Enter renamed nothing' ((Files) -eq $before) (Files)
    Inject 0x58 1 300     # Ctrl+X
    Inject 0x56 1 800     # Ctrl+V
    Check 'Ctrl+X / Ctrl+V copied nothing' ((Files) -eq $before) (Files)
    Check 'the help is still open after all of them' ((GT).Contains('HELP[open')) (GT)

    Write-Host "`n[3] C shows the credits (with their links), C again the keys"
    Inject 0x43 0 500     # C
    Check 'C switches to the credits' ((GT).Contains('HELP[open credits=true')) (GT)
    Check 'the credits keep their links' ((GT) -match 'links=([1-9]\d*)') (GT)
    Shot 'help-credits.png'
    Inject 0x43 0 500
    Check 'C goes back to the keys' ((GT).Contains('HELP[open credits=false')) (GT)
    Inject 0x1B 0 500     # Esc closes
    Check 'Esc closes the help' (-not (GT).Contains('HELP[open')) (GT)

    Write-Host "`n[4] The same page in Thai"
    if (-not $gp.HasExited) { $gp.Kill(); Start-Sleep -Milliseconds 600 }
    Stop-Started   # the next gallery is a fresh window, not the leftover of this one
    # The language files live next to the program; the test keeps its own copy so it never touches the real ones.
    $lang = Join-Path $st 'lang'; New-Item -ItemType Directory $lang -Force | Out-Null
    $th = Join-Path $PSScriptRoot '..\..\crates\nv-text\lang\th.txt'
    Copy-Item $th (Join-Path $lang 'th.txt') -Force
    # The new help lines are not merged into the language files yet: the ones written for this round are in the staging file.
    $staging = Join-Path $PSScriptRoot '..\..\docs\lang-staging\C.txt'
    if (Test-Path $staging) {
        $out = @(); $en = $null
        foreach ($line in Get-Content $staging) {
            if ($line -like 'EN: *') { $en = $line.Substring(4) }
            elseif ($line -like 'TH: *' -and $null -ne $en) { $out += "$en = $($line.Substring(4))"; $en = $null }
        }
        if ($out.Count -gt 0) { Add-Content (Join-Path $lang 'th.txt') $out -Encoding UTF8 }
    }
    $env:NUVIEWER_LANG_DIR = $lang
    Set-Content $env:NUVIEWER_SETTINGS "start_fullscreen=0`r`nlanguage = th`r`n" -Encoding ASCII
    $gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
    $script:win = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like '*NuGallery*') { $gp.MainWindowHandle } } 25000
    Start-Sleep -Milliseconds 1200
    Inject 0x70 0 700
    Check 'the Thai help page opens' ((GT).Contains('HELP[open')) (GT)
    Shot 'help-th.png'
}
finally {
    if (-not $gp.HasExited) { $gp.Kill() }
    Stop-Started
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "`n$script:pass passed, $script:fail failed, $script:skip skipped.  Pictures: $Shots"
if ($script:fail -gt 0) { exit 1 }



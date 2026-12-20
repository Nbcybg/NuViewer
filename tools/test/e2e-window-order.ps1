# The front of the window: going between NuGallery, NuViewer and NuEditor must leave the program the user asked
# for in front - not behind some other program's window - and a viewer opened from a maximized gallery must be
# maximized and draw over its whole client area (not only the top left corner at the old size).
# A test process usually does not own the foreground, so this checks the z-order (GetWindow walks), not
# GetForegroundWindow. Messages in, window titles and pixels out (never the real mouse or keyboard).
# Needs nuviewer.exe and nugallery.exe in one folder:
#   tools\test\e2e-window-order.ps1  [-Dir <that folder>]
param([string]$Dir = $(if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $PSScriptRoot '..\..\target\release' }))
. (Join-Path $PSScriptRoot 'lib.ps1')
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Z {
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
}
'@
# Suspend / resume a process, to make a program's window come up late on purpose.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Hold {
    [DllImport("ntdll.dll")] static extern int NtSuspendProcess(IntPtr h);
    [DllImport("ntdll.dll")] static extern int NtResumeProcess(IntPtr h);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    public static bool Suspend(uint pid) {
        IntPtr h = OpenProcess(0x0800, false, pid);   // PROCESS_SUSPEND_RESUME
        if (h == IntPtr.Zero) return false;
        try { return NtSuspendProcess(h) == 0; } finally { CloseHandle(h); }
    }
    public static bool Resume(uint pid) {
        IntPtr h = OpenProcess(0x0800, false, pid);
        if (h == IntPtr.Zero) return false;
        try { return NtResumeProcess(h) == 0; } finally { CloseHandle(h); }
    }
}
'@
$g = Join-Path $Dir 'nugallery.exe'; $v = Join-Path $Dir 'nuviewer.exe'
if (-not (Test-Path $g) -or -not (Test-Path $v)) { throw "missing nugallery.exe or nuviewer.exe in $Dir" }
$prefix = [IO.Path]::GetFullPath($Dir).TrimEnd('\') + '\'
# A program of this folder that is already running would get the requests meant for ours (one window answers for all).
$scriptStart = Get-Date
function Ours-Running { @(Get-Process nuviewer, nugallery -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -and $_.Path.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false } }) }
if ((Ours-Running).Count) { throw "close the NuViewer / NuGallery windows started from $Dir first (process $((Ours-Running).Id -join ', '))" }
$tag = "s2win$PID"
$root = Join-Path $env:TEMP ("s2_window_order_" + $PID)
if (Test-Path $root) { Remove-Item $root -Recurse -Force }
New-Item -ItemType Directory $root | Out-Null
$cols = @([System.Drawing.Color]::FromArgb(200,30,30),[System.Drawing.Color]::FromArgb(30,160,60),[System.Drawing.Color]::FromArgb(40,70,200))
for ($i = 1; $i -le 6; $i++) { Make-Picture (Join-Path $root ("{0}_{1:00}.png" -f $tag, $i)) 640 480 120 $cols[$i % 3] }
$st = Join-Path $env:TEMP ("s2_window_order_state_" + $PID); New-Item -ItemType Directory $st -Force | Out-Null
$env:NUGALLERY_STATE = Join-Path $st 'state.ini'; Remove-Item $env:NUGALLERY_STATE -ErrorAction SilentlyContinue
$env:LOCALAPPDATA = Join-Path $st 'local'; New-Item -ItemType Directory $env:LOCALAPPDATA -Force | Out-Null
# canvas = 204060: what is drawn around the picture. A viewer that kept its old size leaves the rest black.
Use-Settings (Join-Path $st 'settings.ini') "start_fullscreen=0`ncanvas = 204060"
$script:pids = @{}
$otherProc = $null
function Note-Process($p) { if ($p) { $script:pids["$($p.Id)"] = $p.Id } }
# A process started by the viewer is not a descendant of this script once the viewer has ended, so lib.ps1's
# Test-OwnedPid would refuse it: recognise it by its program folder and tell lib.ps1 it is ours.
function Own-ByPath($p) {
    if (-not $p) { return $false }
    $path = $null
    try { $path = $p.Path } catch { return $false }
    if (-not $path -or -not $path.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) { return $false }
    $script:ownedPids["$($p.Id)"] = $true
    return $true
}
function Viewer-Window {
    $p = Get-Process nuviewer -ErrorAction SilentlyContinue | Where-Object { -not $_.HasExited -and $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -like "*$tag*" -and (Own-ByPath $_) } | Select-Object -First 1
    if ($p) { Note-Process $p; return $p.MainWindowHandle }
    return [IntPtr]::Zero
}
function Gallery-Window {
    # The folder name in the title is unique to this run (it ends with this script's process id), so no other run's
    # gallery can be taken for ours.
    $p = Get-Process nugallery -ErrorAction SilentlyContinue | Where-Object { -not $_.HasExited -and $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -like "*s2_window_order_$PID*" -and (Own-ByPath $_) } | Select-Object -First 1
    if ($p) { Note-Process $p; return $p.MainWindowHandle }
    return [IntPtr]::Zero
}
# Is $a in front of $b? GW_HWNDNEXT walks the z-order from the top down.
function Is-Above([IntPtr]$a, [IntPtr]$b) {
    if ($a -eq [IntPtr]::Zero -or $b -eq [IntPtr]::Zero) { return $false }
    $h = $a
    for ($i = 0; $i -lt 500; $i++) {
        $h = [Z]::GetWindow($h, 2)
        if ($h -eq [IntPtr]::Zero) { return $false }
        if ($h -eq $b) { return $true }
    }
    return $false
}
function Check-Front([string]$name, [IntPtr]$front, [IntPtr[]]$behind) {
    $bad = @()
    foreach ($b in $behind) { if ($b -ne [IntPtr]::Zero -and -not (Is-Above $front $b)) { $bad += ("0x{0:X}" -f $b.ToInt64()) } }
    Check $name ($bad.Count -eq 0) ("not in front of " + ($bad -join ', '))
}
# A pixel of the client area, `dx` from its right edge and `dy` from its bottom, read from a PrintWindow of the
# whole window (client coordinates mapped onto the window bitmap).
function Client-Pixel([IntPtr]$h, [int]$dx, [int]$dy) {
    $wr = New-Object In+RECT; [void][In]::GetWindowRect($h, [ref]$wr)
    $cr = New-Object In+RECT; [void][In]::GetClientRect($h, [ref]$cr)
    $pt = New-Object In+POINT; $pt.X = 0; $pt.Y = 0; [void][In]::ClientToScreen($h, [ref]$pt)
    $bmp = New-Object System.Drawing.Bitmap ($wr.R - $wr.L), ($wr.B - $wr.T)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp); $dc = $gfx.GetHdc()
    [void][In]::PrintWindow($h, $dc, 2); $gfx.ReleaseHdc($dc); $gfx.Dispose()
    $x = ($pt.X - $wr.L) + ($cr.R - $cr.L) - $dx
    $y = ($pt.Y - $wr.T) + ($cr.B - $cr.T) - $dy
    $c = $bmp.GetPixel($x, $y)
    $bmp.Dispose()
    return $c
}
function Check-Canvas([string]$name, [IntPtr]$h) {
    if ($h -eq [IntPtr]::Zero) { Check $name $false 'no window'; return }
    # canvas = 204060: RGB(32, 64, 96). A little tolerance for the round trip through the GPU and the compositor.
    $ok = $false; $detail = ''
    $deadline = (Get-Date).AddSeconds(8)
    while ((Get-Date) -lt $deadline) {
        $ok = $true; $detail = ''
        foreach ($p in @(@(8, 8), @(8, 60), @(60, 8))) {
            $c = Client-Pixel $h $p[0] $p[1]
            $detail += " ($($c.R),$($c.G),$($c.B))"
            if (-not ((InRange $c.R 12 52) -and (InRange $c.G 44 84) -and (InRange $c.B 76 116))) { $ok = $false }
        }
        if ($ok) { break }
        Start-Sleep -Milliseconds 300
    }
    Check $name $ok $detail
}
function Open-From-Gallery([IntPtr]$gw, [int]$pick = 0x24) {
    # Home / End pick the first / last picture whatever the size of the window is (a click could hit an empty place).
    $script:win = $gw
    Key $pick 200
    Key 0x20 100     # Space = view
}
function Title-Of([IntPtr]$h) { (Get-Process nuviewer -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -eq $h } | Select-Object -First 1).MainWindowTitle }
# Open another picture in the gallery while viewer $v is running, and wait until that viewer shows it. A click posted
# to a busy gallery can get lost, so it is asked a second time; $false = the viewer never got a request, and then its
# place in the window order says nothing.
function Ask-Running-Viewer([IntPtr]$gw, [IntPtr]$v, [string]$name) {
    $was = Title-Of $v
    $got = $null
    foreach ($pick in 0x23, 0x24) {
        Open-From-Gallery $gw $pick
        $got = Wait-Until { $t = Title-Of $v; if ($t -and $t -ne $was) { $t } } 4000
        if ($got) { break }
    }
    Check "$name - the running viewer got the other picture" ([bool]$got) $was
    Start-Sleep -Milliseconds 500
    return [bool]$got
}
function Put-Other-Under([IntPtr]$v) {
    # The other program's window right above the gallery and under the viewer.
    [void][Z]::SetWindowPos($otherHandle, $v, 0, 0, 0, 0, 0x0013)   # SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE
}
# G from a viewer with no gallery running, with the new gallery held for a moment so its window comes up late
# (a cold disk does that too): the viewer must wait for it and hand the front over instead of leaving it
# behind the other program.
function Start-Slow-Gallery([int]$ms = 1200) {
    $before = @(Get-Process nugallery -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
    $script:win = $vw
    Key 0x47 0
    $p = Wait-Until {
        Get-Process nugallery -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id -and $_.MainWindowHandle -eq 0 -and (Own-ByPath $_) } | Select-Object -First 1
    } 3000
    if ($p) {
        Note-Process $p
        if ([Hold]::Suspend($p.Id)) {
            $p.Refresh()
            if ($p.MainWindowHandle -eq 0) { Start-Sleep -Milliseconds $ms }   # only while it has no window yet
            [void][Hold]::Resume($p.Id)
        }
    }
    return $p
}
try {
    # A plain window of "another program": its own process, shown normally (so Windows can activate it), not topmost.
    $otherCode = @'
Add-Type -AssemblyName System.Windows.Forms
$f = New-Object System.Windows.Forms.Form
$f.Text = 'Other program'
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(60, 60)
$f.Size = New-Object System.Drawing.Size(420, 300)
[System.Windows.Forms.Application]::Run($f)
'@
    $otherProc = Start-Process powershell -ArgumentList @('-NoProfile', '-STA', '-WindowStyle', 'Hidden', '-EncodedCommand', [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($otherCode))) -PassThru
    Note-Process $otherProc
    $otherHandle = Wait-Until { $otherProc.Refresh(); if ($otherProc.MainWindowHandle -ne 0) { $otherProc.MainWindowHandle } } 10000
    Check 'the other program has its own window' ($otherHandle -ne [IntPtr]::Zero)

    # ---- gallery -> viewer, and back by every way out ------------------------------------------------
    $gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
    Note-Process $gp
    $gw = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like "*s2_window_order_$PID*") { $gp.MainWindowHandle } } 15000
    Start-Sleep -Milliseconds 1200
    Check 'the gallery is up' ($gw -ne [IntPtr]::Zero)

    foreach ($way in @(@('Esc', 0x1B), @('close box', 0x0010), @('G', 0x47))) {
        $name = $way[0]; $code = $way[1]
        Open-From-Gallery $gw
        $vw = Wait-Until { $h = Viewer-Window; if ($h -ne [IntPtr]::Zero) { $h } } 12000
        Check "$name : the gallery opened the viewer" ($vw -ne [IntPtr]::Zero)
        if ($vw -eq [IntPtr]::Zero) { continue }
        Start-Sleep -Milliseconds 700
        Start-Sleep -Milliseconds 1
        Check-Front "$name : the viewer is in front of the gallery and of the other program" $vw @($gw, $otherHandle)
        Put-Other-Under $vw
        Check "$name : setup - the other program is under the viewer" (Is-Above $vw $otherHandle)
        $script:win = $vw
        if ($code -eq 0x47 -or $code -eq 0x1B) {
            Key $code 200   # Esc and G are keys; only the close box is a window message
        } else {
            [void][In]::PostMessage($vw, $code, [IntPtr]::Zero, [IntPtr]::Zero)
        }
        Check "$name : the viewer closed" ($null -ne (Wait-Until { -not [Z]::IsWindow($vw) } 8000))
        Start-Sleep -Milliseconds 1200
        Check-Front "$name : the gallery took the front" $gw @($otherHandle)
    }

    # ---- gallery opens the viewer again while one is already running ---------------------------------
    Open-From-Gallery $gw
    $vw = Wait-Until { $h = Viewer-Window; if ($h -ne [IntPtr]::Zero) { $h } } 12000
    Check 'a viewer is open again' ($vw -ne [IntPtr]::Zero)
    Start-Sleep -Milliseconds 700
    Put-Other-Under $vw
    if (Ask-Running-Viewer $gw $vw 'in front') {
        Check-Front 'the running viewer is brought to the front' $vw @($gw, $otherHandle)
    }
    $script:win = $vw
    Key 0x1B 200
    Wait-Until { -not [Z]::IsWindow($vw) } 8000 | Out-Null
    Start-Sleep -Milliseconds 1000

    # ---- the viewer is running and behind: the gallery started after it owns the foreground ------------
    [void][In]::PostMessage($gw, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)   # close the gallery
    Wait-Until { $gp.Refresh(); $gp.HasExited } 8000 | Out-Null
    Wait-Until { (Viewer-Window) -eq [IntPtr]::Zero } 5000 | Out-Null
    Stop-Started -Folder $Dir   # nothing of this run left, so the next part finds only its own windows
    # not --new-window: such a viewer takes no requests, the gallery would start another one
    $vp = Start-Process $v -ArgumentList @("`"$root\${tag}_02.png`"", '--windowed') -PassThru
    Note-Process $vp
    $vw = Wait-Until { $vp.Refresh(); if ($vp.MainWindowHandle -ne 0 -and $vp.MainWindowTitle -like "*$tag*") { $vp.MainWindowHandle } } 12000
    Check 'the viewer is up first' ($vw -ne [IntPtr]::Zero)
    $gp = Start-Process $g -ArgumentList @("`"$root`"", '--windowed', '--new-window') -PassThru
    Note-Process $gp
    $gw = Wait-Until { $gp.Refresh(); if ($gp.MainWindowHandle -ne 0 -and $gp.MainWindowTitle -like "*s2_window_order_$PID*") { $gp.MainWindowHandle } } 15000
    Start-Sleep -Milliseconds 1200
    Check 'the gallery is up (started second)' ($gw -ne [IntPtr]::Zero)
    # gallery (front), other, viewer (back)
    [void][Z]::SetWindowPos($otherHandle, $gw, 0, 0, 0, 0, 0x13)
    [void][Z]::SetWindowPos($vw, $otherHandle, 0, 0, 0, 0, 0x13)
    Check 'setup - the other program is between the gallery and the viewer' ((Is-Above $gw $otherHandle) -and (Is-Above $otherHandle $vw))
    if (Ask-Running-Viewer $gw $vw 'behind') {
        Check-Front 'the viewer that was behind comes in front of both' $vw @($gw, $otherHandle)
    }

    # ---- the same with the viewer holding the foreground while the other program is above it -----------
    [void][Z]::SetForegroundWindow($vw)
    Start-Sleep -Milliseconds 300
    if ([Z]::GetForegroundWindow() -eq $vw) {
        # Windows refuses to lift a background window over the foreground one, but lets the foreground one be put lower.
        [void][Z]::SetWindowPos($vw, $otherHandle, 0, 0, 0, 0, 0x13)
        if (Is-Above $otherHandle $vw) {
            if (Ask-Running-Viewer $gw $vw 'covered') {
                Check 'a viewer that has the foreground but is covered raises itself' (Is-Above $vw $otherHandle)
            }
        } else {
            Skip 'a viewer that has the foreground but is covered raises itself' 'Windows kept the viewer above'
        }
    } else {
        Skip 'a viewer that has the foreground but is covered raises itself' 'the test process could not take the foreground'
    }
    $script:win = $vw
    Key 0x1B 200
    Wait-Until { -not [Z]::IsWindow($vw) } 8000 | Out-Null
    Start-Sleep -Milliseconds 800

    # ---- a standalone viewer: G starts the gallery in front of it --------------------------------------
    [void][In]::PostMessage($gw, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)   # close the gallery
    Wait-Until { $gp.Refresh(); $gp.HasExited } 8000 | Out-Null
    Wait-Until { (Viewer-Window) -eq [IntPtr]::Zero } 5000 | Out-Null
    Stop-Started -Folder $Dir
    $vp = Start-Process $v -ArgumentList @("`"$root\${tag}_01.png`"", '--new-window') -PassThru
    Note-Process $vp
    $vw = Wait-Until { $vp.Refresh(); if ($vp.MainWindowHandle -ne 0 -and $vp.MainWindowTitle -like "*$tag*") { $vp.MainWindowHandle } } 12000
    Check 'the standalone viewer is up' ($vw -ne [IntPtr]::Zero)
    Start-Sleep -Milliseconds 800
    Check-Front 'the standalone viewer is in front of the other program' $vw @($otherHandle)
    Put-Other-Under $vw
    $slow = Start-Slow-Gallery 1200
    if (-not $slow) { Skip 'the gallery start was slowed down' 'its window was there before it could be held' }
    Check 'G closed the standalone viewer' ($null -ne (Wait-Until { -not [Z]::IsWindow($vw) } 10000))
    $gw = Wait-Until { $h = Gallery-Window; if ($h -ne [IntPtr]::Zero) { $h } } 10000
    Check 'the gallery was started' ($gw -ne [IntPtr]::Zero)
    Start-Sleep -Milliseconds 1200
    Check-Front 'the started gallery is in front of the other program, even after a slow start' $gw @($otherHandle)

    # ---- a viewer opened from a maximized gallery is maximized and fills its client area ---------------
    if ($gw -ne [IntPtr]::Zero) {
        [void][In]::PostMessage($gw, 0x0112, [IntPtr]0xF030, [IntPtr]::Zero)   # WM_SYSCOMMAND, SC_MAXIMIZE
        Check 'the gallery is maximized' ($null -ne (Wait-Until { [Z]::IsZoomed($gw) } 5000))
        # A maximize done by message need not pass through the move/size loop that writes the window state the
        # viewer that follows reads: tell it the move is over.
        [void][In]::PostMessage($gw, 0x0232, [IntPtr]::Zero, [IntPtr]::Zero)   # WM_EXITSIZEMOVE
        Start-Sleep -Milliseconds 500
        Open-From-Gallery $gw
        $vw = Wait-Until { $h = Viewer-Window; if ($h -ne [IntPtr]::Zero) { $h } } 12000
        Check 'the viewer opened from the maximized gallery is maximized' ($null -ne (Wait-Until { [Z]::IsZoomed($vw) } 8000))
        Check-Canvas 'and it draws over its whole client area (not only the top left)' $vw
        # And again: maximized viewer -> G -> gallery -> viewer.
        $script:win = $vw
        Key 0x47 200
        Check 'G closed the maximized viewer' ($null -ne (Wait-Until { -not [Z]::IsWindow($vw) } 10000))
        Start-Sleep -Milliseconds 1200
        Open-From-Gallery $gw
        $vw = Wait-Until { $h = Viewer-Window; if ($h -ne [IntPtr]::Zero) { $h } } 12000
        Check 'the next viewer is maximized too' ($null -ne (Wait-Until { [Z]::IsZoomed($vw) } 8000))
        Check-Canvas 'and it draws over its whole client area too' $vw
    } else { Check 'the gallery is maximized' $false 'did not run: $gw -ne [IntPtr]::Zero' }
}
finally {
    foreach ($id in @($script:pids.Keys)) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    # Also what a program started on its own and this script never saw a window of (an error in between).
    foreach ($p in Ours-Running) { if ($p.StartTime -ge $scriptStart) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
    Stop-Started -Folder $Dir
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $st -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "pass=$script:pass fail=$script:fail"
if ($script:fail -gt 0) { exit 1 }

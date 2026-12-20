param([string]$Exe, [string]$Out, [string]$Work)
. (Join-Path $PSScriptRoot 'job.ps1')   # every program this script starts is closed when it ends
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Drawing; using System.Drawing.Imaging; using System.Text;
public class T4 {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public struct RECT { public int L, T, R, B; }
  public static IntPtr Find(uint pid) { IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h) && GetWindowTextLength(h) > 0) { found = h; return false; } return true; }, IntPtr.Zero); return found; }
  public static string Title(IntPtr h) { var sb = new StringBuilder(400); GetWindowText(h, sb, 400); return sb.ToString(); }
  public static void Shot(IntPtr h, string path) { RECT r; GetWindowRect(h, out r); int w = r.R - r.L, hg = r.B - r.T;
    using (Bitmap bmp = new Bitmap(w, hg)) { using (Graphics g = Graphics.FromImage(bmp)) { IntPtr dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); } bmp.Save(path, ImageFormat.Png); } }
}
"@ -ReferencedAssemblies System.Drawing
[void][T4]::SetProcessDPIAware()
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force -Path $Work, $Out | Out-Null
$env:NUVIEWER_SETTINGS = Join-Path $Work 'settings.ini'
Set-Content -Path $env:NUVIEWER_SETTINGS -Value "fit_enlarge = 0`nsidebar = 0`nconfirm_delete = 0`nplay_loop = 1" -Encoding ASCII
$env:NUVIEWER_TEST = '1'
$names = @('eye_l','eye_r','arm_front_sleeve_highlight_overlay_02','arm_front_sleeve_highlight_overlay_01','head','body','tail','arm_back','glow_soft','shadow') + (1..16 | ForEach-Object { 'part_{0:00}' -f $_ })
$n = $names.Count
$bmp = New-Object System.Drawing.Bitmap 8, 8, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::FromArgb(255, 255, 160, 0)); $g.Dispose()
$bmp.Save((Join-Path $Work 'rig.png'), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
Set-Content -Path (Join-Path $Work 'rig.atlas') -Value "rig.png`nsize:8,8`nfilter:Linear,Linear`npma:false`nbox`nbounds:0,0,8,8`n" -Encoding ASCII
$slots = (0..($n-1) | ForEach-Object { '{"name":"' + $names[$_] + '","bone":"root","attachment":"box"}' }) -join ','
$att = (0..($n-1) | ForEach-Object { '"' + $names[$_] + '":{"box":{"width":40,"height":40,"x":' + (($_ % 7) * 20 - 60) + ',"y":' + (($_ % 5) * 20 - 40) + '}}' }) -join ','
$json = '{"skeleton":{"hash":"x","spine":"4.1.24","x":-150,"y":-150,"width":300,"height":300,"fps":30},"bones":[{"name":"root"}],"slots":[' + $slots + '],"skins":[{"name":"default","attachments":{' + $att + '}},{"name":"alt","attachments":{}}],"animations":{"idle":{"bones":{"root":{"rotate":[{"time":0,"value":0},{"time":1,"value":10},{"time":2,"value":0}]}}},"walk":{"bones":{"root":{"rotate":[{"time":0,"value":0},{"time":0.5,"value":20}]}}}}}'
Set-Content -Path (Join-Path $Work 'rig.json') -Value $json -Encoding ASCII

$p = Start-Process $Exe -ArgumentList "`"$(Join-Path $Work 'rig.json')`"", '--windowed', '--new-window' -PassThru
Start-Sleep -Milliseconds 3000
$h = [T4]::Find([uint32]$p.Id)
if ($h -eq [IntPtr]::Zero) { "NO WINDOW"; Stop-Started; exit 1 }
function Pack($x, $y) { [IntPtr]([int](([int]$y -shl 16) -bor ([int]$x -band 0xFFFF))) }
function Click($x, $y) { $lp = Pack $x $y; [void][T4]::PostMessage($h, 0x0200, [IntPtr]0, $lp); Start-Sleep -Milliseconds 120; [void][T4]::PostMessage($h, 0x0201, [IntPtr]1, $lp); Start-Sleep -Milliseconds 120; [void][T4]::PostMessage($h, 0x0202, [IntPtr]0, $lp); Start-Sleep -Milliseconds 500 }
function Geo { $t = [T4]::Title($h); if ($t -match 'panel=(\d+),(\d+),(\d+),(\d+) list=(\d+),(\d+),(\d+),(\d+) row_h=([\d.]+) rows=(\d+) shown=(\d+)') { [pscustomobject]@{ p = @([int]$Matches[1], [int]$Matches[2], [int]$Matches[3], [int]$Matches[4]); l = @([int]$Matches[5], [int]$Matches[6], [int]$Matches[7], [int]$Matches[8]); rowh = [double]$Matches[9]; rows = [int]$Matches[10]; shown = [int]$Matches[11]; title = $t } } else { $null } }
$res = @()
function Check($name, $ok, $detail) { $script:res += ("{0}  {1}  {2}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $name, $detail) }

# open the panel (Ctrl+L)
[void][T4]::PostMessage($h, 0x8001, [IntPtr](0x4C -bor (1 -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds 1200
$g0 = Geo
if (-not $g0) { "no panel: " + [T4]::Title($h); Stop-Process -Id $p.Id -Force; Stop-Started; exit 1 }
$d = ($g0.p[2] - $g0.p[0]) / 340.0
Check 'panel opens with all slots shown' ($g0.shown -eq $n) "shown=$($g0.shown) rows=$($g0.rows) d=$d"
$py = $g0.p[1] + 48 * $d; $filterBottom = $py + 68 * $d; $by = $filterBottom + 8 * $d
$l = $g0.p[0] + 12 * $d; $r = $g0.p[2] - 12 * $d
# Hide all (second icon button), Show all (first), Reset (right)
Click ($l + 38 * $d + 16 * $d) ($by + 16 * $d)
Check 'Hide all' ((Geo).shown -eq 0) "shown=$((Geo).shown)"
Click ($l + 16 * $d) ($by + 16 * $d)
Check 'Show all' ((Geo).shown -eq $n) "shown=$((Geo).shown)"
# click an eye: first row's eye switches it off
$list = (Geo).l
$eyeX = $list[0] + 16 * $d + 12 * $d; $rowY = $list[1] + 15 * $d
Click $eyeX $rowY
Check 'eye toggles a row' ((Geo).shown -eq ($n - 1)) "shown=$((Geo).shown)"
Click ($r - 16 * $d) ($by + 16 * $d)
Check 'Reset brings it back' ((Geo).shown -eq $n) "shown=$((Geo).shown)"
# type an opacity: number box of row 2 (index 1)
$numX = $list[2] - 28 * $d; $row1Y = $list[1] + 30 * $d + 15 * $d
Click $numX $row1Y
foreach ($c in '5', '0') { [void][T4]::PostMessage($h, 0x0102, [IntPtr][int][char]$c, [IntPtr]::Zero); Start-Sleep -Milliseconds 150 }
[T4]::Shot($h, (Join-Path $Out 'v4-typing.png'))
[void][T4]::PostMessage($h, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero); Start-Sleep -Milliseconds 600
# scroll bar: click low in the track
$trackX = $list[2] + 8 * $d
Click $trackX ($list[3] - 20 * $d)
Start-Sleep -Milliseconds 400
[T4]::Shot($h, (Join-Path $Out 'v4-scrolled.png'))
# hover a button: tooltip
$lp = Pack ($l + 16 * $d) ($by + 16 * $d); [void][T4]::PostMessage($h, 0x0200, [IntPtr]0, $lp); Start-Sleep -Milliseconds 500
[T4]::Shot($h, (Join-Path $Out 'v4-tip.png'))
$res
Stop-Process -Id $p.Id -Force
Stop-Started

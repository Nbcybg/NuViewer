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
  [DllImport("user32.dll", EntryPoint="GetClassNameW", CharSet=CharSet.Unicode)] public static extern int GetCls(IntPtr h, StringBuilder s, int n);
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

Add-Type -AssemblyName System.Windows.Forms
[void][T4]::PostMessage($h, 0x8001, [IntPtr](0x4C -bor (1 -shl 16)), [IntPtr]::Zero); Start-Sleep -Milliseconds 1200
$g0 = Geo; $d = ($g0.p[2] - $g0.p[0]) / 340.0
$l = $g0.p[0] + 12 * $d; $r = $g0.p[2] - 12 * $d; $py = $g0.p[1] + 48 * $d; $half = ($r - $l - 8 * $d) / 2
function FindMenuRect { $script:mr = $null; $cb = [T4+EnumProc]{ param($hw, $lp) $sb = New-Object System.Text.StringBuilder 64; [void][T4]::GetCls($hw, $sb, 64); if ($sb.ToString() -eq '#32768' -and [T4]::IsWindowVisible($hw)) { $rc = New-Object T4+RECT; [void][T4]::GetWindowRect($hw, [ref]$rc); $script:mr = $rc; return $false }; return $true }; [void][T4]::EnumWindows($cb, [IntPtr]::Zero); $script:mr }
function ScreenShot($path) {
  $rc = New-Object T4+RECT; [void][T4]::GetWindowRect($h, [ref]$rc)
  $bmp = New-Object System.Drawing.Bitmap ($rc.R - $rc.L), ($rc.B - $rc.T); $gr = [System.Drawing.Graphics]::FromImage($bmp); $dc = $gr.GetHdc(); [void][T4]::PrintWindow($h, $dc, 2); $gr.ReleaseHdc($dc)
  $m = FindMenuRect
  if ($m) { $mb = New-Object System.Drawing.Bitmap ($m.R - $m.L), ($m.B - $m.T); $g2 = [System.Drawing.Graphics]::FromImage($mb); $g2.CopyFromScreen($m.L, $m.T, 0, 0, $mb.Size); $g2.Dispose(); $gr.DrawImage($mb, $m.L - $rc.L, $m.T - $rc.T); $mb.Dispose(); $script:lastMenu = "menu {0}x{1} at {2},{3}" -f ($m.R - $m.L), ($m.B - $m.T), ($m.L - $rc.L), ($m.T - $rc.T) } else { $script:lastMenu = 'no menu' }
  $bmp.Save($path); $gr.Dispose(); $bmp.Dispose(); Write-Output "$([IO.Path]::GetFileName($path)): $script:lastMenu"
}# --- Animation list ---
Click ($l + $half / 2) ($py + 16 * $d)   # the box (the click blocks until the menu closes, so it is posted, not waited for)
Start-Sleep -Milliseconds 900
ScreenShot (Join-Path $Out 'dd-anim-open.png')
foreach ($vk in 0x28, 0x28, 0x0D) { [void][T4]::PostMessage($h, 0x0100, [IntPtr]$vk, [IntPtr]::Zero); Start-Sleep -Milliseconds 300 }
Start-Sleep -Milliseconds 800
ScreenShot (Join-Path $Out 'dd-anim-chosen.png')
# --- Skin list ---
Click ($l + $half + 8 * $d + $half / 2) ($py + 16 * $d)
Start-Sleep -Milliseconds 900
ScreenShot (Join-Path $Out 'dd-skin-open.png')
foreach ($vk in 0x28, 0x28, 0x0D) { [void][T4]::PostMessage($h, 0x0100, [IntPtr]$vk, [IntPtr]::Zero); Start-Sleep -Milliseconds 300 }
Start-Sleep -Milliseconds 800
ScreenShot (Join-Path $Out 'dd-skin-chosen.png')
Stop-Process -Id $p.Id -Force
Stop-Started
'dropdown test done'
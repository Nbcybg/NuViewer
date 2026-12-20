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
Add-Type -AssemblyName System.IO.Compression.FileSystem
$ora = Join-Path $Work 'doc.ora'; if (Test-Path $ora) { Remove-Item $ora -Force }
$lay = @(@('Background colour',255,'#3A6FB0'),@('arm_front_sleeve_highlight_overlay_02',200,'#F5EAD9'),@('Shadow',120,'#101010'),@('Highlights',255,'#FFD27F'))
$zip = [System.IO.Compression.ZipFile]::Open($ora, 'Create')
$e = $zip.CreateEntry('mimetype', 'NoCompression'); $w = New-Object IO.StreamWriter($e.Open()); $w.Write('image/openraster'); $w.Dispose()
$stack = '<?xml version="1.0"?><image w="400" h="300"><stack>'
for ($k = $lay.Count - 1; $k -ge 0; $k--) {
  $bmp = New-Object System.Drawing.Bitmap 400, 300, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb); $g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::Transparent)
  $br = New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($lay[$k][2]))
  if ($k -eq 0) { $g.FillRectangle($br, 0, 0, 400, 300) } else { $g.FillEllipse($br, 40 + $k * 50, 40 + $k * 20, 180, 150) }
  $g.Dispose(); $ms = New-Object IO.MemoryStream; $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
  $ent = $zip.CreateEntry("data/l$k.png"); $s = $ent.Open(); $b = $ms.ToArray(); $s.Write($b, 0, $b.Length); $s.Dispose()
  $stack += '<layer name="' + $lay[$k][0] + '" src="data/l' + $k + '.png" x="0" y="0" opacity="' + ($lay[$k][1] / 255.0).ToString('0.00', [Globalization.CultureInfo]::InvariantCulture) + '" visibility="visible"/>'
}
$stack += '</stack></image>'
$e = $zip.CreateEntry('stack.xml'); $w = New-Object IO.StreamWriter($e.Open()); $w.Write($stack); $w.Dispose()
$zip.Dispose()
$n = 4
$p = Start-Process $Exe -ArgumentList "`"$ora`"", '--windowed', '--new-window' -PassThru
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
$by = $g0.p[1] + 48 * $d + 28 * $d + 8 * $d
$l = $g0.p[0] + 12 * $d; $r = $g0.p[2] - 12 * $d
# Hide all (second icon button), Show all (first), Reset (right)
Click ($l + 38 * $d + 16 * $d) ($by + 16 * $d)
Start-Sleep -Milliseconds 1200; Check 'Hide all' ((Geo).shown -eq 0) ([T4]::Title($h))
Click ($l + 16 * $d) ($by + 16 * $d)
Check 'Show all' ((Geo).shown -eq $n) "shown=$((Geo).shown)"
# click an eye: first row's eye switches it off
$list = (Geo).l
$eyeX = $list[0] + 16 * $d + 12 * $d; $rowY = $list[1] + 15 * $d
Click $eyeX $rowY
Check 'eye toggles a row' ((Geo).shown -eq ($n - 1)) "shown=$((Geo).shown)"
Click ($r - 16 * $d) ($by + 16 * $d)
Check 'Reset brings it back' ((Geo).shown -eq $n) "shown=$((Geo).shown)"
[T4]::Shot($h, (Join-Path $Out 'doc-panel.png'))
$res
Stop-Process -Id $p.Id -Force
Stop-Started
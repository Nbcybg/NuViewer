# Rebuilds the table rows of formats.html from formats.csv (a copy of ../docs/formats.csv).
# Run:  powershell -ExecutionPolicy Bypass -File website\build-formats.ps1
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$csv  = Join-Path $here 'formats.csv'
$page = Join-Path $here 'formats.html'
$utf8 = New-Object System.Text.UTF8Encoding $false

Copy-Item (Join-Path $here '..\docs\formats.csv') $csv -Force -ErrorAction SilentlyContinue

function Esc([string]$s) { [System.Net.WebUtility]::HtmlEncode($s) }
function Linkify([string]$s) {
  $e = Esc $s
  [regex]::Replace($e, 'https?://[^\s,;)<]+', { param($m) '<a href="' + $m.Value + '" rel="noopener">' + ($m.Value -replace '^https?://(www\.)?', '') + '</a>' })
}
function ShowKey([string]$s) {
  switch -Wildcard ($s) {
    'Picture'                       { 'picture' }
    'Animated picture'              { 'picture' }
    'Pages'                         { 'picture' }
    'The picture stored inside*'    { 'preview' }
    'Information card*'             { 'card' }
    'Plays*'                        { 'play' }
    '3D view*'                      { '3d' }
    default                         { 'picture' }
  }
}

$rows = Import-Csv $csv -Encoding UTF8 | Sort-Object { $_.Extension.ToLowerInvariant() }
$sb = New-Object System.Text.StringBuilder
foreach ($r in $rows) {
  $addon = $r.'Add-on needed (and where to get it)'
  $note  = $r.Notes
  $parts = @()
  if ($addon) { $parts += '<span class="need">Needs</span> ' + (Linkify $addon) }
  if ($note)  { $parts += (Esc $note) }
  $q = ($r.Extension + ' ' + $r.'Full format name' + ' ' + $r.Type + ' ' + $addon + ' ' + $note).ToLowerInvariant().TrimStart('.')
  $null = $sb.AppendLine('<tr data-show="' + (ShowKey $r.'How NuViewer shows it') + '" data-addon="' + $(if ($addon) { 1 } else { 0 }) + '" data-q="' + (Esc $q) + '">' +
    '<td class="ext">' + (Esc $r.Extension) + '</td>' +
    '<td class="name">' + (Esc $r.'Full format name') + '</td>' +
    '<td class="type">' + (Esc $r.Type) + '</td>' +
    '<td class="shown">' + (Esc $r.'How NuViewer shows it') + '</td>' +
    '<td class="note">' + ($parts -join '. ') + '</td></tr>')
}

$html = [IO.File]::ReadAllText($page, [Text.Encoding]::UTF8)
$new  = [regex]::Replace($html, '(?s)<!--rows-->.*?<!--/rows-->', { '<!--rows-->' + [Environment]::NewLine + $sb.ToString() + '<!--/rows-->' })
[IO.File]::WriteAllText($page, $new, $utf8)
"Wrote $($rows.Count) rows"

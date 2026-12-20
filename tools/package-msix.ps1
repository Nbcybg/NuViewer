# Builds the Microsoft Store package (MSIX) of NuViewer from the release programs:
#   dist\NuViewer-<version>-x64.msix        (or ...-x64-TEST.msix, see below)
#   tools\package-msix.ps1                  (output in .\dist, programs from target\release)
#   tools\package-msix.ps1 -Build           (cargo release build first)
#   tools\package-msix.ps1 -SelfTest        (only check the Store version rule and the FORMATS parser, see below)
#
# Identity values (Name, Publisher, PublisherDisplayName) come from Partner Center. Put them in
# tools\msix\identity.json (see identity.example.json) or pass -IdentityName / -Publisher /
# -PublisherDisplayName. While any of them is missing the script uses clear placeholder test values,
# names the package ...-TEST.msix and says it can't be submitted.
#
# Store version: the Store wants a.b.c.0 with a >= 1 (see docs\store.md for the whole rule):
#   a = Cargo major + 1, b = Cargo minor, c = Cargo patch * 100 + pre-release rank, d = 0
#   rank: alphaN = N, betaN = 40 + N, rcN = 80 + N, final = 99.  0.10.0-alpha1 -> 1.10.1.0
# -PackageVersion overrides it (4 parts, each 0..65535; the Store needs the first part >= 1 and
# the last part 0).
#
# Contents: the six programs, lang\, README/LICENSE/CHANGELOG, docs\ (the portable package's pages,
# plus privacy.md, minus INSTALL.md), gphoto2\ and the AI upscale engine (+ NOTICE) when they are
# there. NOT in it: Zadig (nor its NOTICE), portable.txt, the *.cmd helpers, INSTALL.md, the setup.
# The script checks all of that before packing.
#
# Needs the Windows SDK (makeappx.exe, makepri.exe; found like package.ps1 finds signtool.exe).
# The package is not signed here: the Store signs what is uploaded, a local test install needs
# Developer Mode or a certificate (docs\store.md).
param(
    [string]$IdentityName,
    [string]$Publisher,
    [string]$PublisherDisplayName,
    [string]$PackageVersion,
    [string]$OutDir = (Join-Path $PSScriptRoot '..\dist'),
    [string]$BinDir,
    [switch]$Build,
    [switch]$NoEngine,
    [switch]$WithoutRemacri,
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$msixDir = Join-Path $PSScriptRoot 'msix'

# ---------------------------------------------------------------------------------------------
# The Store version rule
# ---------------------------------------------------------------------------------------------
# Maps a Cargo version to the Store's four part version. The rule always grows with later versions:
#   * 0.x releases map to 1.x, 1.x to 2.x and so on, so 1.0.0 comes after every 0.x release;
#   * within one Cargo version alphaN < betaN < rcN < final;
#   * a later Cargo version is always higher, because part 3 is patch * 100 + rank and rank < 100.
# Limits: part 3 must stay under 65536, so the Cargo patch number can be at most 654.
function ConvertTo-PackageVersion([string]$AppVersion) {
    $m = [regex]::Match($AppVersion, '^(?<maj>\d+)\.(?<min>\d+)\.(?<pat>\d+)(?:-(?<pre>[0-9A-Za-z.]+))?$')
    if (-not $m.Success) { throw "can't read the version '$AppVersion' (expected e.g. 0.10.0-alpha1)" }
    $pre = $m.Groups['pre'].Value
    if (-not $pre) {
        $rank = 99
    } else {
        $p = [regex]::Match($pre, '^(alpha|beta|rc)\.?(\d*)$')
        if (-not $p.Success) { throw "unknown pre-release '$pre' in '$AppVersion' (expected alphaN, betaN or rcN)" }
        $n = if ($p.Groups[2].Value) { [int]$p.Groups[2].Value } else { 1 }
        switch ($p.Groups[1].Value) {
            'alpha' { if ($n -lt 1 -or $n -gt 30) { throw "alpha number $n in '$AppVersion' is outside 1..30" }; $rank = $n }
            'beta'  { if ($n -lt 1 -or $n -gt 30) { throw "beta number $n in '$AppVersion' is outside 1..30" };  $rank = 40 + $n }
            'rc'    { if ($n -lt 1 -or $n -gt 9)  { throw "rc number $n in '$AppVersion' is outside 1..9" };    $rank = 80 + $n }
        }
    }
    $major = [int]$m.Groups['maj'].Value
    $minor = [int]$m.Groups['min'].Value
    $patch = [int]$m.Groups['pat'].Value
    $parts = @(($major + 1), $minor, ($patch * 100 + $rank), 0)
    foreach ($part in $parts) {
        if ($part -lt 0 -or $part -gt 65535) { throw "Store version part $part of '$AppVersion' is outside 0..65535: that version is too high for a 4-part Store version" }
    }
    $parts -join '.'
}

# A -PackageVersion / identity.json value: four numbers, each 0..65535.
function Assert-PackageVersion([string]$Version) {
    if ($Version -notmatch '^\d+\.\d+\.\d+\.\d+$') { throw "-PackageVersion '$Version' is not a.b.c.d (four numbers)" }
    foreach ($part in $Version.Split('.')) {
        if ([int]$part -gt 65535) { throw "-PackageVersion '$Version': part $part is above 65535" }
    }
    if ([int]$Version.Split('.')[0] -lt 1) { Write-Warning "The Store needs the first version part to be at least 1: '$Version' would be refused." }
    if ([int]$Version.Split('.')[3] -ne 0) { Write-Warning "The Store wants the last version part to be 0: '$Version' would be refused." }
}

# A few cases of the rule, and that the list grows in order (the promise of the rule). Bad input
# must fail. Runs with -SelfTest and needs nothing else (no SDK, no exes).
function Test-PackageVersionRule {
    $cases = [ordered]@{
        '0.10.0-alpha1' = '1.10.1.0'
        '0.10.0-alpha2' = '1.10.2.0'
        '0.10.0-alpha10' = '1.10.10.0'
        '0.10.0-beta1'  = '1.10.41.0'
        '0.10.0-rc1'    = '1.10.81.0'
        '0.10.0'        = '1.10.99.0'
        '0.10.1-alpha1' = '1.10.101.0'
        '0.11.0-alpha1' = '1.11.1.0'
        '1.0.0-alpha1'  = '2.0.1.0'
        '1.0.0'         = '2.0.99.0'
        '1.0.1'         = '2.0.199.0'
        '2.5.3-beta2'   = '3.5.342.0'
    }
    $previous = $null
    foreach ($app in $cases.Keys) {
        $got = ConvertTo-PackageVersion $app
        if ($got -ne $cases[$app]) { throw "version rule: $app gave $got, expected $($cases[$app])" }
        if ($previous) {
            $a = [version]$previous.Value
            $b = [version]$got
            if ($b -le $a) { throw "version rule: $app ($got) does not grow over $($previous.Key) ($($previous.Value))" }
        }
        $previous = [pscustomobject]@{ Key = $app; Value = $got }
    }
    foreach ($bad in '0.10', '1.2.3.4.5', 'dev', '0.10.0-dev1', '0.10.0-alpha31', '0.10.0-beta31', '0.10.0-rc10', '0.0.700', '0.70000.0', '65535.0.0') {
        $failed = $false
        try { ConvertTo-PackageVersion $bad | Out-Null } catch { $failed = $true }
        if (-not $failed) { throw "version rule: '$bad' must be refused but was mapped" }
    }
    "version rule self-test: $($cases.Count) cases map as documented, each higher than the one before, and 10 bad versions are refused."
}

# ---------------------------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------------------------
# The Windows SDK tool, from PATH or under Program Files (the search package.ps1 uses for signtool).
function Find-SdkTool([string]$Name) {
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $tool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter $Name -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
    if (-not $tool) { throw "$Name was not found (install the Windows SDK)" }
    $tool
}

# Runs a native tool; the exit code comes back, the output is shown. (Under 'Stop', PowerShell 5.1
# turns a native tool's stderr into a terminating error, so the error preference is lowered around it.)
function Invoke-Tool([string]$Tool, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    & $Tool @Arguments 2>&1 | ForEach-Object { Write-Host "$_" }
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    return $code
}

# Every file below $Dir as relative path -> SHA-256.
function Get-FileHashes([string]$Dir) {
    $map = @{}
    foreach ($f in Get-ChildItem $Dir -Recurse -File) {
        $rel = $f.FullName.Substring($Dir.Length).TrimStart('\')
        $map[$rel.ToLowerInvariant()] = (Get-FileHash $f.FullName -Algorithm SHA256).Hash
    }
    $map
}

# The rows of assoc.rs's FORMATS list as (name, extensions, default) matches. Two forms are in use:
# f("name", &["ext", ...], default) and fs("long name", "short name", &["ext", ...], default).
# Only the text between 'pub const FORMATS: &[Format] = &[' and its '];' is read, and the row count
# is checked against the number of extension arrays in it: a future third form must stop the build,
# not quietly shrink the package's file-type list.
function Read-FormatRows([string]$AssocText) {
    $block = [regex]::Match($AssocText, '(?s)pub const FORMATS:\s*&\[Format\]\s*=\s*&\[(.*?)\n\];')
    if (-not $block.Success) { throw "couldn't find 'pub const FORMATS: &[Format] = &[' ... '];' in assoc.rs" }
    $body = $block.Groups[1].Value
    $rows = [regex]::Matches($body, '(?m)^\s*fs?\("([^"]*)",\s*(?:"[^"]*",\s*)?&\[([^\]]*)\],\s*(true|false)\),')
    # Every row has exactly one extension array, whatever its form: that count is the check that
    # no row was skipped, and it also sees a row whose call is split over several lines.
    $arrays = [regex]::Matches($body, '&\[[^\]]*\]').Count
    if ($rows.Count -ne $arrays) {
        throw "assoc.rs's FORMATS list has $arrays rows but only $($rows.Count) were understood: one uses a form this script doesn't read (expected f(...) or fs(...))"
    }
    $rows
}

# A few cases of the FORMATS parser: both row forms, an unknown form (must fail) and the real list.
# Runs with -SelfTest and needs nothing else (no SDK, no exes).
function Test-FormatRows {
    $text = @(
        'pub const FORMATS: &[Format] = &['
        '    f("JPEG", &["jpg", "jpeg"], true),'
        '    fs("Fonts (TTF, OTF)", "Fonts", &["ttf", "otf"], false),'
        '];'
    ) -join "`n"
    $rows = Read-FormatRows $text
    if ($rows.Count -ne 2) { throw "format rows: read $($rows.Count) rows from a list of two" }
    if ($rows[0].Groups[1].Value -ne 'JPEG' -or $rows[0].Groups[2].Value -ne '"jpg", "jpeg"' -or $rows[0].Groups[3].Value -ne 'true') {
        throw "format rows: the f(...) row was read as '$($rows[0].Value)'"
    }
    if ($rows[1].Groups[1].Value -ne 'Fonts (TTF, OTF)' -or $rows[1].Groups[2].Value -ne '"ttf", "otf"' -or $rows[1].Groups[3].Value -ne 'false') {
        throw "format rows: the fs(...) row was read as '$($rows[1].Value)'"
    }
    $unknown = @(
        'pub const FORMATS: &[Format] = &['
        '    f("JPEG", &["jpg"], true),'
        '    fx("A new form", &["new"], false),'
        '];'
    ) -join "`n"
    $failed = $false
    try { Read-FormatRows $unknown | Out-Null } catch { $failed = $true }
    if (-not $failed) { throw "format rows: a row of an unknown form must be refused" }
    $real = Read-FormatRows (Get-Content (Join-Path $root 'crates\nv-win\src\assoc.rs') -Raw)
    "format rows self-test: both forms read, an unknown form refused, $($real.Count) rows in assoc.rs."
}

# The package must carry no driver installer, no Zadig (not even its NOTICE), no portable marker,
# no cmd helper outside the plugin examples, no setup and no INSTALL.md (docs\store.md says why).
function Assert-PackageContents([string]$Dir) {
    $bad = New-Object System.Collections.Generic.List[string]
    foreach ($f in Get-ChildItem $Dir -Recurse -File) {
        $rel = $f.FullName.Substring($Dir.Length).TrimStart('\')
        $ext = $f.Extension.ToLowerInvariant()
        $name = $f.Name.ToLowerInvariant()
        if ('.inf', '.sys', '.cat', '.msi', '.appx', '.msix', '.cer', '.pfx', '.p7x' -contains $ext) { $bad.Add("driver or installer file: $rel"); continue }
        # Every file named zadig* is refused, also a .txt/.md NOTICE: the package has no Zadig,
        # so no text about it belongs in it either.
        if ($name -match '^zadig') { $bad.Add("Zadig file: $rel"); continue }
        if ($name -match '^(dpinst|devcon|wdi-simple|winusb|libwdi)' -and '.txt', '.md' -notcontains $ext) { $bad.Add("driver installer: $rel"); continue }
        if ($name -match '^(setup|installer|uninstall)' -and $ext -eq '.exe') { $bad.Add("installer: $rel"); continue }
        if ($name -eq 'portable.txt') { $bad.Add("portable marker: $rel"); continue }
        if ($name -eq 'install.md') { $bad.Add("installer readme: $rel"); continue }
        if ($ext -eq '.cmd' -and -not $rel.StartsWith('docs\plugin-examples\', [System.StringComparison]::OrdinalIgnoreCase)) { $bad.Add("cmd helper: $rel"); continue }
    }
    foreach ($d in Get-ChildItem $Dir -Recurse -Directory) {
        if ($d.Name -eq 'zadig') { $bad.Add("Zadig folder: $($d.FullName.Substring($Dir.Length).TrimStart('\'))") }
    }
    if ($bad.Count) { throw ("the package must not contain these:`n  " + ($bad -join "`n  ")) }
}

# ---------------------------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------------------------
if ($SelfTest) {
    Test-PackageVersionRule
    Test-FormatRows
    if ($PackageVersion) { Assert-PackageVersion $PackageVersion; "-PackageVersion $PackageVersion passes the format check." }
    exit 0
}

# Version: the app's from Cargo.toml, the package's from the rule above (or -PackageVersion).
$appVersion = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (-not $appVersion) { throw "couldn't read the version from Cargo.toml" }
if ($PackageVersion) {
    Assert-PackageVersion $PackageVersion
    $storeVersion = $PackageVersion
} else {
    $storeVersion = ConvertTo-PackageVersion $appVersion
}

if ($Build) {
    Push-Location $root
    try {
        # The rules of this repository: little RAM and disk.
        $env:CARGO_PROFILE_DEV_DEBUG = '0'
        $env:CARGO_INCREMENTAL = '0'
        "building the release programs..."
        if ((Invoke-Tool 'cargo' @('build', '--release', '-j', '2', '-p', 'nuviewer', '-p', 'nugallery', '-p', 'nueditor', '-p', 'nuimporter', '-p', 'nuquick', '-p', 'nunote')) -ne 0) {
            throw "cargo build failed"
        }
    } finally {
        Pop-Location
    }
}
if (-not $BinDir) {
    $BinDir = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { Join-Path $root 'target\release' }
}

# Identity: parameters win over tools\msix\identity.json, which wins over the placeholders.
$identity = @{}
$identityFile = Join-Path $msixDir 'identity.json'
if (Test-Path $identityFile) {
    $json = Get-Content $identityFile -Raw | ConvertFrom-Json
    foreach ($key in 'IdentityName', 'Publisher', 'PublisherDisplayName') {
        $value = $json.$key
        if ($value -and $value -notmatch '^REPLACE') { $identity[$key] = [string]$value }
    }
}
foreach ($pair in @(@('IdentityName', $IdentityName), @('Publisher', $Publisher), @('PublisherDisplayName', $PublisherDisplayName))) {
    if ($pair[1]) { $identity[$pair[0]] = $pair[1] }
}
$placeholders = @{ IdentityName = 'NuViewer.Test'; Publisher = 'CN=NuViewer Test'; PublisherDisplayName = 'NuViewer (test)' }
$isTest = $false
foreach ($key in 'IdentityName', 'Publisher', 'PublisherDisplayName') {
    if (-not $identity[$key]) {
        $identity[$key] = $placeholders[$key]
        $isTest = $true
    }
}
if ($identity.IdentityName -notmatch '^[A-Za-z0-9.-]{3,50}$') { throw "IdentityName '$($identity.IdentityName)' must be 3-50 letters, digits, dots or dashes" }
if ($identity.Publisher -notmatch '=') { Write-Warning "Publisher '$($identity.Publisher)' does not look like a Partner Center Publisher value (e.g. CN=...); it must be exactly the Package/Identity/Publisher shown under Product identity. No certificate is needed: Microsoft signs the uploaded package." }

$makeappx = Find-SdkTool 'makeappx.exe'
$makepri = Find-SdkTool 'makepri.exe'

# Stage in a folder of our own; it is removed at the end whatever happens.
$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("nuviewer-msix-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory $stage | Out-Null
try {
    # The programs a user starts.
    $programs = 'nuviewer.exe', 'nugallery.exe', 'nueditor.exe', 'nuimporter.exe', 'nuquick.exe', 'nunote.exe'
    foreach ($exe in $programs) {
        $src = Join-Path $BinDir $exe
        if (-not (Test-Path $src)) { throw "missing $src (build the release programs first, or pass -Build)" }
        Copy-Item $src $stage
    }
    # Documents: the same as the portable package (package.ps1), except INSTALL.md (it explains the setup).
    foreach ($f in 'README.md', 'LICENSE', 'CHANGELOG.md') { Copy-Item (Join-Path $root $f) $stage }
    New-Item -ItemType Directory (Join-Path $stage 'lang') | Out-Null
    Copy-Item (Join-Path $root 'crates\nv-text\lang\*.txt') (Join-Path $stage 'lang')
    New-Item -ItemType Directory (Join-Path $stage 'docs') | Out-Null
    # Every page the package promises must be there: a missing one stops the build with its name.
    $docFiles = 'TRUST.md', 'privacy.md', 'plugins.md', 'addons.md', 'formats.csv', 'error-codes.md', 'guide.md', 'upscale.md', 'localization.md'
    foreach ($f in $docFiles) {
        if (-not (Test-Path (Join-Path $root "docs\$f"))) { throw "docs\$f is missing: the package's docs must be complete (see docs\store.md)" }
    }
    foreach ($f in $docFiles) { Copy-Item (Join-Path $root "docs\$f") (Join-Path $stage 'docs') }
    # The logo README.md shows, at the same relative path.
    New-Item -ItemType Directory (Join-Path $stage 'assets\icons') | Out-Null
    Copy-Item (Join-Path $root 'assets\icons\nuviewer-256.png') (Join-Path $stage 'assets\icons')
    Copy-Item (Join-Path $root 'docs\plugin-examples') (Join-Path $stage 'docs\plugin-examples') -Recurse
    # Third-party notices, except the Zadig one: the Store package has no Zadig (the setup and
    # portable package keep it next to zadig.exe).
    $thirdParty = Join-Path $root 'docs\third-party'
    $thirdPartyStage = Join-Path $stage 'docs\third-party'
    New-Item -ItemType Directory $thirdPartyStage | Out-Null
    foreach ($f in Get-ChildItem $thirdParty -Recurse -File) {
        if ($f.Name -match '^zadig') { continue }
        $dest = Join-Path $thirdPartyStage $f.FullName.Substring($thirdParty.Length).TrimStart('\')
        New-Item -ItemType Directory -Force (Split-Path $dest) | Out-Null
        Copy-Item $f.FullName $dest
    }

    # The bundled libgphoto2 runtime, when it is here (as in the portable package).
    $gphoto = Join-Path $root 'third_party\gphoto2'
    if (Test-Path (Join-Path $gphoto 'gphoto2.exe')) {
        Copy-Item $gphoto (Join-Path $stage 'gphoto2') -Recurse
        Copy-Item (Join-Path $root 'docs\third-party\gphoto2-NOTICE.txt') (Join-Path $stage 'gphoto2\NOTICE.txt')
    } else {
        Write-Warning "third_party\gphoto2 is not there: this package has no bundled libgphoto2."
    }

    # The AI upscale engine and models, when they are here. Remacri is for non-commercial use only
    # (docs\upscale.md), so -WithoutRemacri leaves its model out.
    $engine = Join-Path $root 'third_party\upscale'
    $withEngine = (-not $NoEngine) -and (Test-Path (Join-Path $engine 'realesrgan-ncnn-vulkan.exe'))
    if ($withEngine) {
        Copy-Item $engine (Join-Path $stage 'upscale') -Recurse
        Copy-Item (Join-Path $root 'docs\third-party\upscale-NOTICE.txt') (Join-Path $stage 'upscale\NOTICE.txt')
        if ($WithoutRemacri) {
            Get-ChildItem (Join-Path $stage 'upscale') -Recurse -Filter 'remacri-*' | Remove-Item -Force
            if (@(Get-ChildItem (Join-Path $stage 'upscale') -Recurse -Filter 'remacri-*').Count) { throw 'the Remacri model is still in the package (-WithoutRemacri)' }
        }
        Write-Warning "This package carries the AI engine and models. Before it is given to anyone: read 'Before a release' in docs\upscale.md (licences)."
    } elseif ($NoEngine) {
        "no upscale engine (-NoEngine)"
    } else {
        Write-Warning "third_party\upscale is not there: this package has no AI engine or models."
    }

    # Logos: made from assets\icons by make-logos.ps1 when they are not there yet.
    $logoSource = Join-Path $msixDir 'assets'
    if (-not (Test-Path (Join-Path $logoSource 'StoreLogo.png'))) {
        & (Join-Path $msixDir 'make-logos.ps1') -OutDir $logoSource
        if (-not $?) { throw 'make-logos.ps1 failed' }
    }
    New-Item -ItemType Directory -Force (Join-Path $stage 'Assets') | Out-Null   # the README's logo may have made it already (assets\icons)
    Copy-Item (Join-Path $logoSource '*') (Join-Path $stage 'Assets') -Recurse

    # The manifest: identity, version, languages, and every image type from assoc.rs.
    $formats = Read-FormatRows (Get-Content (Join-Path $root 'crates\nv-win\src\assoc.rs') -Raw)
    if ($formats.Count -lt 10) { throw "the format list in crates\nv-win\src\assoc.rs is suspiciously short ($($formats.Count) rows)" }
    $exts = New-Object System.Collections.Generic.List[string]
    foreach ($format in $formats) {
        foreach ($q in [regex]::Matches($format.Groups[2].Value, '"([^"]*)"')) {
            $ext = '.' + $q.Groups[1].Value
            if (-not $exts.Contains($ext)) { $exts.Add($ext) }
        }
    }
    # makeappx refuses a package that claims .ttf or .fon (Windows keeps those for itself); the
    # other 294 are accepted and, as the Store documents it, declaring them makes NuViewer only an
    # "Open with" choice - a packaged app can never make itself the default.
    $reserved = '.ttf', '.fon'
    $exts = @($exts | Where-Object { $reserved -notcontains $_ })
    $langs = 'en-US', 'th', 'de', 'es', 'fr', 'ja', 'pt-BR', 'zh-CN'
    $langFiles = @(Get-ChildItem (Join-Path $root 'crates\nv-text\lang') -Filter *.txt | ForEach-Object { $_.BaseName })
    $resources = foreach ($lang in $langs) {
        $code = if ($lang -eq 'en-US') { 'en' } else { $lang }
        if ($langFiles -notcontains $code) { Write-Warning "crates\nv-text\lang\$code.txt is missing: $lang is not declared in the manifest"; continue }
        "    <Resource Language=""$lang"" />"
    }
    $manifest = Get-Content (Join-Path $msixDir 'AppxManifest.xml.in') -Raw
    $manifest = $manifest.Replace('@IDENTITY_NAME@', $identity.IdentityName)
    $manifest = $manifest.Replace('@PUBLISHER@', $identity.Publisher)
    $manifest = $manifest.Replace('@PUBLISHER_DISPLAY_NAME@', $identity.PublisherDisplayName)
    $manifest = $manifest.Replace('@PACKAGE_VERSION@', $storeVersion)
    $manifest = $manifest.Replace('@RESOURCES@', ($resources -join "`r`n"))
    $manifest = $manifest.Replace('@FILE_TYPES@', (($exts | ForEach-Object { "              <uap:FileType>$_</uap:FileType>" }) -join "`r`n"))
    $left = [regex]::Match($manifest, '@[A-Z_]+@')
    if ($left.Success) { throw "the manifest template token $($left.Value) was not filled" }
    [System.IO.File]::WriteAllText((Join-Path $stage 'AppxManifest.xml'), $manifest, (New-Object System.Text.UTF8Encoding($false)))

    # resources.pri: resolves the qualified logo names (scale-200, targetsize-16_altform-unplated ...).
    if ((Invoke-Tool $makepri @('new', '/pr', $stage, '/cf', (Join-Path $msixDir 'priconfig.xml'), '/of', (Join-Path $stage 'resources.pri'), '/o')) -ne 0) {
        throw "makepri failed"
    }
    if (-not (Test-Path (Join-Path $stage 'resources.pri'))) { throw 'makepri wrote no resources.pri' }
    $extraPri = @(Get-ChildItem $stage -Recurse -Filter *.pri | Where-Object { $_.Name -ne 'resources.pri' })
    if ($extraPri.Count) { throw "makepri wrote unexpected PRI files: $($extraPri.Name -join ', ')" }

    Assert-PackageContents $stage
    if ($withEngine -and -not (Test-Path (Join-Path $stage 'upscale\NOTICE.txt'))) { throw 'the upscale engine is in the package without NOTICE.txt' }
    if ((Test-Path (Join-Path $stage 'gphoto2')) -and -not (Test-Path (Join-Path $stage 'gphoto2\NOTICE.txt'))) { throw 'gphoto2 is in the package without NOTICE.txt' }

    # Pack with validation on (no /nv): a manifest or content mistake must stop the build.
    New-Item -ItemType Directory -Force $OutDir | Out-Null
    $OutDir = (Resolve-Path $OutDir).Path
    $suffix = if ($isTest) { '-TEST' } else { '' }
    $msix = Join-Path $OutDir "NuViewer-$appVersion-x64$suffix.msix"
    if (Test-Path $msix) { Remove-Item $msix -Force }
    "packing $msix ..."
    if ((Invoke-Tool $makeappx @('pack', '/d', $stage, '/p', $msix, '/o')) -ne 0) { throw "makeappx pack failed" }

    # Unpack it again and compare the file list and every hash: what the package holds is what was staged.
    $unpack = Join-Path ([System.IO.Path]::GetTempPath()) ("nuviewer-msix-check-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
    try {
        if ((Invoke-Tool $makeappx @('unpack', '/p', $msix, '/d', $unpack, '/o')) -ne 0) { throw "makeappx unpack failed" }
        $staged = Get-FileHashes $stage
        $packed = Get-FileHashes $unpack
        # makeappx adds these itself; everything else must match byte for byte.
        foreach ($generated in 'appxblockmap.xml', '[content_types].xml') { $packed.Remove($generated) }
        foreach ($rel in $staged.Keys) {
            if (-not $packed.ContainsKey($rel)) { throw "unpacked package is missing $rel" }
            if ($packed[$rel] -ne $staged[$rel]) { throw "unpacked $rel differs (hash $($packed[$rel]) instead of $($staged[$rel]))" }
        }
        foreach ($rel in $packed.Keys) {
            if (-not $staged.ContainsKey($rel)) { throw "unpacked package has an unexpected file $rel" }
        }
        "checked: all $($staged.Count) files unpack with the same names and SHA-256 hashes."
    } finally {
        Remove-Item $unpack -Recurse -Force -ErrorAction SilentlyContinue
    }

    $langCount = (Get-ChildItem (Join-Path $stage 'lang') -File).Count
    "{0}  ({1:N0} KB)  sha256 {2}" -f $msix, ((Get-Item $msix).Length / 1KB), (Get-FileHash $msix -Algorithm SHA256).Hash
    "Store version {0} (from app version {1}); {2} file types; {3} languages." -f $storeVersion, $appVersion, $exts.Count, $langCount
    if ($isTest) {
        "TEST package: the Identity values are placeholders (tools\msix\identity.json is missing or incomplete), so it can't be submitted to the Store. See docs\store.md."
    }
} finally {
    Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
}

# Builds a release and packages it:
#   dist\NuViewer-<version>-setup.exe           installer + uninstaller (per user, no admin rights, file-type chooser; the
#                                              same exe can also unpack a portable copy: `/portable /D=<folder>`)
#   dist\NuViewer-<version>-portable-win64.zip  portable copy: unzip anywhere (portable.txt inside keeps settings in .\Data)
#   dist\SHA256SUMS.txt                    SHA-256 of both, `sha256sum -c` / Get-FileHash compatible
#   tools\package.ps1                      (output in .\dist)
#   tools\package.ps1 -OutDir D:\out       (somewhere else)
# Honours CARGO_TARGET_DIR if you set it (or pass -TargetDir).
# Code signing: set NUVIEWER_SIGN_PFX (a .pfx file, password in NUVIEWER_SIGN_PASSWORD) or NUVIEWER_SIGN_THUMBPRINT (the
# thumbprint of a certificate in the Windows certificate store, where a USB token or a cloud service such as SimplySign
# Desktop puts it) and every program and the installer are signed with signtool.exe (SHA-256, timestamped by
# NUVIEWER_SIGN_TIMESTAMP, default http://timestamp.digicert.com) and verified again. signtool and the certificate are
# checked before the build starts. Without either variable nothing is signed and the script says so: the SHA-256 sums are
# then the proof of what was built.
param(
    [string]$OutDir = (Join-Path $PSScriptRoot '..\dist'),
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    # For tests: a signtool to use instead of looking one up on PATH or in the Windows SDK.
    [string]$SignTool = ''
)
$ErrorActionPreference = 'Stop'

# --- Code signing (optional; see the top of this file). These functions come before the build because signtool and
# the certificate are checked first: a wrong NUVIEWER_SIGN_* variable should stop the script in a second, not after
# a long build. ---

function Find-SignTool {
    if ($SignTool) { return $SignTool }
    $tool = (Get-Command signtool.exe -ErrorAction SilentlyContinue).Source
    if (-not $tool) {
        $tool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match '\\x64\\' } | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
    }
    if (-not $tool) { throw "code signing was asked for but signtool.exe was not found (install the Windows SDK, or put signtool.exe on PATH)" }
    return $tool
}

# The 40 hex digits of a thumbprint. A copy from the certificate dialog brings spaces and an invisible
# left-to-right mark, so everything that is not a hex digit is dropped.
function Get-SignThumbprint([string]$Text) {
    $hex = ($Text -replace '[^0-9A-Fa-f]', '').ToUpperInvariant()
    if ($hex -notmatch '^[0-9A-F]{40}$') {
        throw "NUVIEWER_SIGN_THUMBPRINT is not a certificate thumbprint: 40 hex digits expected, '$Text' has $($hex.Length) hex digit(s). Copy it from the certificate's Details tab (certmgr.msc, field Thumbprint)."
    }
    return $hex
}

# The certificate a thumbprint names must be in one of the stores signtool reads, be for code signing and not be
# expired. This is the check that catches "the token is not plugged in" or "SimplySign is not logged in" early.
function Find-SignCertificate([string]$Thumbprint) {
    # signtool /sha1 looks only in the user store; /sm is needed for one from the machine store, so remember which.
    $script:signMachineStore = $false
    $cert = Get-ChildItem Cert:\CurrentUser\My -ErrorAction SilentlyContinue |
        Where-Object { $_.Thumbprint -eq $Thumbprint } | Select-Object -First 1
    if (-not $cert) {
        $cert = Get-ChildItem Cert:\LocalMachine\My -ErrorAction SilentlyContinue |
            Where-Object { $_.Thumbprint -eq $Thumbprint } | Select-Object -First 1
        $script:signMachineStore = $cert -ne $null
    }
    if (-not $cert) {
        throw "no certificate with thumbprint $Thumbprint in Cert:\CurrentUser\My or Cert:\LocalMachine\My. Plug in the token, or log in to the service that holds it (SimplySign Desktop for a Certum certificate), then try again."
    }
    $eku = $cert.Extensions | Where-Object { $_ -is [System.Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension] }
    if (-not ($eku -and ($eku.EnhancedKeyUsages | Where-Object { $_.Value -eq '1.3.6.1.5.5.7.3.3' }))) {
        throw "certificate $Thumbprint ('$($cert.Subject)') is not for code signing (it has no Code Signing key usage): use a code signing certificate."
    }
    if ($cert.NotAfter -lt (Get-Date)) {
        throw "certificate $Thumbprint ('$($cert.Subject)') expired on $($cert.NotAfter.ToString('yyyy-MM-dd')): renew it."
    }
    return $cert
}

# Reads the two variables, stops when both are set or one is wrong, finds signtool and checks the certificate.
# Returns $true when signing is on.
function Initialize-Signing {
    $script:signToolPath = $null
    $script:signThumbprint = $null
    $script:signPfx = $env:NUVIEWER_SIGN_PFX
    $raw = $env:NUVIEWER_SIGN_THUMBPRINT
    if ($script:signPfx -and $raw) {
        throw "NUVIEWER_SIGN_PFX and NUVIEWER_SIGN_THUMBPRINT are both set: set one of them (a .pfx file, or a certificate from the Windows certificate store)"
    }
    if (-not $script:signPfx -and -not $raw) { return $false }
    $script:signToolPath = Find-SignTool
    if ($raw) {
        $script:signThumbprint = Get-SignThumbprint $raw
        [void](Find-SignCertificate $script:signThumbprint)
    } elseif (-not (Test-Path -LiteralPath $script:signPfx)) {
        throw "NUVIEWER_SIGN_PFX points to '$script:signPfx', which does not exist"
    }
    return $true
}

# Runs signtool with the arguments given; -Capture keeps its output (stdout and stderr) as text. The 'Continue' is
# for the same reason as the cargo calls below: Windows PowerShell 5.1 turns a native program's stderr into a
# terminating error under 'Stop'.
function Invoke-SignTool([string[]]$Arguments, [switch]$Capture) {
    $old = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $out = @()
        if ($Capture) { $out = & $script:signToolPath @Arguments 2>&1 | ForEach-Object { "$_" } }
        else { & $script:signToolPath @Arguments }
        return [pscustomobject]@{ ExitCode = $LASTEXITCODE; Output = $out }
    } finally { $ErrorActionPreference = $old }
}

# signtool's error text can quote the command line, which holds the PFX password: never show it.
function Hide-SignPassword([string]$Text) {
    $password = $env:NUVIEWER_SIGN_PASSWORD
    if ($password) { return $Text.Replace($password, '[redacted]') }
    return $Text
}

# signtool verify /pa, plus the timestamp line that `verify /v` prints for a timestamped signature: without one the
# signature stops being valid when the certificate expires. Only "The signature is timestamped: <date>" counts:
# "File is not timestamped." also contains "timestamped", and "The signature is timestamped, however the timestamp
# time is not valid." starts the same way but has a comma, not the colon.
function Test-Signed([string]$File) {
    $r = Invoke-SignTool -Arguments @('verify', '/pa', '/v', $File) -Capture
    if ($r.ExitCode -ne 0) {
        throw "verifying the signature of $File failed (exit code $($r.ExitCode)): $($r.Output -join ' ')"
    }
    if (-not ($r.Output -match '^The signature is timestamped: ')) {
        throw "$File is signed but not timestamped: check NUVIEWER_SIGN_TIMESTAMP (default http://timestamp.digicert.com)"
    }
}

# Signs and verifies every file (Authenticode, SHA-256, timestamped). The programs are signed before the installer is
# built, so the copies inside it are signed too; the installer is signed again after it was copied to dist.
function Sign-Files([string[]]$Files) {
    if (-not $script:signToolPath) { return }
    $ts = if ($env:NUVIEWER_SIGN_TIMESTAMP) { $env:NUVIEWER_SIGN_TIMESTAMP } else { 'http://timestamp.digicert.com' }
    foreach ($f in $Files) {
        if ($script:signThumbprint) {
            $sm = if ($script:signMachineStore) { @('/sm') } else { @() }
            $r = Invoke-SignTool -Arguments (@('sign', '/sha1', $script:signThumbprint) + $sm + @('/fd', 'SHA256', '/tr', $ts, '/td', 'SHA256', $f)) -Capture
        } else {
            $r = Invoke-SignTool -Arguments @('sign', '/f', $script:signPfx, '/p', $env:NUVIEWER_SIGN_PASSWORD, '/fd', 'SHA256', '/tr', $ts, '/td', 'SHA256', $f) -Capture
        }
        if ($r.ExitCode -ne 0) { throw "signing $f failed (exit code $($r.ExitCode)): $(Hide-SignPassword ($r.Output -join ' '))" }
        Test-Signed $f
    }
}

# The signing tests dot-source this file with a stub signtool to call the functions above on their own: stop here then,
# so nothing is built or signed for real. A normal run goes on.
if ($MyInvocation.InvocationName -eq '.') { return }

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location $root
try {
    if ($TargetDir) { $env:CARGO_TARGET_DIR = $TargetDir }
    # Stops here, before the build, when the NUVIEWER_SIGN_* variables are wrong, signtool is missing or the certificate is not there.
    $signing = Initialize-Signing
    # cargo prints progress on stderr, which Windows PowerShell 5.1 would turn into a terminating error under 'Stop'.
    $ErrorActionPreference = 'Continue'
    cargo build --release -p nuviewer -p nugallery -p nueditor -p nuimporter -p nuquick -p nunote 2>&1 | ForEach-Object { "$_" }
    $buildExit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($buildExit -ne 0) { throw "cargo build failed (exit code $buildExit)" }

    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $exe = Join-Path $target 'release\nuviewer.exe'
    if (-not (Test-Path $exe)) { throw "missing $exe" }
    $galleryExe = Join-Path $target 'release\nugallery.exe'
    if (-not (Test-Path $galleryExe)) { throw "missing $galleryExe" }
    $editorExe = Join-Path $target 'release\nueditor.exe'
    if (-not (Test-Path $editorExe)) { throw "missing $editorExe" }
    $importerExe = Join-Path $target 'release\nuimporter.exe'
    if (-not (Test-Path $importerExe)) { throw "missing $importerExe" }
    $quickExe = Join-Path $target 'release\nuquick.exe'
    if (-not (Test-Path $quickExe)) { throw "missing $quickExe" }
    $noteExe = Join-Path $target 'release\nunote.exe'
    if (-not (Test-Path $noteExe)) { throw "missing $noteExe" }

    Sign-Files @($exe, $galleryExe, $editorExe, $importerExe, $quickExe, $noteExe)
    # The installer carries nuviewer.exe inside itself (setup\build.rs reads $env:NUVIEWER_EXE), so it is built second.
    $env:NUVIEWER_EXE = $exe
    $env:NUGALLERY_EXE = $galleryExe
    $env:NUEDITOR_EXE = $editorExe
    $env:NUIMPORTER_EXE = $importerExe
    $env:NUQUICK_EXE = $quickExe
    $env:NUNOTE_EXE = $noteExe
    $ErrorActionPreference = 'Continue'
    cargo build --release -p nuviewer-setup 2>&1 | ForEach-Object { "$_" }
    $setupExit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($setupExit -ne 0) { throw "cargo build (setup) failed (exit code $setupExit)" }
    $setupExe = Join-Path $target 'release\nuviewer-setup.exe'
    if (-not (Test-Path $setupExe)) { throw "missing $setupExe" }

    $version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if (-not $version) { throw "couldn't read the version from Cargo.toml" }

    New-Item -ItemType Directory -Force $OutDir | Out-Null
    $name = "NuViewer-$version-portable-win64"
    $stage = Join-Path $OutDir $name
    if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
    New-Item -ItemType Directory $stage | Out-Null

    Copy-Item $exe (Join-Path $stage 'nuviewer.exe')
    Copy-Item $galleryExe (Join-Path $stage 'nugallery.exe')
    Copy-Item $editorExe (Join-Path $stage 'nueditor.exe')
    # Languages: one text file each (en.txt is the template, th.txt a Thai starter); see docs\localization.md
    New-Item -ItemType Directory (Join-Path $stage 'lang') | Out-Null
    Copy-Item (Join-Path $root 'crates\nv-text\lang\*.txt') (Join-Path $stage 'lang')
    Copy-Item $importerExe (Join-Path $stage 'nuimporter.exe')
    Copy-Item $quickExe (Join-Path $stage 'nuquick.exe')
    Copy-Item $noteExe (Join-Path $stage 'nunote.exe')
    Copy-Item (Join-Path $root 'README.md') $stage
    Copy-Item (Join-Path $root 'LICENSE') $stage
    Copy-Item (Join-Path $root 'CHANGELOG.md') $stage
    Copy-Item (Join-Path $root 'docs\INSTALL.md') $stage
    # The marker that makes this folder portable: settings, thumbnails and presets go to .\Data, nothing else on the PC is touched.
    $marker = "This folder is a portable copy of NuViewer.`r`n`r`nWhile this file is here, the programs keep their settings, thumbnails, presets and the backups of edited pictures in the `"Data`" folder`r`nnext to them and change nothing else on the PC (no registry entries, nothing in %APPDATA%). Copy or move the whole folder anywhere;`r`ndelete it to remove everything. Delete this file to make the programs use the ordinary per-user folders again.`r`n"
    [System.IO.File]::WriteAllText((Join-Path $stage 'portable.txt'), $marker, (New-Object System.Text.UTF8Encoding($false)))
    New-Item -ItemType Directory (Join-Path $stage 'docs') | Out-Null
    Copy-Item (Join-Path $root 'docs\TRUST.md') (Join-Path $stage 'docs')
    Copy-Item (Join-Path $root 'docs\plugins.md') (Join-Path $stage 'docs')
    # The format list and the page that says which formats need an add-on and where to get it.
    Copy-Item (Join-Path $root 'docs\addons.md') (Join-Path $stage 'docs')
    Copy-Item (Join-Path $root 'docs\formats.csv') (Join-Path $stage 'docs')
    # The error code list the programs' messages point at (docs\error-codes.md).
    Copy-Item (Join-Path $root 'docs\error-codes.md') (Join-Path $stage 'docs')
    # The pages README.md links to that were not copied yet, so it works offline from the package (guide.md is the
    # full manual); INSTALL.md is copied a second time into docs\ because README.md links to docs/INSTALL.md.
    Copy-Item (Join-Path $root 'docs\guide.md') (Join-Path $stage 'docs')
    Copy-Item (Join-Path $root 'docs\upscale.md') (Join-Path $stage 'docs')
    Copy-Item (Join-Path $root 'docs\localization.md') (Join-Path $stage 'docs')
    Copy-Item (Join-Path $root 'docs\privacy.md') (Join-Path $stage 'docs')
    Copy-Item (Join-Path $root 'docs\INSTALL.md') (Join-Path $stage 'docs')
    # The logo README.md shows, at the same relative path.
    New-Item -ItemType Directory (Join-Path $stage 'assets\icons') | Out-Null
    Copy-Item (Join-Path $root 'assets\icons\nuviewer-256.png') (Join-Path $stage 'assets\icons')
    Copy-Item (Join-Path $root 'docs\plugin-examples') (Join-Path $stage 'docs\plugin-examples') -Recurse
    Copy-Item (Join-Path $root 'docs\third-party') (Join-Path $stage 'docs\third-party') -Recurse
    # The AI upscaling engine and its models, when they are here (third_party\upscale is not part of the sources: docs\upscale.md).
    $engineSource = Join-Path $root 'third_party\upscale'
    $withEngine = Test-Path (Join-Path $engineSource 'realesrgan-ncnn-vulkan.exe')
    if ($withEngine) {
        Copy-Item $engineSource (Join-Path $stage 'upscale') -Recurse
        Copy-Item (Join-Path $root 'docs\third-party\upscale-NOTICE.txt') (Join-Path $stage 'upscale\NOTICE.txt')
        Write-Warning "This package carries the AI engine and models. Before it is given to anyone: read 'Before a release' in docs\upscale.md (licences)."
    } else {
        Write-Warning "third_party\upscale is not there: this package has Quick upscale but no AI engine or models."
    }
    # The bundled libgphoto2 runtime for NuImporter's PTP capture, when it is here (third_party\gphoto2).
    $gphotoSource = Join-Path $root 'third_party\gphoto2'
    if (Test-Path (Join-Path $gphotoSource 'gphoto2.exe')) {
        Copy-Item $gphotoSource (Join-Path $stage 'gphoto2') -Recurse
        Copy-Item (Join-Path $root 'docs\third-party\gphoto2-NOTICE.txt') (Join-Path $stage 'gphoto2\NOTICE.txt')
    } else {
        Write-Warning "third_party\gphoto2 is not there: this package has no bundled libgphoto2 (NuImporter capture falls back to WIA)."
    }
    # Zadig, bundled for NuImporter's "Install WinUSB driver" button, when it is here.
    $zadigExe = Join-Path $root 'third_party\zadig\zadig.exe'
    if (Test-Path $zadigExe) {
        Copy-Item $zadigExe (Join-Path $stage 'zadig.exe')
        New-Item -ItemType Directory (Join-Path $stage 'zadig') | Out-Null
        Copy-Item (Join-Path $root 'docs\third-party\zadig-NOTICE.txt') (Join-Path $stage 'zadig\NOTICE.txt')
    } else {
        Write-Warning "third_party\zadig\zadig.exe is not there: no bundled Zadig (NuImporter downloads it on first use of the WinUSB button)."
    }
    # Helpers so people don't need a terminal to register / unregister the file types.
    Set-Content (Join-Path $stage 'Choose-FileTypes.cmd')     "@echo off`r`n`"%~dp0nuviewer.exe`" --associate`r`n"  -Encoding ASCII
    Set-Content (Join-Path $stage 'Register-FileTypes.cmd')   "@echo off`r`n`"%~dp0nuviewer.exe`" --register`r`n"   -Encoding ASCII
    Set-Content (Join-Path $stage 'Unregister-FileTypes.cmd') "@echo off`r`n`"%~dp0nuviewer.exe`" --unregister`r`n" -Encoding ASCII

    $setupOut = Join-Path $OutDir "NuViewer-$version-setup.exe"
    Copy-Item $setupExe $setupOut -Force
    Sign-Files @($setupOut)
    if (-not $signing) { "NOT code-signed (no NUVIEWER_SIGN_PFX or NUVIEWER_SIGN_THUMBPRINT): Windows SmartScreen may say 'unknown publisher'. See docs\TRUST.md." }
    "{0}  ({1:N0} KB)  sha256 {2}" -f $setupOut, ((Get-Item $setupOut).Length / 1KB), (Get-FileHash $setupOut -Algorithm SHA256).Hash

    $zip = Join-Path $OutDir "$name.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
    # What a portable download must hold: the programs, the marker, the language files, the licence.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zf = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $inside = $zf.Entries | ForEach-Object { $_.FullName -replace '/', '\' }
        $needed = @('nuviewer.exe', 'nugallery.exe', 'nueditor.exe', 'nuimporter.exe', 'nuquick.exe', 'nunote.exe', 'portable.txt', 'LICENSE', 'lang\th.txt', 'lang\ja.txt', 'docs\error-codes.md', 'docs\guide.md')
        if ($withEngine) { $needed += @('upscale\realesrgan-ncnn-vulkan.exe', 'upscale\vcomp140.dll', 'upscale\NOTICE.txt', 'upscale\models\realesrgan-x4plus-anime.bin', 'upscale\models\remacri-4x.bin', 'upscale\models\realesrgan-x4plus.bin', 'upscale\models\realesr-animevideov3-x4.bin') }
        foreach ($need in $needed) {
            if ($inside -notcontains $need) { throw "the portable zip is missing $need" }
        }
    } finally { $zf.Dispose() }
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash
    "{0}  ({1:N0} KB)  sha256 {2}" -f $zip, ((Get-Item $zip).Length / 1KB), $hash

    # SHA256SUMS.txt in the format `sha256sum -c` reads ("<hash> *<file>"), so anyone can check a download.
    $sums = foreach ($f in @($setupOut, $zip)) { "{0} *{1}" -f (Get-FileHash $f -Algorithm SHA256).Hash.ToLower(), (Split-Path $f -Leaf) }
    [System.IO.File]::WriteAllText((Join-Path $OutDir 'SHA256SUMS.txt'), (($sums -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))
    "SHA256SUMS.txt written to $OutDir"
}
finally {
    Pop-Location
}

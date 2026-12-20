# The Microsoft Store package (MSIX)

`tools\package-msix.ps1` builds `dist\NuViewer-<version>-x64.msix` from the release programs. The
portable zip and the setup (`tools\package.ps1`) stay the downloads outside the Store; this page is
about the Store version only.

## How to submit, step by step

1. **Register** once: a free individual developer account at
   <https://storedeveloper.microsoft.com> (sign in with a Microsoft account, then the Store
   developer onboarding).
2. **Reserve the name**: Apps and games > New product > the app name (for example NuViewer) and the
   MSIX / Win32 package type.
3. **Copy the three identity values** from the product's page, Product management > Product
   identity: `Package/Identity/Name`, `Package/Identity/Publisher`,
   `Package/Properties/PublisherDisplayName`.
4. **Fill them in**: `tools\msix\identity.json` (copy `identity.example.json`).
5. **Build**: `powershell -File tools\package-msix.ps1 -Build` (or build the release programs
   yourself first and leave `-Build` out). The script checks the package and prints its SHA-256.
6. **Upload the `.msix`** under Packages.
7. **Paste the texts**: the privacy policy URL, the runFullTrust reason and the certification notes
   (below), and answer the age-rating questionnaire.
8. **Add screenshots** (at least one, 1366x768 or larger).
9. **Submit**. Certification can take some days - plan for it; the exact time is Microsoft's.

## Build it

```powershell
# once: build the release programs (the same six package.ps1 packages)
$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'
cargo build --release -j 2 -p nuviewer -p nugallery -p nueditor -p nuimporter -p nuquick -p nunote

# then: make the package (needs the Windows SDK: makeappx.exe and makepri.exe)
powershell -File tools\package-msix.ps1
# or let it build first:
powershell -File tools\package-msix.ps1 -Build
```

Parameters: `-IdentityName`, `-Publisher`, `-PublisherDisplayName`, `-PackageVersion`, `-OutDir`,
`-BinDir`, `-Build`, `-NoEngine`, `-WithoutRemacri`, `-SelfTest`.

The package is packed **with validation on** (no `/nv`), unpacked again and compared file by file
(names and SHA-256) before the script says it is done. It is **not** signed: the Store signs what
is uploaded, and a local test install needs Developer Mode or a certificate (below).

## Identity values (from Partner Center)

Reserve the app name in Partner Center first. The three values are on the product's page under
**Product management > Product identity** (also shown as `Package/Identity/Name`,
`Package/Identity/Publisher` and `Package/Properties/PublisherDisplayName` in the manifest
snippet Partner Center shows):

| Value | Where | Example shape |
|---|---|---|
| Identity Name | Product identity: **Package/Identity/Name** | `1234Something.NuViewer` |
| Publisher | Product identity: **Package/Identity/Publisher** | `CN=1A2B3C4D-....` |
| Publisher Display Name | Product identity: **Package/Properties/PublisherDisplayName** | your seller name |

Put them in `tools\msix\identity.json` (copy `tools\msix\identity.example.json`, or pass the three
parameters). While any of them is missing the script uses clear placeholder test values, names the
file `...-TEST.msix` and says that it can't be submitted.

The Publisher must be exactly the value Product identity shows (`Package/Identity/Publisher`).
Nothing is signed by you for an MSIX upload: Microsoft signs the package you submit, so no
certificate is needed. (A certificate is only for a local test install, below.)

## Version rule

The Store wants a four part version `a.b.c.0`, the first part at least 1, and the highest version
wins. The app's Cargo version (`0.10.0-alpha1`) is mapped like this (checked by
`tools\package-msix.ps1 -SelfTest`):

* `a` = Cargo major + 1 - so `0.x` releases are `1.x` and `1.x` releases are `2.x`: `1.0.0` comes
  after every `0.x`, and the first part is never 0.
* `b` = Cargo minor.
* `c` = Cargo patch * 100 + rank - rank: `alphaN` = N (1-30), `betaN` = 40 + N (41-70),
  `rcN` = 80 + N (81-89), final release = 99. So alpha < beta < rc < final for one version, and a
  later patch/minor/major is always higher (rank < 100).
* `d` = 0.

Examples: `0.10.0-alpha1` -> `1.10.1.0`, `0.10.0-beta1` -> `1.10.41.0`, `0.10.0` -> `1.10.99.0`,
`0.10.1-alpha1` -> `1.10.101.0`, `1.0.0` -> `2.0.99.0`.

Each part must be 65535 or less, so the Cargo patch number can be at most 654. `-PackageVersion`
overrides the result (four numbers; the Store still needs the first part >= 1 and the last 0).
The file name keeps the app version (`NuViewer-0.10.0-alpha1-x64.msix`).

## What is in the package

The six programs (`nuviewer.exe`, `nugallery.exe`, `nueditor.exe`, `nuimporter.exe`,
`nuquick.exe`, `nunote.exe`), `lang\` (the eight languages), `README.md`, `LICENSE`,
`CHANGELOG.md`, `docs\` (the portable zip's pages - `TRUST.md`, `plugins.md`, `addons.md`,
`formats.csv`, `error-codes.md` - plus `privacy.md`, the plugin examples and the third-party
notices; no `INSTALL.md`), `gphoto2\` and the AI upscale engine with its models and NOTICE when
`third_party\upscale` is there.

**Not** in it: Zadig and `zadig\`, `portable.txt`, the three `*.cmd` helper scripts of the portable
copy, `INSTALL.md`, the setup. Zadig's NOTICE file stays out with it: no file named `zadig*` is
accepted, text files included. (The `.cmd` files under `docs\plugin-examples` stay: they are the
plugin examples' own scripts, documentation, not launchers.) The script checks that none of these,
and no driver installer (`.inf`, `.sys`, `.cat`, `.msi`, `dpinst`, `devcon`, `wdi-simple`, ...), is
in the package.

The manifest declares one Application per program, the file type associations for NuViewer, and
the NuQuick startup task (`TaskId="NuQuickStartup"`, `Enabled="false"`: it appears switched off in
Task Manager > Startup until the user turns it on). The file types are read from
`crates\nv-win\src\assoc.rs` - all of them, not only the ones ticked by default, except `.ttf` and
`.fon`, which makeappx refuses because Windows keeps those for itself. Declaring a type only adds
NuViewer to "Open with": a packaged app can never make itself the default.

A file activation starts `nuviewer.exe` with the file as its only argument, quoted
(`Parameters="&quot;%1&quot;"` in the manifest): `nuviewer.exe "C:\my pictures\a.jpg"`. That is what
the program reads - the first argument that is not a `--` option (`nuviewer/src/main.rs`), so a path
with spaces arrives as one argument.

## Submission checklist

- [ ] Name reserved, package uploaded (`.msix`), identity values in `tools\msix\identity.json`.
- [ ] **Privacy policy URL** - required for Win32 products. Host `docs\privacy.md` (e.g. on
      nuviewer.noobcyborg.com) and paste its address. In short it says: NuViewer does not collect or
      send any data; its own code has no network code (no telemetry, no crash upload, no update
      check, no licence server) and nothing is sent anywhere by itself. Settings, thumbnails, logs
      and edits are files on your PC only, and crash.log (which can hold file paths) is never sent.
      It starts other programs only for work on your files: the bundled AI upscale engine
      (realesrgan-ncnn-vulkan.exe), a headless Edge/Chrome for web-page previews (local files only),
      FFmpeg if you installed it, 7-Zip/tar for archives, Ghostscript for EPS, the 3D converters you
      installed, the bundled gphoto2, robocopy for camera copies, PowerShell for camera listing, and
      the Windows shutdown tools when you ask for a power action after a batch. winget - Windows'
      package manager - uses the Internet when the user clicks Install ffmpeg/7-Zip, and
      website/support links open the browser. (`docs\TRUST.md` has the exact facts, including what
      starts other programs.)
- [ ] **runFullTrust reason** (text to paste):
      "NuViewer is a Win32 desktop program: its windows are drawn by its own code, not UWP XAML,
      so it needs full trust to run as a desktop app. It opens the user's own files anywhere on
      disk (pictures, RAW, documents, 3D), writes only what the user asks (edits, conversions,
      sidecar XMP ratings, collections), and starts its own helper programs (NuGallery, NuEditor,
      NuImporter, NuNote, NuQuick, nuviewer.exe --tasks for background work). It also starts the
      bundled AI upscale engine (realesrgan-ncnn-vulkan.exe) and the bundled libgphoto2 command
      line tool (gphoto2.exe), both with local files only. NuViewer's own code contains no
      networking code; the only Internet use it can cause is a program the user starts - winget
      (Windows' package manager) when the user clicks Install ffmpeg/7-Zip, or the browser for a
      link."
      No other capability is declared.
- [ ] **Age rating** (IARC questionnaire): nothing that needs a higher rating - no violence, no
      gambling, no online content, no user data collection. Everyone / 3+.
- [ ] **Screenshots**: at least one (desktop: 1366x768 or larger). The preview pictures in the
      repository root (`nuviewer` windows: `nuedit-preview.png`, `nugallery-preview.png`,
      `nuimporter-preview.png`, ...) are a start; take fresh ones of the real build.
- [ ] **Certification notes** (text to paste):
      "The package bundles two third-party programs, with their licences and NOTICE files:
      realesrgan-ncnn-vulkan.exe (AI upscaling, BSD-3-Clause code with models that have their own
      terms - one model, Remacri, is non-commercial) and the gphoto2 command-line tool with the
      libgphoto2 library (GNU GPL version 2 or later as bundled; source at https://www.gphoto.org/
      and from MSYS2; the bundled support libraries keep their own licences, in gphoto2\licenses).
      No driver is included or installed by the package; camera access uses the drivers Windows
      already provides. NuViewer itself is MIT licensed and its own code has no network code. When
      the user clicks Install ffmpeg/7-Zip it starts Windows' winget, which downloads the program
      from its maker; website/support links open the browser. File types are declared in the
      manifest; nothing is registered behind the user's back."
- [ ] **Licences**: Remacri is for non-commercial use only, so the app must stay **free**. A
      donation link is allowed, but nothing may be given in return (Store policies 10.8.1 /
      10.8.2): no paid extras, no unlock for donors. `-WithoutRemacri` builds a package without
      that model (the other models stay).
- [ ] Pricing: free. Only x64 (`ProcessorArchitecture="x64"`), MinVersion 10.0.17763.0.

## Try an install locally (only if you want to)

The package is unsigned. Two ways, both on your own PC, and both your decision (the script does
neither):

1. **Loose files, Developer Mode**: Settings > System > For developers > Developer Mode, then
   `Add-AppxPackage -Register <folder>\AppxManifest.xml`.
2. **The .msix**: sign it with a certificate whose subject is the Publisher
   (`makecert`/`New-SelfSignedCertificate` + `signtool`, trust the certificate for "Trusted People"),
   then `Add-AppxPackage .\NuViewer-...-TEST.msix`.

`Remove-AppxPackage <package full name>` removes it again, and the package's settings and caches
with it (Windows keeps them in the package's data folder, see below). An installed setup or portable
copy keeps its own settings in `%APPDATA%\NuViewer` / `%LOCALAPPDATA%\NuViewer` (or its `Data`
folder): the Store package's uninstall does not touch them. The two are not fully separate, though:
Windows shows a packaged program the real AppData folder merged with the package's own, so a
settings file an installed copy already wrote can be read by the Store version on its first start;
as soon as it is changed, the change goes to the package's own copy and the installed copy keeps
its own file.

## Differences from the setup version

* No Zadig - no driver installation at all. The Store package uses the drivers Windows has; the
  "Install WinUSB driver" helper of NuImporter is not part of it.
* File types go through the manifest and Windows' Settings ("Open with", Default apps), not
  through `--register` / `--associate` and the `*.cmd` helpers.
* NuQuick's startup entry is a Store startup task, off until the user turns it on.
* Windows keeps the programs' settings and caches in the package's data folder
  (`%LOCALAPPDATA%\Packages\<package family>`); uninstalling the package removes them with it.
* Updates come from the Store, and there is no installer/uninstaller and no `portable.txt`.

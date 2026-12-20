# P2 - the Microsoft Store package (MSIX)

Files: new `tools\package-msix.ps1`, new `tools\msix\` (template, logos, generator, PRI config,
identity example), new `docs\store.md`. No Rust code, no other file was touched. Nothing was
installed, registered or signed, and no certificate was created.

## Why

The Store needs a package of its own: a manifest with identity, capabilities and file types, the
logos in the sizes Windows asks for, a resource index for the qualified names, and a version in the
Store's 4-part form. The setup and the portable zip stay the downloads outside the Store, so this
is a third packaging script next to `tools\package.ps1` (which I only read).

## What I added

### tools\package-msix.ps1 (new, PowerShell 5.1)

- `:49` `ConvertTo-PackageVersion` - the Store version rule:
  a = Cargo major + 1, b = Cargo minor, c = Cargo patch * 100 + rank, d = 0;
  rank alphaN = N, betaN = 40 + N, rcN = 80 + N, final = 99 (`0.10.0-alpha1` -> `1.10.1.0`).
  major + 1 so `1.0.0` comes after every `0.x` and the first part is never 0; rank < 100 so a later
  patch/minor/major is always higher; every part is checked against 65535 (patch <= 654).
- `:76` `Assert-PackageVersion` - the `-PackageVersion` override: four numbers, each <= 65535,
  warnings when the first part is 0 or the last is not 0 (the Store refuses those).
- `:87` `Test-PackageVersionRule` (`-SelfTest`) - 12 exact cases, each must be higher than the one
  before, and 10 bad versions must be refused.
- `:125` `Find-SdkTool` - `makeappx.exe` / `makepri.exe` from PATH or under
  `%ProgramFiles(x86)%\Windows Kits\10\bin` (the search package.ps1 uses for signtool).
- `:156` `Assert-PackageContents` - refuses a package holding a driver/installer file (`.inf`,
  `.sys`, `.cat`, `.msi`, `.appx`, `.msix`, `.cer`, `.pfx`, `.p7x`), a Zadig/`dpinst`/`devcon`/
  `wdi-simple`/`winusb`/`libwdi` program, a `setup`/`installer`/`uninstall` exe, `portable.txt`,
  `INSTALL.md`, or a `.cmd` helper outside `docs\plugin-examples\` (those are the plugin examples'
  own scripts, documentation, not launchers - docs\store.md says so).
- `:242` staging: the six exes, `lang\`, README/LICENSE/CHANGELOG, `docs\` as the portable package
  has it minus INSTALL.md, `gphoto2\` + NOTICE, the AI upscale engine + NOTICE (`-NoEngine` and
  `-WithoutRemacri` switch it off / leave Remacri out, `:275` re-checks that no `remacri-*` stayed).
- `:286` logos: `tools\msix\make-logos.ps1` is run when they are missing.
- `:296` the file types are parsed from `crates\nv-win\src\assoc.rs` (`f("Name", &[...], true|false)`)
  so the manifest follows the code; duplicates removed; `.ttf` and `.fon` dropped (`:306`, makeappx
  refuses them - see below).
- `:318` the template is filled (`@IDENTITY_NAME@`, `@PUBLISHER@`, `@PUBLISHER_DISPLAY_NAME@`,
  `@PACKAGE_VERSION@`, `@RESOURCES@`, `@FILE_TYPES@`); an unfilled token stops the build.
- `:330` `makepri new` with `tools\msix\priconfig.xml` writes one `resources.pri`; extra `.pri`
  files (the default config would split by scale) are an error.
- `:348` `makeappx pack` without `/nv` (validation on). `:351` it is unpacked again and every file
  is compared by relative name and SHA-256 (`AppxBlockMap.xml` and `[Content_Types].xml` are the
  only ones makeappx adds).
- Identity from `-IdentityName`/`-Publisher`/`-PublisherDisplayName`, else
  `tools\msix\identity.json`, else placeholders (`NuViewer.Test`, `CN=NuViewer Test`,
  `NuViewer (test)`); placeholders name the file `...-TEST.msix` and print that it can't be
  submitted. `-Build` runs the release build first (`-j 2`, small-RAM env settings).

### tools\msix\AppxManifest.xml.in (new)

- `:15` Identity (x64), `:25` `Windows.Desktop`, MinVersion `10.0.17763.0`, MaxVersionTested
  `10.0.26100.0` (the installed SDK/OS generation), `:28` Resources for en-US, th, de, es, fr, ja,
  pt-BR, zh-CN (filled from the lang folder; a missing file is a warning).
- One Application for each program a user starts (NuViewer, NuGallery, NuEditor, NuImporter,
  NuNote, NuQuick), each with its own Square150x150 and Square44x44 logo.
- `:42` `uap3:FileTypeAssociation Name="nuviewer-images" Parameters="&quot;%1&quot;"` for NuViewer.
- `:72` `desktop:Extension Category="windows.startupTask"` with
  `desktop:StartupTask TaskId="NuQuickStartup" Enabled="false" DisplayName="NuQuick"`.
- `:83` only `rescap:Capability Name="runFullTrust"` (the programs are Win32 desktop programs).

### tools\msix\make-logos.ps1 + tools\msix\assets\ (new)

- System.Drawing only, no downloads. The `.ico` frames are PNG-compressed (16..256 px), so
  `Get-Source` (`:37`) copies the frame that fits a size best out and `Save-Logo` (`:62`) scales it
  to exactly that size with HighQualityBicubic; NuViewer uses `assets\icons\nuviewer-256.png`.
- Wrote 80 PNGs: per app (6 apps) `Square44x44Logo.png` (44), `Square44x44Logo.targetsize-`
  `16/24/32/48/256.png`, the same five with `_altform-unplated`, `Square150x150Logo.png` (150) and
  `Square150x150Logo.scale-200.png` (300); plus `StoreLogo.png` (50) and `StoreLogo.scale-200.png`
  (100) from the NuViewer icon.

### tools\msix\identity.example.json, tools\msix\priconfig.xml (new)

- The identity template (values starting with `REPLACE` count as missing) and the PRI config: the
  default qualifiers and the folder indexer (`filenameAsQualifier`), without the `<packaging>`
  section so everything lands in one `resources.pri`.

### docs\store.md (new)

- How to build; where the three identity values are in Partner Center; the version rule with
  examples; what is in the package; the submission checklist (privacy policy URL with a text that
  says NuViewer has no network code and points at docs\TRUST.md, the runFullTrust reason to paste,
  age rating, screenshots, certification notes naming realesrgan and gphoto2 and that no driver is
  included, Remacri non-commercial so the app stays free, donations only without anything in
  return - policies 10.8.1/10.8.2); local test install (Developer Mode, loose register) as the
  user's own decision; the differences from the setup version.

## How I checked it

Everything ran in `target\round2\P2tmp` (`$env:TEMP` pointed there), Windows PowerShell 5.1, no
build of the Rust code (the present `target\release` exes were used).

- `powershell -File tools\package-msix.ps1 -SelfTest` ->
  `version rule self-test: 12 cases map as documented, each higher than the one before, and 10 bad versions are refused.` (exit 0).
  With `-PackageVersion 1.10.1.0` it also says it passes; with `1.10.1` it stops.
- Full TEST package: `... -OutDir $env:TEMP\out` ->
  `NuViewer-0.10.0-alpha1-x64-TEST.msix (119,486 KB) sha256 E7C68C96DEC490B6A685606D07A59EAFA4AEE26FFFA99071652B31B829C20386`,
  `Store version 1.10.1.0 (from app version 0.10.0-alpha1); 294 file types; 8 languages.`,
  `Package creation succeeded` (validation on), and
  `checked: all 198 files unpack with the same names and SHA-256 hashes.`
  Manifest read back from the package: 294 `<uap:FileType>` entries, no `.ttf`/`.fon`,
  `Resources: en-US, th, de, es, fr, ja, pt-BR, zh-CN`,
  `<desktop:StartupTask TaskId="NuQuickStartup" Enabled="false" DisplayName="NuQuick" />`,
  one `rescap:Capability`, `resources.pri` present.
- `-WithoutRemacri` -> 196 files, 89,248 KB (the two `remacri-4x` files gone), unpack check passed.
- `-NoEngine` -> 183 files, 45,288 KB (the 15 engine files gone), unpack check passed.
- `identity.json` with `IdentityName "x"` -> stops with
  `IdentityName 'x' must be 3-50 letters, digits, dots or dashes`; the same file with
  `-IdentityName Good.Name` goes on (and stops at the missing exe of a bogus `-BinDir`). The file
  was removed afterwards.
- The SDK tools came from `C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64`.

What makeappx itself rejected while I tried things:
- `.ttf` and `.fon` file type associations ("Applications can't register for the ".ttf" file type association") - left out, the other 294 of assoc.rs's 296 are accepted.
- `uap:SupportedVerbs` in `uap:FileTypeAssociation` (schema error C00CE014: only
  `SupportedFileTypes` is expected). Verbs would need the uap2/uap3 namespace and would only repeat
  the default "open" verb, so there are none; `Parameters="&quot;%1&quot;"` on the uap3 association
  does the important part.

## What I could not do

- Not installed or registered, so no runtime test of the file activation. What it does is
  documented: a file activation starts the exe with the file path as the first argument
  ("Integrate a packaged desktop app with File Explorer" / MSIX docs; the same for the Syncfusion
  MSIX book), and `nuviewer/src/main.rs:2180` reads the first argument that is not a `--` flag, so
  `"%1"` as the only argument is exactly what it accepts. The manifest comment and docs\store.md
  record this.
- No signing, no certificate, no Developer Mode change (as the task says).
- `-Build` was not run (another agent was changing the code; the task said not to build).

## Needs another file

None.

# P4 / P5 - the texts for the Microsoft Store

## What P4 changed

P4 edited `docs\TRUST.md`, `docs\store.md`, `docs\privacy.md` and `tools\package-msix.ps1` (all dated 2026-12-20) and stopped before
writing its log. Only TRUST.md has an earlier copy on disk (the one in the 12-19 portable zip), so that one was compared line by line;
the others are described as they now stand.

- `docs\TRUST.md` (`:12`, `:19-48`, `:67`, `:97-99`, `:107-110`): the "No network code" promise now says the code "opens no network
  connection and uses no socket" (before: "never connects to the Internet"), and the short "Four optional things start another program"
  paragraph was replaced by the full list of what it can start: winget and Zadig (with what they download and only after a click), its
  own six programs and `--tasks`, FFmpeg, 7-Zip/tar, Ghostscript and the 3D converters, gphoto2/robocopy/PowerShell, the shutdown tools,
  plug-ins and the external editor, and Windows itself - then the sentence that only those (and the website/support links) can use the
  Internet. The `crash.log` row was added to the "what it writes" table (`:67`), and the "Run it with no network" and the signing
  paragraphs were updated (certificate store / USB token / SimplySign, `:97-99`, `:107-110`).
- `docs\store.md`: the submission texts. The checklist now carries the privacy policy URL with a short summary of the policy
  (`:118-130`), the runFullTrust reason (`:131-142`), the age rating, screenshots and the certification notes naming realesrgan,
  gphoto2 and the winget/browser exception (`:143-163`); `:93` says the package carries `privacy.md`.
- `docs\privacy.md`: the privacy policy the Store asks for (a URL is required for Win32 products), English and Thai, dated 2026-12-20:
  nothing is collected; what is stored on your PC; camera/screen/clipboard; what can use the Internet only when started; how to delete
  everything; contact.
- `tools\package-msix.ps1`: `privacy.md` joined `$docFiles` (`:257`) and the header comment (`:18-19`), so the .msix carries the
  policy. P4 also left `target\round2\P4tmp\msixtest` - fake 0-byte exes and 3-byte docs - to run the script's staging without a build.

## What I changed (P5)

- `docs\privacy.md` - "What is stored on your PC" completed (English `:15-29`, Thai `:73-87`, same 15 items in the same order):
  - the programs' own state files: `gallery.ini` (NuGallery's last folder - a file path), `window.ini`, `window-nuimporter.ini`,
    `<program>.window.ini` and `nuquick-pos.txt`;
  - `presets`, `lang`, `plugins` (the plug-in folder) and `live2d`;
  - kept originals in `undo` (picture copies and their journal, pruned after a week);
  - the tasks line now says it holds file paths (and temporary PNG copies);
  - `transfers` (NuImporter: settings, checklist, log - file paths - and history), `convq` (queued file paths),
    `decode-stats.txt`, `tools\zadig.exe`, and the temporary files beside a file while it is saved (`.NAME.nuviewer-tmp`,
    `NAME.nunote-tmp`).
  Items that hold file paths or picture copies say so.
- `docs\privacy.md` - "How to delete everything" (English `:50`, Thai `:108`): a cache folder moved to another drive is not removed by
  the uninstall (`NuViewer-cache` in the chosen folder); delete it yourself. The Store line stays as it was (true for the package's
  own folder).
- `docs\store.md` - the runFullTrust text (`:131-142`): every line had 6 leading spaces except eight lines with 7; all are 6 now.
- `docs\store.md` - the settings sentence (`:176-183`): "the two do not share settings" was wrong. A packaged program sees the real
  AppData folder merged with the package's own, so a settings file an installed copy already wrote can be read by the Store version
  on its first start; once changed, the change goes to the package's own copy and the installed copy keeps its own file.
- This section.

## How it was checked

No cargo, no build, no program started; only the four files above were written.

- TRUST.md: `docs\TRUST.md` was extracted from `dist\NuViewer-0.10.0-alpha1-portable-win64.zip` into `target\round2\P5tmp`
  (`TRUST-before.md`) and compared with `Compare-Object` against the current file - that is where the P4 list above comes from.
- Every path added to privacy.md was checked in the source (grep): `settings.rs:433`, `winstate.rs:22,63`, `winpos.rs:92`,
  `nugallery\src\state.rs:89`, `nugallery\src\ops.rs:63`, `nueditor\src\flow.rs:91-97`, `nv-editor\src\preset.rs:18`,
  `nv-anim\src\cubism.rs:119`, `nv-text\src\lib.rs:67`, `nv-codecs\src\cachedir.rs:38`, `nv-core\src\quick_edit.rs:41-47`,
  `nv-core\src\thumbs.rs:32`, `nv-core\src\archive_tools.rs:678`, `nv-codecs\src\webpage.rs:154`, `nv-core\src\ffmpeg.rs:91`,
  `nv-codecs\src\midi.rs:492`, `nv-codecs\src\model_more.rs:1034`, `nv-core\src\jobs.rs:805`, `nv-core\src\convert_log.rs:88`,
  `nuimporter\src\app\transfer.rs:969-984`, `nv-core\src\quick.rs:212-215`, `nv-codecs\src\stats.rs:90`, `nv-win\src\shell.rs:165`,
  `nv-win\src\crash.rs:12`, `nv-core\src\plugins.rs:2`. The week for `undo` is `nuviewer\src\main.rs:2259` and `nugallery\src\main.rs:153`.
- No "recent files" list exists in the source (grep "recent"), so none was added.
- store.md indentation: measured every line of the block with PowerShell (leading-space count): all 11 continuation lines are 6.
- privacy.md: both language lists have 15 items, in the same order and with the same paths.

## What I could not do

- Compare `store.md` or `privacy.md` with their pre-P4 versions: no earlier copy exists on disk (they are not in the portable zip).
- Run `tools\package-msix.ps1` again: the task forbids a build, and it needs the release exes and the SDK.

## Lines for README.md / CHANGELOG.md (not changed)

- README.md, in the dist list beside the setup and the portable zip:
  `- dist\NuViewer-<version>-x64.msix: the Microsoft Store package (tools\package-msix.ps1; see docs\store.md).`
- README.md, where the docs are listed: `The privacy policy is docs\privacy.md (English and Thai): nothing is collected and
  nothing leaves your PC.`
- CHANGELOG.md, under Unreleased > Added: `- **A Microsoft Store package (MSIX) with its submission texts.** tools\package-msix.ps1
  builds dist\NuViewer-<version>-x64.msix from the release programs (manifest, logos, resources.pri, the Store's 4-part version);
  docs\store.md has the steps and the texts to paste (privacy policy URL, runFullTrust reason, certification notes).`
- CHANGELOG.md, under Unreleased > Added: `- **A privacy policy, docs\privacy.md** (English and Thai): every file the programs keep
  on your PC and which ones hold file paths or picture copies, what can use the Internet only when you start it, and how to delete
  everything - including a cache folder you moved to another drive, which the uninstall leaves alone.`

# P7 - no Zadig notice in the Store package

Files: `tools\package-msix.ps1`, one sentence in `docs\store.md`, this section. No build, no cargo,
no package was made.

## What I changed

- `tools\package-msix.ps1:164-166` (`Assert-PackageContents`): every file whose name starts with
  `zadig` is refused now, whatever its extension. It is a check of its own before the
  driver-installer one, so the `.txt`/`.md` exemption no longer applies to it; `dpinst`, `devcon`,
  `wdi-simple`, `winusb` and `libwdi` keep that exemption. The `zadig\` folder check stays
  (`:173-175`).
- `tools\package-msix.ps1:265-276` (staging): `docs\third-party` is copied file by file and every
  file named `zadig*` is skipped (still recursive: a subfolder keeps its relative path). The Store
  package has no Zadig, so its NOTICE text does not belong in it.
- `tools\package-msix.ps1:18-21` (header comment): the "NOT in it" list now reads
  "Zadig (nor its NOTICE)".
- `docs\store.md:97-99`: one sentence after the "Not in it" list - Zadig's NOTICE file stays out
  with it, and no file named `zadig*` is accepted, text files included.

## Why

The whole `docs\third-party` folder went into the MSIX staging folder, so `zadig-NOTICE.txt`
("Bundled third-party software: Zadig") was in a package that has no Zadig. The content check let
it through too: the Zadig pattern only applied to files that were not `.txt`/`.md`, so a Zadig
notice (or README) was never refused.

## How I checked it

All in `target\round2\P7tmp`, Windows PowerShell 5.1, no build, no cargo.

- Parse check (`[System.Management.Automation.Language.Parser]::ParseFile`) on the script:
  `parse: no errors (3074 tokens).`
- `powershell -File tools\package-msix.ps1 -SelfTest` -> `version rule self-test: 12 cases map as
  documented, each higher than the one before, and 10 bad versions are refused.` (exit 0).
- `Assert-PackageContents` loaded alone from the script (its AST function text, so the main part
  does not run) and called on fake folders under `target\round2\P7tmp\assert-check`:
  - a folder with `nuviewer.exe`, `docs\privacy.md`, `docs\third-party\gphoto2-NOTICE.txt` and
    `lang\en.txt`: passes.
  - the same plus `docs\third-party\zadig-NOTICE.txt`: refused,
    `Zadig file: docs\third-party\zadig-NOTICE.txt`.
  - plus `docs\third-party\zadig-NOTICE.md`: both refused, `Zadig file: docs\third-party\zadig-NOTICE.md`
    and `Zadig file: docs\third-party\zadig-NOTICE.txt`.
  - a `zadig\` folder: still refused, `Zadig folder: zadig`.
- The staging loop ran on the real `docs\third-party` into `target\round2\P7tmp\stage-check`:
  source 7 files, staged 6 - `zadig-NOTICE.txt` is the only one left out; `dependencies.csv`,
  `gphoto2-NOTICE.txt`, `keyline-icons-LICENSE.txt`, `LGPL-rawler.md`, `libsai-LICENSE.txt` and
  `upscale-NOTICE.txt` are there.

## What I could not do

- No MSIX was packed (the task said not to): the staging change was checked by running its loop
  alone, and the content check on fake folders, not by building a package.

## Needs another file

None.

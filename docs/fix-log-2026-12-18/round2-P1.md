# P1 - the programs in a Microsoft Store (MSIX) package

Id: P1. Everything below was done only in the files the task gave me.

## What changed

### 1. `nv_win::package` (new)

- `crates/nv-win/src/package.rs` (new, 147 lines):
  - `is_packaged()` (:23): `GetCurrentPackageFullName` with a null buffer; success or `ERROR_INSUFFICIENT_BUFFER` (122) means a package
    identity, `APPMODEL_ERROR_NO_PACKAGE` (15700) means none. Asked once and cached in a `OnceLock`. No environment variable can
    change it - the decision is a pure function, `packaged_from_code(code)` (:35), which the unit tests call with the codes.
  - `FileTypes::{OwnRegistry, StoreManaged}` + `file_types(packaged)` (:49) and `may_write_user_registry(packaged)` (:59): the pure
    decisions every file-type place uses.
  - `external_path(path)` (:66) + `external_path_in(...)` (:87): the real path of a file this program wrote under
    `%APPDATA%`/`%LOCALAPPDATA%` - `ApplicationData::Current().LocalCacheFolder()` + `Roaming` / `Local` - for handing to another
    program that is not in the package.
  - `started_by_startup_task()` (:99): `AppInstance::GetActivatedEventArgs()`, kind `StartupTask` (only asked when packaged).
  - 3 unit tests (:108-146): the result codes, the file-type decision, the path mapping (roaming, local, unrelated, look-alike prefix).
- `crates/nv-win/src/lib.rs:13`: `pub mod package;`
- `crates/nv-win/Cargo.toml`: features `Win32_Storage_Packaging_Appx` (GetCurrentPackageFullName), `ApplicationModel_Activation`
  (ActivationKind), `Storage_Search` (ApplicationData::LocalCacheFolder needs it in windows 0.62).

### 2. File types

- `crates/nv-win/src/assoc.rs`:
  - `open_default_apps_settings()` (:199): in a package the plain `ms-settings:defaultapps` (there is no NuViewer page of our own
    there); otherwise the old `ms-settings:defaultapps?registeredAppUser=NuViewer`.
  - `apply_and_report()` (:232): in a package it writes nothing and returns the Store sentence with "open Settings = true".
- `nuviewer/src/main.rs`: `associate_dialog` (:2052), `file_associations` (:2070) and `explorer_menu` (:2110) each return early in a
  package with the sentence (and open Default apps); no registry write runs. `--unregister` also writes nothing.
- `nuviewer/src/settings_ui.rs`:
  - page 2 (:551): in a package one sentence (`store.file_types`) and one button `T_STORE_DEFAULTS` (:556, opens Default apps)
    instead of the check-box list, Select all/none and Apply; outside a package exactly the old page.
  - `T_STORE_DEFAULTS` handled at :690.
- `nuviewer/src/settings_more.rs`:
  - the "Add to Explorer's right-click menu" / "Remove" buttons are not created in a package (:472);
  - `explorer_state()` (:493) shows `store.explorer_menu` in a package instead of reading the registry.

### 3. NuQuick "start with Windows"

- `crates/nv-win/src/quick.rs`:
  - `STARTUP_TASK_ID = "NuQuickStartup"` (:24).
  - `StartupState` (:78) with `is_on`, `note_key` (the nv-text key for DisabledByUser / DisabledByPolicy) and `locked`;
    `startup_state_from_code(code)` (:110) maps StartupTaskState 0/1/2/3/4 (pure, 3 unit tests at :252-285).
  - `startup_state()` (:141): outside a package the Run key as before; inside one `StartupTask::GetAsync(STARTUP_TASK_ID)`,
    cached in an `AtomicU8` (:121). `startup_enabled()` (:160) keeps its old name for the callers; `startup_note()` and
    `startup_locked()` (:165-174) feed the UI.
  - `set_startup()` (:176): Run key outside a package, `set_packaged_startup()` (:196) inside one (`RequestEnableAsync`, `Disable`;
    the manifest may also declare the task enabled, in which case Windows shows it in Startup apps).
  - `wait_joined()` / `run_winrt()` (:225-241): the WinRT calls are *started* on the calling (STA) thread and their results awaited on
    a worker thread that is an MTA (`CoInitializeEx(MTA)`), so waiting never needs the caller's message pump and cannot deadlock;
    every wait has a time limit (1.5 s to read the state, 10 s to change it) and the caller is never blocked longer.
  - `open_startup_apps()` (:244): `ms-settings:startupapps`.
- `nuviewer/src/quick_agent.rs`: `startup_locked()` (:15); `status()` (:24) and `status_after()` (:33) add Windows' own reason
  (turned off by the user / by policy) instead of promising a change that will fail.
- `nuviewer/src/settings_ui.rs`: on the Space preview page a button `Q_STARTUP_LINK` (:437, opens Startup apps) appears when Windows
  keeps it off; handled at :689.
- `nuquick/src/main.rs`: the tray menu's "Start with Windows" opens Startup apps when it is locked (:472), and the
  "Install WinUSB driver..." item is not added in a package (:443).

### 4. Zadig

- `crates/nv-win/src/shell.rs`:
  - `zadig_path()` (:144) now returns `Result`: in a package a clear error (`store.zadig`), nothing is looked for;
  - `open_zadig()` (:164) returns that error before any download in a package (never downloads there).
- `nuquick/src/main.rs` (:443): the menu item is not shown in a package.
- `nuimporter/src/app/camera_tools.rs` `install_winusb()` (:147): in a package it sets the status line to `store.zadig` ("direct
  capture of some cameras needs the version from the website") instead of launching anything.

### 5. Paths handed to other programs

- `crates/nv-win/src/shell.rs` `reveal_in_explorer()` (:135): the path is resolved with `package::external_path` first, so Explorer
  (not in the package) is pointed at the package's real folder. This one fix covers every caller in every program (viewer, gallery,
  editor, importer, tasks).
- `nuviewer/src/settings_more.rs`: "Open the folder" of the cache (:260) and "Open the folder for it" (Live2D, :284) resolve the
  folder the same way; the language folder button (:527) goes through `reveal_in_explorer`, so it is covered too.

### 6. Silent start from the startup task

- `nuquick/src/main.rs:619`: `--silent` *or* `package::started_by_startup_task()` decides whether the tray balloon is shown: a start
  by the startup task carries no command line at all.

### 7. Texts

- `crates/nv-text/lang/en.txt` and `th.txt` (Thai, appended before the last help lines): `store.file_types`,
  `store.open_default_apps`, `store.explorer_menu`, `store.startup_by_user`, `store.startup_by_policy`,
  `store.open_startup_apps`, `store.startup_failed`, `store.startup_timeout`, `store.zadig` (9 keys, same keys in both files).

## How it was checked

Built and tested with `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`:

- `cargo build -j 2 -p nuviewer -p nuquick -p nuimporter`: 0 errors, 0 warnings.
- `cargo test -j 2 -p nv-win -p nuviewer -p nuquick -p nuimporter -p nv-text`: 131 passed, 0 failed, 1 ignored
  (nv-win `clipboard_history_probe`, ignored before this change; nv-win 71 passed of 72, nv-text 16, nuviewer 29,
  nuquick 1, nuimporter 14). 0 warnings.
- `cargo test -j 2 -p nv-core --test trust`: 3 passed, 0 failed (`no_source_file_opens_a_network_connection` included: no network
  code was added).
- On copies of the debug exes in `target\round2\P1tmp\bin`, with `TEMP` under `target\round2\P1tmp\temp`:
  - `tools\test\e2e-fit.ps1 -Dir ...\bin`: 7 passed, 0 failed;
  - `tools\test\e2e-view-lock.ps1 -Exe ...\bin\nuviewer.exe`: 9 passed, 0 failed;
  - `tools\test\e2e-settings-size.ps1 -Exe ...\bin\nuviewer.exe -Shots ...\shots`: 138 passed, 0 failed (both 1366x768 and
    1280x800 work areas, all 15 pages).

What could not be checked here: the packaged branches themselves. This machine has no MSIX package and installing one is
forbidden by the task, so `is_packaged()` is false in every run above. The WinRT parts (package identity, StartupTask, AppInstance,
ApplicationData) were written against the windows 0.62 bindings and the Microsoft documentation (a packaged desktop app gets no
consent dialog from RequestEnableAsync), and their pure decision functions are unit-tested; the real package run is left for the
release e2e.

## Needs another file (found, not fixed - not in my file list)

- `nuimporter/src/app/layout.rs:348,775`, `draw.rs:741`, `tips.rs:241`: the "Install WinUSB driver" button is drawn from the
  layout; it must be *hidden* in a package. I could only make its click show the Store message (`camera_tools.rs`).
- `crates/nv-codecs/src/webpage.rs:180-224`: the headless Edge/Chrome is handed `--user-data-dir` and `--screenshot` under the
  cache folder (`%LOCALAPPDATA%\NuViewer\pages`). The browser is not in the package, so in a package it writes the real folder while
  the program reads the package's private one: HTML previews would find no picture and fall back to the text card. Fix: pass
  `nv_win::package::external_path(...)` of those two paths (or a temp folder).
- `crates/nv-win/src/crash.rs:34`: the crash message shows the `%LOCALAPPDATA%` path; in a package the file is in the package's
  LocalCache, so the user would look in the wrong place. Only a hint text - the log itself is written fine - and I did not want to
  call WinRT from a panic path.
- `nugallery/src/menus.rs:996-997` ("Plugins folder"): it creates `%APPDATA%\NuViewer\plugins` and hands the path to `open_url`,
  which only accepts http(s) - so it does nothing today, in or out of a package. It should use `reveal_in_explorer` (which now
  resolves the package path).
- Not a bug: `nugallery/src/menus.rs:980` (Explorer on a picture folder), `nuimporter/src/app/input.rs:821` (a folder the user
  typed), the external-editor command and NuQuick's `open_default` all hand over user paths, never the program's own
  `%APPDATA%`/`%LOCALAPPDATA%` data, so they need no change.
- `setup/src/install.rs` writes HKCU (shortcuts, uninstall entry), but setup.exe is not the packaged app and the task says the
  setup/portable versions stay exactly as they are.

## Writes next to the exe, HKCU writes - the search

Searched every `.rs` for `current_exe()`, `with_file_name`, `APPDATA`/`LOCALAPPDATA`, `RegCreateKey`/`RegSetValue`/`HKCU` and
`explorer.exe`/`ShellExecute`.
- Writes next to the exe: none found. The program folder is only read (sibling exes, `docs\error-codes.md`, upscale models, the
  Live2D DLL). Portable mode would create `Data\` there, but it needs a marker file that cannot be added to the read-only
  WindowsApps folder, and `portable::init` already falls back when the folder is not writable.
- HKCU writes: `nv-win/registry.rs`, `nv-win/quick.rs` (Run key), `nv-win/explorer_menu.rs` and `setup` - all covered above or
  not part of the package.
- `%APPDATA%`/`%LOCALAPPDATA%` paths handed to another program: the list above (Explorer reveals, browser for pages, crash hint,
  plugins folder).

## Cleanup

The scratch folders and exe copies under `target\round2\P1tmp` were removed at the end; nothing under the shared `target\debug`
was touched.

# P3 - review of P1 and fixes

Id: P3. Only the files the task gave me were edited. P4 edits other docs at the same time; this section is the only one I wrote.

## 1. Stale startup state (bug)

- `crates/nv-win/src/quick.rs:122` `REMEMBER_FOR = 2 s`; `:125` `TASK_STATE` is now a `Mutex<Option<(Instant, StartupState)>>`
  (was one `AtomicU8` that never expired: a "locked" state could never be left for the life of the process).
- `:127` `remember` stores the state with the time, `:131` `remembered` only returns it while it is young, `:137` `fresh`
  is the pure expiry decision (`now.saturating_duration_since(when) < max_age`); test `:278` `a_remembered_state_expires`
  checks a young entry (500 ms) is returned, a stale one (5 s) is not, and nothing remembered is `None`.
- After a change through `RequestEnableAsync` / `Disable` the new state is stored again (`:217`), so the menu shows it at once.

## 2. external_path maps too much

- `crates/nv-win/src/package.rs:68` `external_path` now maps only when the mapped file exists; `:106` `external_path_in`
  takes the existence check as a parameter (`exists: impl Fn(&Path) -> bool`) and falls back to the original path.
  Test `:151` covers mapped-and-present, mapped-but-absent (a setup version's real file), unrelated paths and a
  look-alike prefix.
- `:85` `local_cache_folder` no longer uses WinRT: `GetCurrentPackageFamilyName` (length asked first, then the buffer)
  + `%LOCALAPPDATA%\Packages\<family>\LocalCache`. Plain Win32, so it is cheap and safe on any thread (item 6 relies on that).
- `crates/nv-win/Cargo.toml`: removed the `Storage_Search` feature (only `ApplicationData::LocalCacheFolder` needed it);
  `Storage` stays for `share.rs` / `transfer.rs`. The build accepts it.

## 3. The browser gets a folder it can see

- `crates/nv-codecs/src/webpage.rs:184`: after `create_dir_all` the `pages` folder is resolved with `outside_folder`, and
  `--user-data-dir` and `--screenshot` are built from that path; the picture is read back from the same `tmp` path.
  Outside a package the paths are the same values as before (the function returns the input untouched).
- `:237` `outside_folder`, `:245` `package_local_cache` (same Win32 calls as item 2), `:265` `mapped_to_cache` (pure, with
  the existence check as a parameter; test `:318`).
- Why this way: `nv-codecs` and `nv-win` share no crate (checked their dependency lists: nv-codecs -> nv-anim, nv-win ->
  nv-text), so a helper in "a crate both already use" does not exist, and a registered function pointer would need a
  registration call in every program's startup - files outside this task. The few lines are therefore in each crate, each
  with its own pure test, and `nv-codecs` does not depend on `nv-win`.
- `crates/nv-codecs/Cargo.toml`: added the `Win32_Storage_Packaging_Appx` feature for `GetCurrentPackageFamilyName`.

## 4. NuImporter: no WinUSB button in a package

- `nuimporter/src/app/layout.rs:348`: `winusb_btn` is only given a rectangle when `winusb_offered(is_packaged())`;
  `:854` `winusb_offered(packaged) = !packaged` is the pure decision, tested at `:864-865` for both values.
  With the empty rectangle `draw.rs:741` draws nothing, `hit_at` (`layout.rs:777`) never returns `Hit::WinUsbBtn`,
  so the tips (`tips.rs:241`, driven by `hot`) and the click (`input.rs:895`) cannot happen either, and the button
  is not a text field, so there is no keyboard focus on it to skip. `camera_tools.rs:147` keeps its packaged guard.

## 5. "Plugins folder" opens the folder

- `crates/nv-win/src/shell.rs:144` `open_folder`: resolves `external_path` (in a package Explorer must see the real
  folder) and starts `explorer.exe` on the folder itself - not `/select` in its parent.
- `nugallery/src/menus.rs:998` "Plugins folder": was `open_url(<folder>)`, which only accepts http(s) and so did
  nothing at all; now `open_folder` after `create_dir_all`.
- `nugallery/src/menus.rs:980` "Open folder in Explorer": was its own `explorer.exe` call; now the same helper.

## 6. Crash message shows the real place

- `crates/nv-win/src/crash.rs:36` `fatal()` shows `package::external_path(&log_path())` (not the panic hook, which is
  unchanged): in a package the log is in the LocalCache and the real %LOCALAPPDATA% would mislead the user.

## How it was checked

`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, `-j 2`:

- `cargo build -p nuviewer -p nugallery -p nuimporter -p nuquick -p nueditor -p nunote`: finished, 0 warnings.
- `cargo test -p nv-win`: 71 passed, 0 failed, 1 ignored (the ignored clipboard-history probe, as before).
- `cargo test -p nv-codecs webpage`: 4 passed, 0 failed (the 3 old ones + the new mapping test).
- `cargo test -p nuimporter`: 15 passed, 0 failed (14 before + the new WinUSB test).
- `cargo test -p nugallery -p nuquick -p nuviewer`: 140 + 1 + 28 + 1 passed, 0 failed.
- `cargo test -p nv-core --test trust`: 3 passed, 0 failed.

No e2e script was in this task's list, so none was run. The packaged branches themselves could not be run on this
machine (no MSIX package is installed); their decisions are the pure functions the tests above cover.

## Needs another file (found, not fixed - not in my file list)

- `nuviewer/src/mouse.rs:892` (`MENU_PLUGIN_FOLDER`) still calls `open_url` with the plugins folder, so it does nothing:
  it should use `nv_win::shell::open_folder` like the gallery's menu.
- `nuviewer/src/settings_more.rs:264` (cache folder) and `:288` (core folder) have their own `explorer` +
  `external_path` calls; they could use `nv_win::shell::open_folder` now that it exists.

# P6 - the viewer's "Plugins folder" command

Id: P6. Only the files the task gave me were edited (`nuviewer/src/mouse.rs`, `nuviewer/src/settings_more.rs`).
This closes the three leftovers P3 noted at the end of its section.

## What changed

### 1. `nuviewer/src/mouse.rs:889-894` `MENU_PLUGIN_FOLDER`

- Cause: `nv_win::shell::open_url` only starts the browser for http(s) addresses (`crates/nv-win/src/shell.rs:127`), and it was
  given a folder path, so the command did nothing.
- Now `create_dir_all` on `nv_core::plugins::plugins_dir()` (kept) and then `nv_win::shell::open_folder(&dir)`, the same as
  `nugallery/src/menus.rs:994-999`. `open_folder` resolves the package path itself, so in a package Explorer sees the real folder.

### 2. `nuviewer/src/settings_more.rs` cache and Live2D core folders

- `T_CACHE_OPEN` (:260-266): the `std::process::Command::new("explorer").arg(nv_win::package::external_path(&dir))` call is now
  `nv_win::shell::open_folder(&dir)`; `create_dir_all` stays. `open_folder` does the same `external_path` resolution internally
  (`crates/nv-win/src/shell.rs:144-147`), so the behaviour is unchanged.
- `T_CORE_FOLDER` (:284-290): the same replacement for the Live2D core folder (`nv_anim::cubism::user_folder()`).
- `open_url` is still used for the real web pages in the same file (:216, :283, :551-553), so it was not removed.

## How it was checked

`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, `-j 2`:

- `cargo build -j 2 -p nuviewer`: finished in 3m 21s, 0 errors, 0 warnings.
- `cargo test -j 2 -p nuviewer`: 28 unit tests + 1 `formats` test passed, 0 failed.

No e2e script was in this task's list, so none was run. Opening Explorer cannot be checked without showing windows on the
user's screen (not allowed); the change only swaps the call for a helper that was already built and used by the gallery.

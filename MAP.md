# MAP

Where everything lives, one page. Read this first, then the document named for the part you work on.
`HANDOFF.md` is the long history (1,500+ lines): search it, don't read it whole.

## Programs (the exes)

- **NuViewer** - `nuviewer/src` - the picture viewer: HUD, compare, 360 / turntable, video, layers, frames, read mode.
  Entry `nuviewer/src/main.rs`; `nuviewer.exe --tasks` runs NuTasks (`nuviewer/src/tasks/mod.rs`).
- **NuGallery** - `nugallery/src` - the folder browser and gallery: thumbnails, tree, details, file commands, batch tools.
  Entry `nugallery/src/main.rs`; it opens pictures in NuViewer and NuEditor.
- **NuEditor** - `nueditor/src` - the picture editor; the engine behind it is `crates/nv-editor`.
- **NuImporter** - `nuimporter/src` - brings pictures in from the clipboard, files, drives / cards and cameras.
- **NuQuick** - `nuquick/src` - Space-bar preview for Explorer and the desktop (`docs/nuquick.md`).
- **NuNote** - `nunote/src` - the small text / Markdown notepad (`nunote/src/main.rs` with the `highlight`, `markdown` and `textfile` modules).
- **Setup / uninstaller** - `setup/src` - the installer; its payload is packed by `setup/build.rs`.

## Shared crates

- `crates/nv-core` - platform-independent core: settings, jobs, convert, file operations, archives, collections, gallery model, loader.
- `crates/nv-codecs` - every picture / animation / archive / model decoder behind one entry point.
- `crates/nv-render` - the Direct3D 11 renderer (display, output, mesh, spine).
- `crates/nv-win` - the thin Win32 layer: windows and message loop, dialogs, menus, shell, capture, registry, clipboard.
- `crates/nv-text` - all on-screen text (i18n) and the skins.
- `crates/nv-editor` - the editing engine (recipe, ops, engine, scopes, export, presets).
- `crates/nv-media` - video and sound through Media Foundation.
- `crates/nv-anim` - Spine and Live2D animation (pose, raster).
- `tools/mock-cubism` - a mock Live2D Core used by tests.

## Where a topic lives

| Topic | Start at | Also |
|---|---|---|
| Settings | `crates/nv-core/src/settings.rs` | the Settings window: `nuviewer/src/settings_ui.rs`, `nuviewer/src/settings_more.rs`; sizes checked by `tools/test/e2e-settings-size.ps1` |
| Jobs / NuTasks | `crates/nv-core/src/jobs.rs` | `nuviewer/src/tasks/mod.rs`, `nuviewer/src/tasks/view.rs` - NuTasks is the only writer of the queue |
| Convert | `crates/nv-core/src/convert.rs`, `crates/nv-core/src/convert_plan.rs`, `crates/nv-core/src/convert_log.rs` | dialog: `nugallery/src/batch_ui.rs`; editor export: `crates/nv-editor/src/convert.rs` |
| Decoders / formats | `crates/nv-codecs/src/lib.rs`, `crates/nv-codecs/src/formats.rs` | the user list: `docs/formats.csv` -> `website/formats.html` (`website/build-formats.ps1`); add-ons: `docs/addons.md` |
| Render | `crates/nv-render/src/display.rs`, `crates/nv-render/src/output.rs` | HDR: `docs/hdr.md` |
| Lost graphics device | `crates/nv-render/src/loss.rs` (notice it, make a new device, when to retry) | one `device_lost.rs` per program puts its own things back: `nuviewer/src`, `nugallery/src`, `nueditor/src/app`, `nuimporter/src/app`; `tools/test/e2e-device-lost.ps1` tests all four |
| i18n / text | `crates/nv-text/src/lib.rs`, `crates/nv-text/src/registry.rs` | language files `crates/nv-text/lang/*.txt`; read `docs/localization.md`; audit `tools/lang-audit.py` |
| Skins | `crates/nv-text/src/skin.rs` | |
| Search (gallery) | `crates/nv-core/src/filesearch.rs` (the walk), `crates/nv-core/src/criteria.rs` (advanced search) | `nugallery/src/search.rs`, dialog `nugallery/src/search_ui.rs`; checked by `tools/test/e2e-gallery-search.ps1` |
| Details columns | `crates/nv-core/src/facts.rs` (size, fps, codec, tags of a file) | `nugallery/src/columns.rs`, `nugallery/src/facts_ui.rs` (background reading); checked by `tools/test/e2e-gallery-columns.ps1` |
| Help / About | `crates/nv-core/src/about.rs` (credits data) | help pages: `nuviewer/src/hud.rs`, `nugallery/src/draw.rs` |
| Menus | `crates/nv-win/src/menu.rs` (popup painter), `crates/nv-win/src/menubar.rs` (bar) | per program: `nugallery/src/menus.rs`, `nuviewer/src/menubar.rs`, `nueditor/src/app/chrome.rs` |
| Error codes | `docs/error-codes.md` | shipped in the package as `docs\error-codes.md` |
| E2E tests | `tools/test/*.ps1` | helpers in `tools/test/lib.ps1`; every script takes `-Exe` and uses temporary settings; `tools/test/job.ps1` closes every program a script started, `tools/test/check-leftovers.ps1 -Dir` lists what is still running |
| Packaging | `tools/package.ps1` | read `docs/INSTALL.md`; the installer payload list is `setup/build.rs` |

## Documents to read first

- `README.md` - the short overview.
- `docs/guide.md` - the full manual of the programs (the short front page is `README.md`).
- `docs/INSTALL.md` - install, package, portable copy, file types.
- `docs/localization.md` - how text and languages work.
- `docs/formats.csv`, `docs/addons.md`, `docs/plugins.md` - what opens what, and what needs an add-on.
- `docs/error-codes.md` - the NV-xxxx codes the messages use.
- `docs/nueditor.md`, `docs/importer.md`, `docs/media.md`, `docs/hdr.md`, `docs/upscale.md`, `docs/nuquick.md` - per-part notes.
- `docs/TRUST.md` - signing and SmartScreen.
- `docs/qa-report-2026-12-18.md` - the latest review; `HANDOFF.md` - the full history (search it).

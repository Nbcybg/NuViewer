# NuViewer redesign: direction (unslop pass, proposal)

Method: [unslop](https://heydamir.design/unslop) by Damir Sokolovsky (CC BY 4.0). Mock-ups: `mockup.html` (open it with `#spine`, `#installer`
or `#viewer` at the end of the address), screenshots next to it. **Nothing in the Rust UI has been changed yet.**

## Direction (five lines)

- **Product.** NuViewer opens pictures, camera RAW, vector art, 3D models and game animation files (Spine) at once, for people who open thousands of files a day.
- **Character.** Fast, exact, quiet.
- **World.** A darkroom / light table: a neutral grey surround, so colour is judged on the picture and nowhere else.
- **Moments.** The picture itself on the neutral surround. For Spine, the scrubber with its keyframe ticks and the time readout. For the installer, the file types sorted into groups.
- **Signature.** A small monospace readout with a status dot (`3072x1920 · 1.0 MB · decoded in 238 ms`). The program already prints its timings in the title bar; this makes it the one detail only this product has.

## Audit of what exists (from screenshots of the 0.8.0 build)

| Where | Sign | Fix |
| --- | --- | --- |
| App icon (`assets/icons/*.svg`) | gradient tile, radial glow, gradient mark, gloss shine | flat tile in the surface colour, the flat `nu` monogram of `assets/logo/nulogo.svg` in the primary text colour |
| Installer | stock Win32 group boxes, 40 file types in two flat columns, long extension lists cut off, three weights of the same grey | owner-drawn: header, path field, six grouped cards with counts, quiet "Recommended / All / None", sticky footer with one primary button |
| Layer panel (`layers_ui.rs`) | lies on top of the picture, eight equal buttons (All on, Anim, Speed, Loop, PNG frames ...), no timeline, no time | docked 296 px panel, picture area shrinks to make room; playback leaves the panel |
| Spine playback | only the shared pop-up bar | movie-style transport bar under the picture (below) |
| Title bar | carries the whole readout string | file name only; the readout moves onto the canvas, top left, in mono |

## Tokens used in the mock-ups (graphite ramp)

Surfaces `#0f0f10` / `#141415` / `#19191b` / `#232325`, hairline text at 8%, text `#ededed` / `#a1a1a6` / `#85858b`, one accent `#5b8cff`
(the blue of the old icon, flat) used for selection, the scrubber and the check marks, primary button off-white with dark text.
4 px grid, rows 36, controls 32, radii 8 (controls) / 12 (cards) / 14 (window). Type: Segoe UI Variable (the system font, as now), Cascadia Mono for readouts.
Icons: one line set, 16 px, 1.5 stroke (the project's `nuviewer/icons/` set is lucide already).

## Spine player, as asked

Movie-player layout: scrubber across the full width (ticks every 0.2 s, taller on whole seconds, a time tooltip on hover), then
previous / play-pause / next, the time `0:00.62 / 0:02.00`, a three-way **Once / Loop / Ping-pong** switch right there, speed, animation, skin, snapshot.
Layers, with a filter, show all / hide all / solo, and the two exports, sit in the docked panel on the side.
Code: `nuviewer/src/spine.rs` (player state: `time`, `dir`, loop and ping-pong already exist), `controls.rs` (the bar), `layers_ui.rs` (the panel).

## Suggested order

1. Spine transport bar + docked layer panel (the part asked for first).
2. Shared tokens for the HUD, menus and settings (`nv-win/src/ui.rs`, `nuviewer/src/hud.rs`).
3. Installer (`setup/src/main.rs` + `nv-win/src/ui.rs`).
4. Icons (`crates/nv-codecs/examples/makeicons.rs` redraws the `.ico` files from the SVG).

Part of unslop by Damir Sokolovsky ([@heydamir](https://x.com/heydamir)), CC BY 4.0.

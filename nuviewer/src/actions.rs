//! Everything a key (or a menu item) can do, as `Action`s from `nv_core::keys`. `on_key` looks the pressed key up in the
//! user's `Keymap`; `perform` runs the action for the current mode (viewer / gallery).

use super::*;
use nv_core::keys::Action;
use nv_core::xmp::{Label, RateChange};
use crate::hdr_ui::EXPOSURE_STEP;
use nv_win::shell;

impl App {
    /// A key was pressed (and no text box is open): run whatever it is bound to.
    pub fn on_key(&mut self, k: u32) {
        let m = nv_win::modifiers();
        if k == 0x1B && self.pick_escape() {
            return; // Esc stops the picker / palette before it closes anything
        }
        match self.keymap.lookup(k, m.ctrl, m.shift, m.alt) {
            // Japanese reading style: the page after this one is on the left, so Left turns forward and Right turns back.
            // A video or a sound on screen: Space plays / pauses it, Shift+arrows seek.
            Some(Action::Next) if k == 0x20 && (self.media_current() || self.anim_active()) => self.perform(Action::PlayPause),
            None if m.shift && !m.ctrl && (k == VK_LEFT || k == VK_RIGHT) && self.media_nudge(k == VK_RIGHT) => {}
            Some(Action::Next) if k == VK_RIGHT && self.japanese_arrows() => self.perform(Action::Prev),
            Some(Action::Prev) if k == VK_LEFT && self.japanese_arrows() => self.perform(Action::Next),
            Some(a) => self.perform(a),
            None if self.mode == Mode::Gallery => self.gallery_key(k),
            None => {}
        }
    }

    pub fn perform(&mut self, a: Action) {
        let gallery = self.mode == Mode::Gallery;
        // A skeleton on screen is drawn again at the size it is zoomed to: its zoom keys are the player's own.
        if !gallery && matches!(a, Action::ZoomIn | Action::ZoomOut | Action::Zoom1 | Action::Zoom2 | Action::Zoom3 | Action::Zoom4 | Action::Zoom5 | Action::ZoomReset | Action::FitReset | Action::ActualSize) && self.spine_zoom_action(a) {
            return;
        }
        let files = self.folder.files.len();
        let cur = self.folder.index as isize;
        match a {
            Action::Next | Action::PageNext if !gallery => self.step(1),
            Action::Prev | Action::PagePrev if !gallery => self.step(-1),
            Action::Next | Action::NextFile if gallery => self.gallery_select(self.tile_of(self.gallery.selected) + 1),
            Action::Prev | Action::PrevFile if gallery => self.gallery_select(self.tile_of(self.gallery.selected).saturating_sub(1)),
            Action::PageNext if gallery => self.gallery_select(self.tile_of(self.gallery.selected) + self.gallery_page()),
            Action::PagePrev if gallery => self.gallery_select(self.tile_of(self.gallery.selected).saturating_sub(self.gallery_page())),
            Action::First | Action::FirstFile if gallery => self.gallery_select(0),
            Action::Last | Action::LastFile if gallery => self.gallery_select(usize::MAX),
            Action::NextFile | Action::PrevFile if self.read.on && !self.is_cbz_document() => self.step(if a == Action::NextFile { 1 } else { -1 }),
            Action::NextFile => self.navigate(cur + 1),
            Action::PrevFile => self.navigate(cur - 1),
            Action::First | Action::Last if self.doc_pages().is_some() => {
                let (_, n) = self.doc_pages().unwrap_or((1, 1));
                self.set_page(if a == Action::First { 1 } else { n });
            }
            Action::First | Action::FirstFile => self.navigate(0),
            Action::Last | Action::LastFile => self.navigate(files as isize - 1),
            Action::Gallery => {
                if gallery {
                    self.leave_gallery(true);
                } else {
                    self.enter_gallery();
                }
            }
            Action::FitReset | Action::ActualSize | Action::ZoomReset if self.is_model() => {
                self.cam = nv_render::Orbit::default();
                invalidate(self.hwnd);
            }
            // Fit and 100% are the two base views the zoom keys multiply; pressing the one that is already on switches to the other.
            Action::FitReset if !gallery => {
                let already = !self.view.base_actual && self.view.fit;
                self.view.base_actual = already;
                self.view.reset_to_base();
                self.toast(if already { "100%" } else { "Fit to screen" });
                invalidate(self.hwnd);
            }
            Action::ActualSize if !gallery => {
                let already = self.view.base_actual && !self.view.fit && (self.view.zoom - 1.0).abs() < 1e-3;
                self.view.base_actual = !already;
                self.view.reset_to_base();
                self.toast(if already { "Fit to screen" } else { "100%" });
                invalidate(self.hwnd);
            }
            Action::Zoom1 | Action::Zoom2 | Action::Zoom3 | Action::Zoom4 | Action::Zoom5 if !gallery => {
                let n = match a {
                    Action::Zoom1 => 1.0,
                    Action::Zoom2 => 2.0,
                    Action::Zoom3 => 3.0,
                    Action::Zoom4 => 4.0,
                    _ => 5.0,
                };
                if self.is_model() {
                    self.cam.zoom = n;
                } else if let Some(img) = self.view_size() {
                    let win = self.renderer.size();
                    self.view.set_multiple(img, win, n);
                    self.toast(format!("{n:.0}\u{00D7} {}", if self.view.base_actual { "of 100%" } else { "of fit" }));
                }
                invalidate(self.hwnd);
            }
            Action::ZoomReset if !gallery => {
                self.view.reset_to_base();
                invalidate(self.hwnd);
            }
            // Ctrl + / Ctrl - : one wheel notch of zoom about the middle of the window (3D: the camera moves closer / away).
            Action::ZoomIn | Action::ZoomOut if !gallery => {
                let notch = if a == Action::ZoomIn { 1.0 } else { -1.0 };
                if self.is_model() {
                    self.cam.zoom_by(notch);
                } else if let Some(img) = self.view_size() {
                    let win = self.renderer.size();
                    self.view.zoom_at(img, win, ((win.0 / 2) as i32, (win.1 / 2) as i32), notch);
                }
                invalidate(self.hwnd);
            }
            Action::RotatePlus45 => self.rotate_by(45.0),
            Action::RotateMinus45 => self.rotate_by(-45.0),
            Action::RotateCw90 => self.rotate_by(90.0),
            Action::RotateCcw90 => self.rotate_by(-90.0),
            Action::SaveRotation if !gallery => {
                self.save_rotation(true);
            }
            Action::QuickRotateLeft => self.quick_edit(nv_core::quick_edit::QuickOp::RotateLeft),
            Action::QuickRotateRight => self.quick_edit(nv_core::quick_edit::QuickOp::RotateRight),
            Action::QuickFlipH => self.quick_edit(nv_core::quick_edit::QuickOp::FlipH),
            Action::QuickFlipV => self.quick_edit(nv_core::quick_edit::QuickOp::FlipV),
            Action::ToggleViewLock if !gallery => {
                self.view_locked = !self.view_locked;
                self.toast(if self.view_locked {
                    "View locked: zoom and pan stay when you change picture"
                } else {
                    "View unlocked: each picture starts at its base view"
                });
                invalidate(self.hwnd);
            }
            Action::ComparePin if !gallery => self.pin_compare(),
            Action::CompareMode if !gallery => self.cycle_compare_mode(),
            Action::CompareLess if !gallery => self.adjust_compare(-0.05),
            Action::CompareMore if !gallery => self.adjust_compare(0.05),
            Action::ToggleSidebar if !gallery => {
                self.sidebar.pinned = !self.sidebar.pinned;
                invalidate(self.hwnd);
            }
            Action::Edit if !gallery => self.toggle_editor(),
            Action::Layers if !gallery => self.toggle_layers(),
            Action::ToggleTexture | Action::ToggleNormalMap | Action::ToggleWireframe | Action::ToggleShadow | Action::CycleShading | Action::ToggleProjection | Action::ModelRotX | Action::ModelRotY | Action::ModelRotZ
            | Action::ToggleOutline | Action::ToggleSilhouette | Action::ToggleSupport | Action::ToggleBones | Action::ToggleBoneNames | Action::ToggleTurntable
                if self.is_model() =>
            {
                self.model_key(a);
            }
            Action::FlipUp if self.is_model() => {
                self.cam.flip_up = !self.cam.flip_up;
                invalidate(self.hwnd);
            }
            Action::Fullscreen => self.toggle_fullscreen_app(),
            Action::Borderless => self.toggle_borderless_app(),
            Action::PickColour => self.toggle_pick(),
            Action::Palette => self.toggle_palette(),
            Action::Slideshow => self.toggle_slideshow(),
            Action::Shuffle => self.toggle_shuffle(),
            Action::SortCycle => self.sort_cycle(),
            Action::SortReverse => self.sort_reverse(),
            Action::FilmStrip if !gallery => self.toggle_strip(),
            Action::ReadMode if !gallery => self.toggle_read(),
            Action::ReadStartHere if !gallery => self.read_start_here(),
            Action::ReadDirection => self.toggle_read_direction(),
            Action::Dim => self.toggle_dim(),
            Action::Pano if !gallery => self.toggle_pano(),
            Action::MediaLoop => self.toggle_loop(),
            Action::MediaPingPong => self.toggle_pingpong(),
            Action::RawLook => self.toggle_raw_look(),
            Action::MediaMute => self.toggle_mute(),
            Action::MediaSpeed => self.cycle_speed(),
            Action::FrameBack if !gallery => self.frame_step(false),
            Action::FrameForward if !gallery => self.frame_step(true),
            Action::Snapshot if !gallery => self.snapshot(),
            Action::MarkIn if !gallery => self.media_mark_in(),
            Action::MarkOut if !gallery => self.media_mark_out(),
            Action::SaveTrim if !gallery => self.save_trim(),
            Action::SaveGif if !gallery => self.save_gif(),
            Action::ConvertPng if !gallery => self.quick_convert(nv_core::quick::Target::Png),
            Action::ConvertJpeg if !gallery => self.quick_convert(nv_core::quick::Target::Jpeg),
            Action::QuickUpscale if !gallery => self.quick_upscale(),
            Action::UpscaleModel if !gallery => self.upscale_by_model(),
            Action::ExposureUp if !gallery => self.change_exposure(Some(EXPOSURE_STEP)),
            Action::ExposureDown if !gallery => self.change_exposure(Some(-EXPOSURE_STEP)),
            Action::ExposureReset if !gallery => self.change_exposure(None),
            Action::SpeedUp => self.adjust_playback(1),
            Action::SpeedDown => self.adjust_playback(-1),
            Action::PlayPause => self.toggle_play(),
            Action::ToggleSequences => {
                self.settings.sequences = !self.settings.sequences;
                self.rebuild_items();
                self.toast(if self.settings.sequences { "Image sequences folded in the gallery" } else { "Every picture shown separately" });
                if self.mode == Mode::Gallery {
                    self.gallery.selected = self.items.get(self.tile_of(self.gallery.selected)).copied().unwrap_or(0);
                    self.request_thumbs();
                }
                let on = self.settings.sequences;
                let _ = Settings::change(|s| s.sequences = on);
                invalidate(self.hwnd);
            }
            Action::TogglePairs => self.toggle_pairs(),
            Action::Rate0 => self.rate(RateChange::Stars(0)),
            Action::Rate1 => self.rate(RateChange::Stars(1)),
            Action::Rate2 => self.rate(RateChange::Stars(2)),
            Action::Rate3 => self.rate(RateChange::Stars(3)),
            Action::Rate4 => self.rate(RateChange::Stars(4)),
            Action::Rate5 => self.rate(RateChange::Stars(5)),
            Action::Reject => self.rate(RateChange::ToggleReject),
            Action::LabelRed => self.rate(RateChange::Label(Some(Label::Red))),
            Action::LabelYellow => self.rate(RateChange::Label(Some(Label::Yellow))),
            Action::LabelGreen => self.rate(RateChange::Label(Some(Label::Green))),
            Action::LabelBlue => self.rate(RateChange::Label(Some(Label::Blue))),
            Action::LabelPurple => self.rate(RateChange::Label(Some(Label::Purple))),
            Action::LabelNone => self.rate(RateChange::Label(None)),
            Action::ToggleControls => {
                self.controls_pinned = !self.controls_pinned;
                invalidate(self.hwnd);
            }
            Action::DiskMonitor => {
                self.settings.disk_monitor = !self.settings.disk_monitor;
                let on = self.settings.disk_monitor;
                let _ = Settings::change(|s| s.disk_monitor = on);
                self.toast(if self.settings.disk_monitor { "Disk speed shown" } else { "Disk speed hidden (still shown while a picture loads)" });
                self.sync_loading();
                invalidate(self.hwnd);
            }
            Action::Info => {
                self.hud.show_info = !self.hud.show_info;
                self.hud.info_for = None;
                invalidate(self.hwnd);
            }
            Action::Help => {
                self.hud.show_help = !self.hud.show_help;
                // Each time the page opens it starts at the top with an empty search.
                self.hud.help_scroll = 0;
                self.hud.help_search.clear();
                invalidate(self.hwnd);
            }
            Action::Rename => self.start_rename(),
            Action::Delete => self.delete_target(false),
            Action::DeletePermanently => self.delete_target(true),
            Action::CopyTo => self.transfer_target(false),
            Action::MoveTo => self.transfer_target(true),
            Action::CopyImage => self.copy_to_clipboard(false),
            Action::CopyPath => self.copy_to_clipboard(true),
            Action::CutFile => self.cut_file(),
            Action::Paste => self.paste_from_clipboard(),
            Action::Reveal => {
                if let Some(i) = self.target() {
                    shell::reveal_in_explorer(&self.folder.files[i]);
                }
            }
            Action::Share => self.share_current(),
            Action::ExtractFrames => self.extract_frames_current(),
            Action::Undo => self.undo(),
            Action::OpenFile => self.open_dialog_pick(),
            Action::SaveAs => self.save_as(),
            Action::Refresh => self.refresh_folder(),
            Action::NextSkin => self.set_skin((nv_text::skin::current_index() + 1) % nv_text::skin::SKINS.len()),
            Action::Settings => self.open_settings(),
            Action::Back => {
                if self.view.area.take().is_some() {
                    invalidate(self.hwnd); // cancel a Ctrl+drag selection in progress
                } else if self.disp.pano.take().is_some() {
                    invalidate(self.hwnd); // leave the 360 view
                } else if self.layers.open {
                    self.layers_close();
                } else if self.editor.open {
                    self.toggle_editor();
                } else if self.hud.show_help || self.hud.show_info {
                    self.hud.show_help = false;
                    self.hud.show_info = false;
                    invalidate(self.hwnd);
                } else if self.slide.on {
                    self.stop_slideshow(true);
                } else if gallery {
                    self.leave_gallery(false);
                } else {
                    self.request_quit();
                }
            }
            Action::Quit => self.request_quit(),
            // An action that doesn't apply in this mode (e.g. "fit" in the gallery) does nothing.
            _ => {}
        }
    }
}

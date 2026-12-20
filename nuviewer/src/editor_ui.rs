//! Handing the picture over to NuEditor: `E`, the pencil button or Edit in NuEditor starts `nueditor.exe` next to this
//! program on the picture on screen, and this window closes (the editor brings it back on Esc, see `launch_nueditor`).
//!
//! There used to be an editor mock-up drawn over the viewer here. It could not edit anything, and with the real editor
//! one key away it only got in the way: when `nueditor.exe` is not installed beside us, a toast says so instead.

use super::*;

impl App {
    pub fn toggle_editor(&mut self) {
        if self.mode != Mode::Viewer || self.folder.files.is_empty() {
            return;
        }
        // A text, Markdown, JSON ... file goes to NuNote (the notepad), not to the picture editor.
        if let Some(p) = self.folder.files.get(self.folder.index).filter(|p| nv_core::textfiles::is_text_path(p)).cloned() {
            match nv_core::textfiles::open_in_notepad(&p) {
                Ok(()) => {}
                Err(e) => self.toast(e),
            }
            return;
        }
        // NuEditor next to us: hand the picture over (this window closes, the editor brings it back).
        if !self.launch_nueditor() {
            self.toast("NuEditor (nueditor.exe) was not found next to this program");
        }
    }

    /// Start `nueditor.exe` on the picture on screen and close this window; Esc in the editor opens the viewer again on the same
    /// picture (`--from viewer`). A turn that is pending here is not saved or asked about: it goes along as the editor's starting
    /// angle, so nothing is lost and nothing is written twice. False if there is no NuEditor next to this program.
    fn launch_nueditor(&mut self) -> bool {
        let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nueditor.exe")).filter(|p| p.is_file()) else { return false };
        let Some(source) = self.folder.files.get(self.folder.index).cloned() else { return false };
        // A video, a PDF, a 3D model, an animation that is not a GIF: NuEditor gets the frame being looked at (a GIF is edited whole).
        let (source, _) = nv_codecs::split_page(&source);
        let path = match self.frame_to_edit(&source) {
            Ok(Some((p, _note))) => p,
            Ok(None) => self.folder.files[self.folder.index].clone(),
            Err(e) => {
                self.toast(nv_text::tf("toast.frame_edit_failed", &[&e]));
                return false;
            }
        };
        let turn = self.rotation();
        let mut cmd = std::process::Command::new(exe);
        cmd.arg(&path).arg("--from").arg("viewer");
        if crate::FROM_GALLERY.load(Ordering::Relaxed) {
            cmd.arg("--via-gallery");
        }
        if turn != 0.0 {
            let t = nv_editor::raster::normalize_degrees(turn);
            cmd.arg("--angle").arg(format!("{}", if t > 180.0 { t - 360.0 } else { t }));
        }
        nv_win::remember_window(self.hwnd); // the editor opens as a window / fullscreen like this one, in the same place
        match cmd.spawn() {
            Ok(child) => {
                nv_win::instance::allow_foreground(child.id());
                self.edits.clear();
                self.edits_for = None;
                // The editor takes over the way back (to this program, or through it to the gallery).
                crate::FROM_GALLERY.store(false, Ordering::Relaxed);
                // A running editor takes the front now, a new one gets a short wait to show itself: this window is
                // still in front, and closing first would hand the foreground to whatever Windows activates next.
                editor_in_front(self.hwnd);
                quit();
                true
            }
            Err(e) => {
                self.toast(nv_text::tf("toast.editor_start_failed", &[&e]));
                false
            }
        }
    }
}

/// Give the front to the editor: at once if one is already up, else after waiting (pumping messages, at most 4 s) for
/// the one just started to show its window. Does nothing if it never comes up: the viewer does not hang on it.
fn editor_in_front(hwnd: WindowHandle) {
    if let Some(e) = nv_win::instance::visible_window(nv_win::instance::Program::Editor) {
        nv_win::instance::hand_over(hwnd, e);
        return;
    }
    nv_win::wait_pumping(Duration::from_secs(4), || nv_win::instance::visible_window(nv_win::instance::Program::Editor).is_some());
    if let Some(e) = nv_win::instance::visible_window(nv_win::instance::Program::Editor) {
        nv_win::instance::hand_over(hwnd, e);
    }
}

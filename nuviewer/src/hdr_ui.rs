//! HDR in the viewer: which output the window uses on the screen it is on, and the exposure of pictures that hold light
//! above white (Radiance HDR, OpenEXR). The drawing itself is in `nv_render`.

use super::*;
use nv_core::settings::HdrOutput;
use nv_render::display::Display;
use nv_render::HdrChoice;

/// One press of the exposure keys, in stops.
pub const EXPOSURE_STEP: f32 = 0.5;
/// How far the exposure goes either way.
const EXPOSURE_LIMIT: f32 = 10.0;
/// How often the screen is looked at again while the window is being drawn (HDR can be switched on at any time).
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

pub struct Hdr {
    /// The picture the exposure was set for: another picture starts at its own.
    exposure_for: u64,
    looked: Instant,
    /// HDR was given up for the rest of the run after two device losses within ten minutes (see `device_lost`).
    pub(crate) forced_off: bool,
    /// The HDR setting the output was last set up for: a change of it lifts the two-loss rule.
    last_choice: HdrOutput,
}

impl Hdr {
    pub fn new() -> Hdr {
        Hdr { exposure_for: 0, looked: Instant::now(), forced_off: false, last_choice: HdrOutput::Auto }
    }
}

fn choice(h: HdrOutput) -> HdrChoice {
    match h {
        HdrOutput::Auto => HdrChoice::Auto,
        HdrOutput::Off => HdrChoice::Off,
        HdrOutput::Float => HdrChoice::Float,
    }
}

/// "+1.5 stops", "−2 stops", "as in the file".
pub fn exposure_text(stops: f32) -> String {
    if stops == 0.0 {
        return "as in the file".to_string();
    }
    let n = format!("{:.1}", stops.abs());
    let n = n.trim_end_matches(".0");
    format!("{}{n} stop{}", if stops > 0.0 { "+" } else { "\u{2212}" }, if stops.abs() == 1.0 { "" } else { "s" })
}

/// The "Light" line of the info panel.
pub fn light_line(peak: f32, stops: f32, hdr_screen: bool) -> String {
    let how = if hdr_screen { "shown as light on the HDR screen" } else { "tone mapped for a standard screen" };
    format!("up to {peak:.1}\u{d7} white; {how}; exposure {}", exposure_text(stops))
}

/// What Windows says about the screen, for the Settings window.
pub fn screen_line(d: &Display) -> String {
    if d.hdr {
        let peak = if d.max_nits > 0.0 { format!(", up to {:.0} nits", d.max_nits) } else { String::new() };
        format!("The screen of this window is in HDR now: standard white at {:.0} nits{peak}.", d.white_nits)
    } else {
        "Windows is not driving this window's screen in HDR now. HDR and EXR pictures are tone mapped.".to_string()
    }
}

impl App {
    /// Does the picture on screen hold light above white (HDR, EXR) that the exposure keys work on?
    pub fn picture_has_light(&self) -> bool {
        self.mode == Mode::Viewer && !self.folder.files.is_empty() && self.renderer.has_light(self.id_at(self.folder.index))
    }

    /// `Ctrl+Alt+.` / `,` / `/`: brighter, darker, or as the file is.
    pub fn change_exposure(&mut self, step: Option<f32>) {
        if !self.picture_has_light() {
            self.toast("Exposure works on pictures that hold light above white: HDR and EXR files");
            return;
        }
        let stops = match step {
            Some(s) => (self.renderer.exposure() + s).clamp(-EXPOSURE_LIMIT, EXPOSURE_LIMIT),
            None => 0.0,
        };
        self.renderer.set_exposure(stops);
        self.hdr.exposure_for = self.id_at(self.folder.index);
        self.hud.info_for = None;
        self.toast(nv_text::tf("toast.exposure", &[&exposure_text(stops)]));
        invalidate(self.hwnd);
    }

    /// The picture `id` is about to be shown: an exposure set for another one does not carry over.
    pub fn exposure_belongs_to(&mut self, id: u64) {
        if self.hdr.exposure_for != id {
            self.hdr.exposure_for = id;
            if self.renderer.exposure() != 0.0 {
                self.renderer.set_exposure(0.0);
                self.hud.info_for = None;
            }
        }
    }

    /// Settings > Colour > HDR output. The two-loss rule (see `device_lost`) keeps HDR off until the HDR
    /// setting itself is changed.
    pub fn apply_hdr_setting(&mut self) {
        if self.settings.hdr_output != self.hdr.last_choice {
            self.hdr.forced_off = false; // the user chose again: the two-loss rule starts over
            self.hdr.last_choice = self.settings.hdr_output;
        }
        let choice = if self.hdr.forced_off { HdrChoice::Off } else { choice(self.settings.hdr_output) };
        let result = self.renderer.set_hdr(self.hwnd, choice);
        self.hdr.looked = Instant::now();
        self.output_changed(result);
    }

    /// Before a frame: has the window come to another screen, or HDR been switched on or off? Looked at every few
    /// seconds at most (or at once with `now`).
    pub fn check_output(&mut self, now: bool) {
        if self.renderer.is_lost() {
            return; // the device is made again first (device_lost::recover_device sets the output up)
        }
        if !now && self.hdr.looked.elapsed() < LOOK_AGAIN {
            return;
        }
        self.hdr.looked = Instant::now();
        let result = self.renderer.refresh_output(self.hwnd);
        self.output_changed(result);
    }

    fn output_changed(&mut self, result: Result<bool, String>) {
        match result {
            Ok(false) => {}
            Ok(true) => {
                self.hud.info_for = None;
                invalidate(self.hwnd);
            }
            Err(e) => self.toast(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_is_shown() {
        assert_eq!(exposure_text(0.0), "as in the file");
        assert_eq!(exposure_text(1.0), "+1 stop");
        assert_eq!(exposure_text(-2.0), "\u{2212}2 stops");
        assert_eq!(exposure_text(1.5), "+1.5 stops");
        assert_eq!(light_line(16.0, -0.5, false), "up to 16.0\u{d7} white; tone mapped for a standard screen; exposure \u{2212}0.5 stops");
        assert!(light_line(4.0, 0.0, true).contains("on the HDR screen"));
        assert!(screen_line(&Display { hdr: true, white_nits: 203.0, max_nits: 600.0 }).contains("203 nits, up to 600 nits"));
        assert!(screen_line(&Display::default()).contains("not driving"));
    }
}

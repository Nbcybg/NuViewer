//! The parts of the right-hand panel that are not a plain slider of the recipe: the heal tool strip and brush size (in the Heal
//! group), the LUT buttons (in Film), the Presets section and the "Export copy" section (resize, colours, file size, watermark,
//! background removal). Every one of them is an [`Item`]: a labelled row that is a slider (`Num`), a value that a click cycles
//! (`Pick`), a button (`Btn`), a preset name or the tool strip. The panel lays them out between the slider rows, draws them in
//! the same style and sends the mouse to [`App::item_press`] and friends.

use super::*;
use nv_editor::convert::Out;
use nv_editor::export::{Export, Mark, SizeMode};
use nv_editor::preset::{self, Preset};
use nv_editor::recipe::RetouchKind;
use nv_editor::resample::Algo;
use nv_editor::watermark::Place;

pub const SECTION_PRESETS: usize = 10;
pub const SECTION_EXPORT: usize = 11;
/// Panel sections after the seven slider groups: Curves, Hue wheel, Hue curves (+ warper), Presets, Export.
pub const SECTION_NAMES: [&str; 5] = ["Curves", "Hue wheel", "Hue curves", "Presets", "Export copy"];
pub const GROUP_WHITE_BALANCE: usize = 0;
pub const GROUP_COMPOSITION: usize = 4;
pub const GROUP_HEAL: usize = 5;
pub const GROUP_FILM: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Num {
    Brush,
    /// Heal brush feather (the next stroke's, or the picked stroke's).
    Feather,
    /// Heal stroke opacity (the next stroke's, or the picked stroke's).
    Opacity,
    Quality,
    SizeValue,
    Colours,
    TargetKb,
    RemoveBg,
    MarkSize,
    MarkOpacity,
}

impl Num {
    /// Heal sliders that change the picked stroke (an undo step) when one is picked, else the next stroke's look.
    pub(super) fn is_stroke_slider(self) -> bool {
        matches!(self, Num::Feather | Num::Opacity)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    Format,
    SizeMode,
    Algo,
    Dither,
    KeepExif,
    MarkOn,
    MarkPlace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    SaveCopy,
    ResetExport,
    SavePreset,
    LutChoose,
    LutClear,
    ClearStrokes,
    /// White balance: measure the picture and write white balance, exposure and the ends into the sliders.
    Auto,
    /// White balance: click the 4 corners of a classic 24-patch chart and correct the colours from it.
    Chart,
    /// Composition: start the crop frame, cut away the empty corners, take the crop off.
    CropTool,
    AutoCrop,
    ClearCrop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Num(Num),
    Pick(Pick),
    Btn(Btn),
    Preset(usize),
    Tools,
    /// One row of the Heal group's stroke list (index into `recipe.retouch`, oldest first).
    Stroke(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub what: What,
    pub rect: [f32; 4],
    /// Where the slider bar is (`Num` only).
    pub track: [f32; 4],
}

/// The retouch tools of the strip, in order.
pub const TOOL_KINDS: [(RetouchKind, &str, &str); 5] = [
    (RetouchKind::Clone, "Clone", "L"),
    (RetouchKind::Heal, "Heal", "J"),
    (RetouchKind::Remove, "Remove", "M"),
    (RetouchKind::Patch, "Patch", "P"),
    (RetouchKind::RedEye, "Red-eye", "E"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fmt {
    Same,
    Jpeg,
    Png,
    Webp,
    Bmp,
    Tiff,
    Tga,
    Qoi,
}

impl Fmt {
    const ALL: [Fmt; 8] = [Fmt::Same, Fmt::Jpeg, Fmt::Png, Fmt::Webp, Fmt::Bmp, Fmt::Tiff, Fmt::Tga, Fmt::Qoi];

    fn label(self) -> &'static str {
        match self {
            Fmt::Same => "Same as the picture",
            Fmt::Jpeg => "JPEG",
            Fmt::Png => "PNG",
            Fmt::Webp => "WebP (lossless)",
            Fmt::Bmp => "BMP",
            Fmt::Tiff => "TIFF",
            Fmt::Tga => "TGA",
            Fmt::Qoi => "QOI (lossless)",
        }
    }

    pub fn from_path(p: &Path) -> Option<Fmt> {
        match p.extension()?.to_string_lossy().to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(Fmt::Jpeg),
            "png" => Some(Fmt::Png),
            "webp" => Some(Fmt::Webp),
            "bmp" => Some(Fmt::Bmp),
            "tif" | "tiff" => Some(Fmt::Tiff),
            "tga" => Some(Fmt::Tga),
            "qoi" => Some(Fmt::Qoi),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SizeKind {
    Original,
    Percent,
    LongEdge,
    Width,
    Height,
}

impl SizeKind {
    const ALL: [SizeKind; 5] = [SizeKind::Original, SizeKind::Percent, SizeKind::LongEdge, SizeKind::Width, SizeKind::Height];
}

/// What the Export section holds. Settings gives the starting values; they are for this session's copies only.
#[derive(Clone, PartialEq, Debug)]
pub struct ExportUi {
    pub format: Fmt,
    pub quality: f32,
    pub size_kind: SizeKind,
    pub size_value: f32,
    pub algo: Algo,
    /// 0 / 1 = off.
    pub colours: f32,
    pub dither: bool,
    /// 0 = off.
    pub target_kb: f32,
    /// 0 = off, else the tolerance.
    pub remove_bg: f32,
    pub mark_on: bool,
    pub mark_place: Place,
    pub mark_size: f32,
    pub mark_opacity: f32,
    pub keep_exif: bool,
}

impl ExportUi {
    pub fn from_settings(s: &Settings) -> ExportUi {
        ExportUi {
            format: match s.editor_format {
                nv_core::settings::EditorFormat::Same => Fmt::Same,
                nv_core::settings::EditorFormat::Jpeg => Fmt::Jpeg,
                nv_core::settings::EditorFormat::Png => Fmt::Png,
                nv_core::settings::EditorFormat::Webp => Fmt::Webp,
                nv_core::settings::EditorFormat::Bmp => Fmt::Bmp,
                nv_core::settings::EditorFormat::Tiff => Fmt::Tiff,
                nv_core::settings::EditorFormat::Tga => Fmt::Tga,
                nv_core::settings::EditorFormat::Qoi => Fmt::Qoi,
            },
            quality: s.editor_quality as f32,
            size_kind: SizeKind::Original,
            size_value: 50.0,
            algo: Algo::Lanczos,
            colours: 0.0,
            dither: true,
            target_kb: 0.0,
            remove_bg: 0.0,
            mark_on: false,
            mark_place: Place::BottomRight,
            mark_size: 25.0,
            mark_opacity: 60.0,
            keep_exif: s.editor_exif,
        }
    }

    /// The same, as what the export pipeline takes. `Err` says what is missing.
    pub fn to_export(&self, original: &Path, watermark_text: &str) -> Result<Export, String> {
        let q = self.quality.round().clamp(1.0, 100.0) as u8;
        let format = match self.format {
            Fmt::Jpeg => Out::Jpeg(q),
            Fmt::Png => Out::Png,
            Fmt::Webp => Out::Webp,
            Fmt::Bmp => Out::Bmp,
            Fmt::Tiff => Out::Tiff,
            Fmt::Tga => Out::Tga,
            Fmt::Qoi => Out::Qoi,
            Fmt::Same => match nv_editor::save::Format::of_path(original) {
                Some(nv_editor::save::Format::Jpeg) => Out::Jpeg(q),
                _ => Out::Png,
            },
        };
        let mut e = Export::new(format);
        e.size = match self.size_kind {
            SizeKind::Original => SizeMode::Original,
            SizeKind::Percent => SizeMode::Percent(self.size_value),
            SizeKind::LongEdge => SizeMode::LongEdge(self.size_value.round() as u32),
            SizeKind::Width => SizeMode::Width(self.size_value.round() as u32),
            SizeKind::Height => SizeMode::Height(self.size_value.round() as u32),
        };
        e.algo = self.algo;
        e.colours = (self.colours >= 2.0).then(|| self.colours.round() as u32);
        e.dither = self.dither;
        e.target_kb = (self.target_kb >= 1.0).then(|| self.target_kb.round() as u32);
        e.remove_bg = (self.remove_bg >= 1.0).then_some(self.remove_bg);
        e.keep_exif = self.keep_exif;
        if self.mark_on {
            let Some(image) = flow::text_mark(watermark_text) else {
                return Err("Type the watermark text in Settings > NuEditor first".into());
            };
            e.mark = Some(Mark { image, place: self.mark_place, width_frac: self.mark_size / 100.0, opacity: self.mark_opacity / 100.0 });
        }
        Ok(e)
    }

}

fn bar_row() -> f32 {
    44.0
}

impl App {
    // ------------------------------------------------------------------------------------------ what is shown where

    /// Items that come before the sliders of a group.
    pub(super) fn lead_whats(&self, group: usize) -> Vec<What> {
        match group {
            GROUP_WHITE_BALANCE => vec![What::Btn(Btn::Auto), What::Btn(Btn::Chart)],
            GROUP_HEAL => vec![What::Tools, What::Num(Num::Brush), What::Num(Num::Feather), What::Num(Num::Opacity)],
            GROUP_COMPOSITION => vec![What::Btn(Btn::CropTool), What::Btn(Btn::AutoCrop)],
            _ => Vec::new(),
        }
    }

    /// Items that come after the sliders of a group.
    pub(super) fn tail_whats(&self, group: usize) -> Vec<What> {
        match group {
            GROUP_COMPOSITION if self.recipe.crop.is_some() => vec![What::Btn(Btn::ClearCrop)],
            GROUP_HEAL if !self.recipe.retouch.is_empty() => {
                let mut v: Vec<What> = (0..self.recipe.retouch.len()).map(What::Stroke).collect();
                v.push(What::Btn(Btn::ClearStrokes));
                v
            }
            GROUP_FILM => {
                let mut v = vec![What::Btn(Btn::LutChoose)];
                if self.recipe.lut.is_some() {
                    v.push(What::Btn(Btn::LutClear));
                }
                v
            }
            _ => Vec::new(),
        }
    }

    /// The whole content of a Presets / Export section.
    pub(super) fn section_whats(&self, section: usize) -> Vec<What> {
        if section == SECTION_PRESETS {
            let mut v: Vec<What> = (0..self.presets.len()).map(What::Preset).collect();
            v.push(What::Btn(Btn::SavePreset));
            return v;
        }
        let e = &self.export_ui;
        let mut v = vec![What::Pick(Pick::Format), What::Num(Num::Quality), What::Pick(Pick::SizeMode)];
        if e.size_kind != SizeKind::Original {
            v.push(What::Num(Num::SizeValue));
            v.push(What::Pick(Pick::Algo));
        }
        v.push(What::Num(Num::Colours));
        if e.colours >= 2.0 {
            v.push(What::Pick(Pick::Dither));
        }
        v.push(What::Num(Num::TargetKb));
        v.push(What::Num(Num::RemoveBg));
        v.push(What::Pick(Pick::MarkOn));
        if e.mark_on {
            v.push(What::Pick(Pick::MarkPlace));
            v.push(What::Num(Num::MarkSize));
            v.push(What::Num(Num::MarkOpacity));
        }
        v.push(What::Pick(Pick::KeepExif));
        v.push(What::Btn(Btn::SaveCopy));
        v.push(What::Btn(Btn::ResetExport));
        v
    }

    /// Put `whats` one under the other starting at `*y`.
    pub(super) fn place_items(&self, whats: &[What], panel: [f32; 4], y: &mut f32, out: &mut Vec<Item>) {
        let d = self.dpi;
        let pad = 14.0 * d;
        for &what in whats {
            let h = match what {
                What::Num(_) => bar_row(),
                What::Pick(_) | What::Preset(_) => 28.0,
                What::Btn(_) => 34.0,
                What::Tools => 36.0,
                What::Stroke(_) => 26.0,
            } * d;
            let rect = match what {
                What::Btn(_) | What::Tools => [panel[0] + pad, *y + 3.0 * d, panel[2] - pad, *y + h - 3.0 * d],
                _ => [panel[0], *y, panel[2], *y + h],
            };
            let track = [panel[0] + pad, *y + 28.0 * d, panel[2] - pad, *y + 32.0 * d];
            out.push(Item { what, rect, track });
            *y += h;
        }
    }

    // ------------------------------------------------------------------------------------------ numbers

    fn num_label(&self, n: Num) -> String {
        let text = match n {
            Num::Brush => "Brush size",
            Num::Feather => "Feather",
            Num::Opacity => "Opacity",
            Num::Quality => "JPEG quality",
            Num::SizeValue => match self.export_ui.size_kind {
                SizeKind::Percent => "Size (%)",
                SizeKind::LongEdge => "Long edge (px)",
                SizeKind::Width => "Width (px)",
                _ => "Height (px)",
            },
            Num::Colours => "Reduce colours",
            Num::TargetKb => "File size at most (KB)",
            Num::RemoveBg => "Remove plain background",
            Num::MarkSize => "Watermark size (% of width)",
            Num::MarkOpacity => "Watermark opacity",
        };
        nv_text::tr(text).into_owned()
    }

    fn num_range(&self, n: Num) -> (f32, f32) {
        match n {
            Num::Brush => (0.2, 12.0),
            Num::Feather => (0.0, 100.0),
            Num::Opacity => (0.0, 100.0),
            Num::Quality => (1.0, 100.0),
            Num::SizeValue => match self.export_ui.size_kind {
                SizeKind::Percent => (5.0, 400.0),
                _ => (100.0, 8000.0),
            },
            Num::Colours => (0.0, 256.0),
            Num::TargetKb => (0.0, 2000.0),
            Num::RemoveBg => (0.0, 100.0),
            Num::MarkSize => (5.0, 100.0),
            Num::MarkOpacity => (5.0, 100.0),
        }
    }

    fn num_default(&self, n: Num) -> f32 {
        let base = ExportUi::from_settings(&self.settings);
        match n {
            Num::Brush => 2.0,
            Num::Feather => 50.0,
            Num::Opacity => 100.0,
            Num::Quality => base.quality,
            Num::SizeValue => match self.export_ui.size_kind {
                SizeKind::Percent => 50.0,
                _ => 2000.0,
            },
            Num::Colours => 0.0,
            Num::TargetKb => 0.0,
            Num::RemoveBg => 0.0,
            Num::MarkSize => base.mark_size,
            Num::MarkOpacity => base.mark_opacity,
        }
    }

    pub(super) fn num_get(&self, n: Num) -> f32 {
        let e = &self.export_ui;
        match n {
            Num::Brush => self.tools.brush,
            Num::Feather => match self.selected_stroke() {
                Some(i) => self.recipe.retouch[i].feather * 100.0,
                None => self.tools.feather,
            },
            Num::Opacity => match self.selected_stroke() {
                Some(i) => self.recipe.retouch[i].opacity * 100.0,
                None => self.tools.opacity,
            },
            Num::Quality => e.quality,
            Num::SizeValue => e.size_value,
            Num::Colours => e.colours,
            Num::TargetKb => e.target_kb,
            Num::RemoveBg => e.remove_bg,
            Num::MarkSize => e.mark_size,
            Num::MarkOpacity => e.mark_opacity,
        }
    }

    /// A number typed by hand: beyond the slider's range where that makes sense (a brush of 40, a size of 12000 px), kept to what
    /// the setting can mean (a quality is 1 to 100 whatever is typed).
    pub(super) fn num_set_free(&mut self, n: Num, v: f32) {
        let (lo, hi) = match n {
            Num::Brush => (0.1, 100.0),
            Num::Feather => (0.0, 100.0),
            Num::Opacity => (0.0, 100.0),
            Num::Quality => (1.0, 100.0),
            Num::SizeValue => (1.0, if self.export_ui.size_kind == SizeKind::Percent { 10_000.0 } else { 65_535.0 }),
            Num::Colours => (0.0, 256.0),
            Num::TargetKb => (0.0, 1_000_000.0),
            Num::RemoveBg => (0.0, 100.0),
            Num::MarkSize => (1.0, 100.0),
            Num::MarkOpacity => (0.0, 100.0),
        };
        let v = v.clamp(lo, hi);
        if self.set_stroke_slider(n, v) {
            return;
        }
        let e = &mut self.export_ui;
        match n {
            Num::Brush => self.tools.brush = v,
            Num::Feather | Num::Opacity => {}
            Num::Quality => e.quality = v,
            Num::SizeValue => e.size_value = v,
            Num::Colours => e.colours = if v < 2.0 { 0.0 } else { v },
            Num::TargetKb => e.target_kb = v,
            Num::RemoveBg => e.remove_bg = v,
            Num::MarkSize => e.mark_size = v,
            Num::MarkOpacity => e.mark_opacity = v,
        }
        self.update_title();
        invalidate(self.hwnd);
    }

    pub(super) fn num_set(&mut self, n: Num, v: f32) {
        let (lo, hi) = self.num_range(n);
        let v = v.clamp(lo, hi);
        let v = if hi - lo <= 20.0 { (v * 10.0).round() / 10.0 } else { v.round() };
        if self.set_stroke_slider(n, v) {
            return;
        }
        let e = &mut self.export_ui;
        match n {
            Num::Brush => self.tools.brush = v,
            Num::Feather | Num::Opacity => {}
            Num::Quality => e.quality = v,
            Num::SizeValue => e.size_value = v,
            Num::Colours => e.colours = if v < 2.0 { 0.0 } else { v },
            Num::TargetKb => e.target_kb = v,
            Num::RemoveBg => e.remove_bg = v,
            Num::MarkSize => e.mark_size = v,
            Num::MarkOpacity => e.mark_opacity = v,
        }
        self.update_title();
        invalidate(self.hwnd);
    }

    /// Feather / Opacity: change the picked stroke, or the next strokes' look. True if `n` was one of them.
    /// The undo step is taken where a change starts (item_press, item_wheel, item_double / triple / right, entry_commit).
    fn set_stroke_slider(&mut self, n: Num, v: f32) -> bool {
        match n {
            Num::Feather => self.set_feather(v),
            Num::Opacity => self.set_opacity(v),
            _ => return false,
        }
        true
    }

    /// The Feather slider: the picked stroke's feather when one is picked, else the next strokes'.
    fn set_feather(&mut self, v: f32) {
        match self.selected_stroke() {
            Some(i) => {
                let f = (v / 100.0).clamp(0.0, 1.0);
                if (self.recipe.retouch[i].feather - f).abs() > 1e-6 {
                    self.recipe.retouch[i].feather = f;
                    self.changed();
                }
            }
            None => {
                self.tools.feather = v;
                self.update_title();
                invalidate(self.hwnd);
            }
        }
    }

    /// The Opacity slider: the picked stroke's opacity when one is picked, else the next strokes'.
    fn set_opacity(&mut self, v: f32) {
        match self.selected_stroke() {
            Some(i) => {
                let o = (v / 100.0).clamp(0.0, 1.0);
                if (self.recipe.retouch[i].opacity - o).abs() > 1e-6 {
                    self.recipe.retouch[i].opacity = o;
                    self.changed();
                }
            }
            None => {
                self.tools.opacity = v;
                self.update_title();
                invalidate(self.hwnd);
            }
        }
    }

    fn num_text(&self, n: Num) -> String {
        let v = self.num_get(n);
        match n {
            Num::Brush => format!("{v:.1}%"),
            Num::Feather | Num::Opacity => format!("{v:.0}%"),
            Num::Colours => if v < 2.0 { nv_text::t("off").into() } else { format!("{v:.0}") },
            Num::TargetKb | Num::RemoveBg => if v < 1.0 { nv_text::t("off").into() } else { format!("{v:.0}") },
            Num::MarkOpacity | Num::MarkSize => format!("{v:.0}%"),
            _ => format!("{v:.0}"),
        }
    }

    fn pick_label(&self, p: Pick) -> &'static str {
        match p {
            Pick::Format => "Format",
            Pick::SizeMode => "Resize",
            Pick::Algo => "Resample with",
            Pick::Dither => "Dither",
            Pick::KeepExif => "Keep EXIF (JPEG)",
            Pick::MarkOn => "Watermark",
            Pick::MarkPlace => "Watermark place",
        }
    }

    fn pick_text(&self, p: Pick) -> String {
        let e = &self.export_ui;
        let onoff = |b: bool| nv_text::t(if b { "on" } else { "off" }).to_string();
        match p {
            Pick::Format => nv_text::tr(e.format.label()).into_owned(),
            Pick::SizeMode => nv_text::tr(match e.size_kind {
                SizeKind::Original => "off (original size)",
                SizeKind::Percent => "by percent",
                SizeKind::LongEdge => "to a long edge",
                SizeKind::Width => "to a width",
                SizeKind::Height => "to a height",
            })
            .into_owned(),
            Pick::Algo => nv_text::tr(e.algo.label().split(" (").next().unwrap_or("")).into_owned(),
            Pick::Dither => onoff(e.dither),
            Pick::KeepExif => onoff(e.keep_exif),
            Pick::MarkOn => onoff(e.mark_on),
            Pick::MarkPlace => nv_text::tr(e.mark_place.label()).into_owned(),
        }
    }

    fn pick_cycle(&mut self, p: Pick, step: i32) {
        let e = &mut self.export_ui;
        let rot = |len: usize, i: usize| ((i as i32 + step).rem_euclid(len as i32)) as usize;
        match p {
            Pick::Format => e.format = Fmt::ALL[rot(Fmt::ALL.len(), Fmt::ALL.iter().position(|f| *f == e.format).unwrap_or(0))],
            Pick::SizeMode => {
                e.size_kind = SizeKind::ALL[rot(SizeKind::ALL.len(), SizeKind::ALL.iter().position(|f| *f == e.size_kind).unwrap_or(0))];
                // Each kind has its own sensible number.
                e.size_value = if e.size_kind == SizeKind::Percent { 50.0 } else { 2000.0 };
            }
            Pick::Algo => e.algo = Algo::ALL[rot(Algo::ALL.len(), Algo::ALL.iter().position(|a| *a == e.algo).unwrap_or(0))],
            Pick::Dither => e.dither = !e.dither,
            Pick::KeepExif => e.keep_exif = !e.keep_exif,
            Pick::MarkOn => e.mark_on = !e.mark_on,
            Pick::MarkPlace => e.mark_place = Place::ALL[rot(Place::ALL.len(), Place::ALL.iter().position(|a| *a == e.mark_place).unwrap_or(0))],
        }
        self.update_title();
        invalidate(self.hwnd);
    }

    // ------------------------------------------------------------------------------------------ mouse

    /// The value a click at `x` on item `i` would set, if the item is a slider (the knob's rounding is applied later).
    fn item_value_at(&self, i: usize, x: f32) -> Option<(Num, f32)> {
        let l = self.layout();
        let it = l.items.get(i).copied()?;
        let What::Num(n) = it.what else { return None };
        let t = ((x - it.track[0]) / (it.track[2] - it.track[0]).max(1.0)).clamp(0.0, 1.0);
        let (lo, hi) = self.num_range(n);
        let mut v = lo + (hi - lo) * t;
        let def = self.num_default(n);
        if (v - def).abs() < (hi - lo) * 0.012 {
            v = def;
        }
        Some((n, v))
    }

    pub(super) fn item_value_from_x(&mut self, i: usize, x: f32) {
        if let Some((n, v)) = self.item_value_at(i, x) {
            self.num_set(n, v);
        }
    }

    /// A change of the picked stroke's feather or opacity through the slider is undoable: one snapshot where the change starts.
    fn stroke_snapshot(&mut self, n: Num) {
        if n.is_stroke_slider() && self.selected_stroke().is_some() {
            self.snapshot();
        }
    }

    /// A click on a row of the Heal group's stroke list: the check box on the left switches it on / off, the x on the right
    /// deletes it, anywhere else picks it (a second click unpicks). Each is one undo step, like a new stroke.
    fn stroke_row_press(&mut self, k: usize, x: f32, rect: [f32; 4]) {
        if k >= self.recipe.retouch.len() {
            return;
        }
        let d = self.dpi;
        if x < rect[0] + 34.0 * d {
            self.snapshot();
            let s = &mut self.recipe.retouch[k];
            s.on = !s.on;
            self.changed();
            return;
        }
        if x > rect[2] - 34.0 * d {
            self.snapshot();
            self.recipe.retouch.remove(k);
            if let Some(sel) = self.tools.selected_stroke {
                self.tools.selected_stroke = if sel == k {
                    None
                } else if sel > k {
                    Some(sel - 1)
                } else {
                    Some(sel)
                };
            }
            self.changed();
            return;
        }
        self.tools.selected_stroke = if self.selected_stroke() == Some(k) { None } else { Some(k) };
        invalidate(self.hwnd);
    }

    /// A left press on an item. Returns the item to keep dragging, if it is a slider.
    pub(super) fn item_press(&mut self, i: usize, x: f32, y: f32) -> Option<usize> {
        let l = self.layout();
        let Some(it) = l.items.get(i).copied() else { return None };
        match it.what {
            What::Num(n) => {
                // Only a real change of the picked stroke's feather or opacity is an undo step (the drag goes on without more).
                if let Some((_, v)) = self.item_value_at(i, x) {
                    if n.is_stroke_slider() && self.selected_stroke().is_some() && (v - self.num_get(n)).abs() > 1e-6 {
                        self.snapshot();
                    }
                }
                self.item_value_from_x(i, x);
                return Some(i);
            }
            What::Pick(p) => self.pick_cycle(p, 1),
            What::Btn(b) => self.do_button(b),
            What::Preset(k) => self.apply_preset(k),
            What::Tools => {
                let w = (it.rect[2] - it.rect[0]) / TOOL_KINDS.len() as f32;
                let k = (((x - it.rect[0]) / w) as usize).min(TOOL_KINDS.len() - 1);
                let _ = y;
                self.set_heal_tool(TOOL_KINDS[k].0);
            }
            What::Stroke(k) => self.stroke_row_press(k, x, it.rect),
        }
        invalidate(self.hwnd);
        None
    }

    /// Wheel over an item: a slider moves, a choice cycles. True if used.
    pub(super) fn item_wheel(&mut self, i: usize, delta: i32) -> bool {
        let l = self.layout();
        let Some(it) = l.items.get(i).copied() else { return false };
        match it.what {
            What::Num(n) => {
                let (lo, hi) = self.num_range(n);
                let step = ((hi - lo) / 100.0).max(if hi - lo <= 20.0 { 0.1 } else { 1.0 });
                self.stroke_snapshot(n);
                self.num_set(n, self.num_get(n) + if delta > 0 { step } else { -step });
                true
            }
            What::Pick(p) => {
                self.pick_cycle(p, if delta > 0 { -1 } else { 1 });
                true
            }
            _ => false,
        }
    }

    /// Double click on an item: a number goes back to the value it started with (the setting); anything else is just a press.
    pub(super) fn item_double(&mut self, i: usize) {
        let l = self.layout();
        let Some(it) = l.items.get(i).copied() else { return };
        match it.what {
            What::Num(n) => {
                self.stroke_snapshot(n);
                self.num_set(n, self.num_default(n));
            }
            _ => {
                let _ = self.item_press(i, (it.rect[0] + it.rect[2]) / 2.0, (it.rect[1] + it.rect[3]) / 2.0);
            }
        }
        invalidate(self.hwnd);
    }

    /// Triple click on an item: a number goes to zero (the nearest end of its range when zero is outside it).
    pub(super) fn item_triple(&mut self, i: usize) {
        let l = self.layout();
        let Some(it) = l.items.get(i).copied() else { return };
        if let What::Num(n) = it.what {
            let (lo, hi) = self.num_range(n);
            self.stroke_snapshot(n);
            self.num_set(n, 0.0f32.clamp(lo, hi));
            invalidate(self.hwnd);
        }
    }

    /// Right click: a slider goes back to its default, a preset is deleted, a choice cycles backwards.
    pub(super) fn item_right(&mut self, i: usize) {
        let l = self.layout();
        let Some(it) = l.items.get(i).copied() else { return };
        match it.what {
            What::Num(n) => {
                self.stroke_snapshot(n);
                self.num_set(n, self.num_default(n));
            }
            What::Pick(p) => self.pick_cycle(p, -1),
            What::Preset(k) => self.delete_preset(k),
            _ => {}
        }
        invalidate(self.hwnd);
    }

    // ------------------------------------------------------------------------------------------ actions

    fn do_button(&mut self, b: Btn) {
        match b {
            Btn::SaveCopy => self.save_copy_dialog(),
            Btn::ResetExport => {
                self.export_ui = ExportUi::from_settings(&self.settings);
                self.say("Export options back to the settings");
            }
            Btn::SavePreset => self.save_preset_dialog(),
            Btn::LutChoose => self.choose_lut(),
            Btn::LutClear => {
                if self.recipe.lut.is_some() {
                    self.snapshot();
                    self.recipe.lut = None;
                    self.changed();
                }
            }
            Btn::Auto => self.auto_tone(),
            Btn::Chart => self.begin_chart(),
            Btn::CropTool => self.command(chrome::C_CROP),
            Btn::AutoCrop => self.auto_crop(),
            Btn::ClearCrop => self.command(chrome::C_CLEARCROP),
            Btn::ClearStrokes => {
                if !self.recipe.retouch.is_empty() {
                    self.snapshot();
                    self.recipe.retouch.clear();
                    self.tools.selected_stroke = None;
                    self.changed();
                    self.say("Heal strokes cleared (Ctrl+Z brings them back)");
                }
            }
        }
    }

    /// Auto: one measurement of the source picture, written into the White balance group's own sliders and the two
    /// point sliders. The user can still drag every value, and the snapshot before it means one Ctrl+Z takes it back.
    pub(super) fn auto_tone(&mut self) {
        if self.full.is_none() {
            return;
        }
        self.snapshot();
        let report = {
            let src = self.full.as_ref().unwrap();
            nv_editor::auto::apply(src, &mut self.recipe, recipe::AutoMode::Both)
        };
        self.recipe.auto = recipe::AutoMode::Both;
        let mut parts: Vec<String> = Vec::new();
        if report.wb_spread_ev > 0.0 {
            if report.wb_partial {
                parts.push(format!("white balance ({:.1} EV cast, partly kept)", report.wb_spread_ev));
            } else {
                parts.push(format!("white balance ({:.1} EV cast)", report.wb_spread_ev));
            }
        }
        if report.exposure_ev.abs() >= 0.05 {
            parts.push(format!("{:+.1} EV exposure", report.exposure_ev));
        }
        if report.blacks != 0.0 && report.whites != 0.0 {
            parts.push("ends stretched".into());
        } else if report.blacks != 0.0 {
            parts.push("black point stretched".into());
        } else if report.whites != 0.0 {
            parts.push("white point stretched".into());
        }
        let message = if parts.is_empty() { "Auto: nothing to do".to_string() } else { format!("Auto: {}", parts.join(", ")) };
        self.say(&message);
        self.changed();
    }

    pub(super) fn reload_presets(&mut self) {
        self.presets = preset::list();
        // A preset saved elsewhere in this session stays in the list (and so stays usable) even though it is not in the
        // presets folder; it is gone again on the next start.
        for p in &self.outside_presets {
            if p.path.is_file() && !self.presets.iter().any(|q| q.path == p.path) {
                self.presets.push(p.clone());
            }
        }
        self.presets.sort_by_key(|p| p.name.to_lowercase());
        self.update_title();
    }

    fn apply_preset(&mut self, k: usize) {
        let Some(p) = self.presets.get(k).cloned() else { return };
        match preset::load(&p.path) {
            Ok(r) => {
                self.snapshot();
                self.recipe = preset::apply(&self.recipe, &r);
                self.changed();
                self.say(&format!("Preset \"{}\" applied (Ctrl+Z undoes it)", p.name));
            }
            Err(e) => self.say(&nv_text::tf("editor.preset_read_failed", &[&e])),
        }
    }

    fn delete_preset(&mut self, k: usize) {
        let Some(p): Option<Preset> = self.presets.get(k).cloned() else { return };
        if nv_win::shell::confirm(self.hwnd, &format!("Delete the preset \"{}\"?", p.name)) {
            let _ = std::fs::remove_file(&p.path);
            self.outside_presets.retain(|q| q.path != p.path);
            self.reload_presets();
            self.say("Preset deleted");
        }
    }

    fn save_preset_dialog(&mut self) {
        if self.recipe.is_identity() {
            self.say("Nothing to save: adjust the picture first");
            return;
        }
        let dir = preset::dir();
        let _ = std::fs::create_dir_all(&dir);
        let Some(path) = nv_win::shell::save_dialog(self.hwnd, "Save the look as a preset", "NuEditor presets (*.nupreset)\0*.nupreset\0\0", "My look", Some(&dir), "nupreset") else { return };
        // The folder the user chose is where it goes: a preset is a plain file and loads from any path (the presets
        // folder is only the default and what the list scans at start).
        let hwnd = self.hwnd;
        let path = preset::chosen_path(&path);
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "My look".into());
        // The dialog itself asks before replacing an existing file; this covers a name typed without the extension.
        match preset::save_chosen(&path, &self.recipe, |p| {
            let n = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            nv_win::shell::confirm(hwnd, &nv_text::tf("editor.preset_overwrite", &[&n]))
        }) {
            Ok(Some(saved)) => {
                if !saved.starts_with(preset::dir()) {
                    self.outside_presets.retain(|p| p.path != saved);
                    self.outside_presets.push(Preset { name: name.clone(), path: saved.clone() });
                }
                self.reload_presets();
                self.say(&nv_text::tf("editor.preset_saved_at", &[&name, &saved.display().to_string()]));
            }
            Ok(None) => {}
            Err(e) => self.say(&nv_text::tf("editor.preset_save_failed", &[&e])),
        }
    }

    fn choose_lut(&mut self) {
        let start = self.recipe.lut.as_deref().map(PathBuf::from).and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let Some(path) = nv_win::shell::open_dialog(self.hwnd, "Choose a LUT (.cube)", "LUT files (*.cube)\0*.cube\0\0", start.as_deref()) else { return };
        let text = path.display().to_string();
        match nv_editor::lut::load(&text) {
            Ok(l) => {
                self.snapshot();
                self.recipe.lut = Some(text);
                self.changed();
                let name = if l.title.is_empty() { flow::file_name(&path) } else { l.title.clone() };
                self.say(&nv_text::tf("editor.lut_loaded", &[&name, &l.size, &(if l.is_3d { "³" } else { " entries" })]));
            }
            Err(e) => self.say(&nv_text::tf("editor.lut_failed", &[&e])),
        }
    }

    /// Right-click > Quick upscale: the file as it is on disk goes to NuTasks. Edits that are not saved into it are not
    /// part of the result, and the message says so.
    pub(super) fn quick_upscale(&mut self) {
        if !nv_core::upscale::can_upscale(&self.path) || !self.path.is_file() {
            self.say("Quick upscale works on still pictures");
            return;
        }
        let spec = nv_core::settings::Settings::load().upscale;
        let unsaved = !self.recipe.is_identity();
        match nv_core::jobs::submit_upscale(&spec, std::slice::from_ref(&self.path)) {
            Ok(()) if unsaved => {
                let sent = nv_core::jobs::sent_message(&spec, 1);
                self.say(&nv_text::tf("toast.upscale_sent_unsaved", &[&sent]))
            }
            Ok(()) => self.say(&nv_core::jobs::sent_message(&spec, 1)),
            Err(e) => self.say(&nv_text::tf("toast.quick_upscale_failed", &[&e])),
        }
    }

    /// Right-click > Upscale by model: the window, for the file as it is on disk.
    pub(super) fn upscale_by_model(&mut self) {
        if !nv_core::upscale::can_upscale(&self.path) || !self.path.is_file() {
            self.say("Upscale by model works on still pictures");
            return;
        }
        match nv_core::ai_upscale::open_window(std::slice::from_ref(&self.path)) {
            Ok(()) if !self.recipe.is_identity() => self.say("Upscale by model works on the file on disk, without the edits shown here."),
            Ok(()) => {}
            Err(e) => self.say(&nv_text::tf("toast.upscale_model_failed", &[&e])),
        }
    }

    /// "Save copy…": the Export section's options through the export pipeline, to a file the user names.
    /// Right-click > Convert to PNG / JPEG here: the picture with the edits so far, next to the original, no questions.
    pub(super) fn quick_convert(&mut self, target: nv_core::quick::Target) {
        let Some(full) = &self.full else { return };
        let out = if target == nv_core::quick::Target::Png { Out::Png } else { Out::Jpeg(100) };
        let mut export = Export::new(out);
        export.keep_exif = true;
        let dest = nv_core::quick::output_for(&self.path, target);
        let f = Full { path: &self.path, pixels: full, anim: None };
        match flow::save_copy(&f, &self.recipe, &export, &dest) {
            Ok(s) => self.say(&s.message),
            Err(e) => flow::tell(self.hwnd, &format!("Couldn't save the copy: {e}")),
        }
    }

    /// Ctrl+Shift+H / "Share to...": the picture as it looks now goes to the Windows share sheet. A picture without edits is shared
    /// as the file it is (a camera RAW file never: it goes as a rendered JPEG); with edits, a rendered copy in the temp folder.
    pub(super) fn share_picture(&mut self) {
        let Some(full) = &self.full else { return };
        let ext = self.path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let plain = self.recipe.is_identity() && self.path.is_file() && !nv_codecs::is_raw_ext(&ext);
        let path = if plain {
            self.path.clone()
        } else {
            let dir = std::env::temp_dir().join("NuViewer-share");
            let _ = std::fs::create_dir_all(&dir);
            let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "picture".into());
            let png = ext == "png";
            let dest = dir.join(format!("{stem}_edit.{}", if png { "png" } else { "jpg" }));
            let mut export = Export::new(if png { Out::Png } else { Out::Jpeg(95) });
            export.keep_exif = true;
            let f = Full { path: &self.path, pixels: full, anim: None };
            if let Err(e) = flow::save_copy(&f, &self.recipe, &export, &dest) {
                flow::tell(self.hwnd, &format!("Couldn't make the copy to share: {e}"));
                return;
            }
            dest
        };
        if let Err(e) = nv_win::share::share_files(self.hwnd, &[path]) {
            self.say(&e);
        }
    }

    /// Ctrl+Shift+F / "Extract frames...": the file being edited (when it is a video, an animation, a PDF or a 3D model) as a folder of
    /// pictures, saved the way Settings > Video snapshot say. The edits are not applied to them (they are the source's own frames).
    pub(super) fn extract_frames(&mut self) {
        let opts = nv_core::frames::Options::from_prefs(&self.settings.more);
        let path = self.path.clone();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let results = nv_win::progress::run("Extract frames", &name, move |cancel, report| nv_core::frames::extract_many(&[path], &opts, cancel, &mut |_, _, _, done, total| report.set(done, total)));
        if let Some(results) = results {
            self.say(&nv_core::frames::summary_many(&results).replace('\n', "  "));
            if let Some(first) = nv_core::frames::first_output(&results) {
                nv_win::shell::reveal_in_explorer(&first);
            }
        }
    }

    /// Ctrl+C: the picture with the edits so far on the clipboard.
    pub(super) fn copy_picture(&mut self) {
        let Some(full) = &self.full else { return };
        let f = Full { path: &self.path, pixels: full, anim: None };
        match flow::render_pixels(&f, &self.recipe) {
            Ok(p) => {
                let shot = nv_win::capture::Shot { width: p.w, height: p.h, rgba: p.rgba };
                match nv_win::capture::clipboard_set_image(self.hwnd, &shot) {
                    Ok(()) => self.say(nv_core::i18n::t("editor.copied")),
                    Err(e) => self.say(&e),
                }
            }
            Err(e) => self.say(&e),
        }
    }

    /// Closing a picture that was just imported: where does it go? Yes = saved in the import folder (format and name from
    /// Settings > Import), No = dropped, Cancel = keep editing. Returns true when the window may close.
    pub(super) fn finish_import(&mut self, source: &str) -> bool {
        use nv_core::i18n::tf;
        let prefs = Settings::load().more;
        let dir = nv_core::importer::folder_for(&prefs, nv_win::files::known_folder("pictures"));
        let format = if prefs.import_format == "same" { "png".to_string() } else { prefs.import_format.clone() };
        let out = nv_core::importer::out_for(&format, prefs.import_quality);
        if self.full.is_some() {
            let msg = tf("editor.import_ask", &[&source, &dir.display(), &out.label()]);
            match nv_win::shell::ask3(self.hwnd, &msg) {
                nv_win::shell::Answer::Cancel => return false,
                nv_win::shell::Answer::Yes => {
                    let _ = std::fs::create_dir_all(&dir);
                    let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
                    let name = nv_core::importer::file_name(&prefs.import_name, source, unix, nv_win::utc_offset_minutes(), 1, out.ext());
                    let dest = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
                    let f = Full { path: &self.path, pixels: self.full.as_ref().unwrap(), anim: None };
                    let mut export = Export::new(out);
                    export.keep_exif = false;
                    if let Err(e) = flow::save_copy(&f, &self.recipe, &export, &dest) {
                        flow::tell(self.hwnd, &format!("Couldn't save the import: {e}"));
                        return false;
                    }
                }
                nv_win::shell::Answer::No => {}
            }
        }
        let _ = std::fs::remove_file(&self.path); // the temporary file NuImporter made
        true
    }

    pub(super) fn save_copy_dialog(&mut self) {
        let Some(full) = &self.full else { return };
        let export = match self.export_ui.to_export(&self.path, &self.settings.editor_watermark) {
            Ok(e) => e,
            Err(msg) => {
                self.say(&msg);
                return;
            }
        };
        let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "picture".into());
        let suffix = if self.settings.editor_suffix.trim().is_empty() { "_edit" } else { &self.settings.editor_suffix };
        let ext = export.format.ext();
        let default = format!("{stem}{suffix}.{ext}");
        let filter = "JPEG (*.jpg)\0*.jpg\0PNG (*.png)\0*.png\0WebP lossless (*.webp)\0*.webp\0TIFF (*.tif)\0*.tif\0BMP (*.bmp)\0*.bmp\0TGA (*.tga)\0*.tga\0QOI (*.qoi)\0*.qoi\0\0";
        let Some(dest) = nv_win::shell::save_dialog(self.hwnd, "Save a copy", filter, &default, self.path.parent(), ext) else { return };
        // The extension the user typed decides the format.
        let mut export = export;
        if let Some(f) = Fmt::from_path(&dest) {
            let mut ui = self.export_ui.clone();
            ui.format = f;
            if let Ok(e) = ui.to_export(&self.path, &self.settings.editor_watermark) {
                export = e;
            }
        }
        let f = Full { path: &self.path, pixels: full, anim: None };
        match flow::save_copy(&f, &self.recipe, &export, &dest) {
            Ok(s) => self.say(&s.message),
            Err(e) => flow::tell(self.hwnd, &format!("Couldn't save the copy: {e}")),
        }
    }

    // ------------------------------------------------------------------------------------------ drawing

    /// Everything the drawing of the items needs, worked out before the renderer is borrowed.
    pub(super) fn item_draws(&mut self, l: &Layout) -> Vec<ItemDraw> {
        let d = self.dpi;
        let px = |n: f32| (n * d).round() as i32;
        let mut out = Vec::with_capacity(l.items.len());
        for it in &l.items {
            let rect = it.rect;
            let kind = match it.what {
                What::Num(n) => {
                    let (lo, hi) = self.num_range(n);
                    let (v, def) = (self.num_get(n), self.num_default(n));
                    DrawKind::Num { label: self.num_label(n), text: self.num_text(n), t: ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0), dt: (def - lo) / (hi - lo).max(1e-6), changed: (v - def).abs() > 1e-4, track: it.track }
                }
                What::Pick(p) => DrawKind::Pick { label: self.pick_label(p), value: self.pick_text(p) },
                What::Btn(b) => DrawKind::Btn {
                    label: match b {
                        Btn::SaveCopy => nv_text::t("Save copy…").into(),
                        Btn::ResetExport => nv_text::t("Reset these options").into(),
                        Btn::SavePreset => nv_text::t("Save this look as a preset…").into(),
                        Btn::LutChoose => match self.recipe.lut.clone() {
                            Some(p) => nv_text::tf("editor.lut_name", &[&self.text.fit(&flow::file_name(Path::new(&p)), px(12.0), (rect[2] - rect[0] - 60.0 * d) as i32)]),
                            None => nv_text::t("Choose a LUT (.cube)…").into(),
                        },
                        Btn::LutClear => nv_text::t("Remove the LUT").into(),
                        Btn::Auto => nv_text::t("Auto (white balance + tone)").into(),
                        Btn::Chart => if self.tools.mode == Mode::Chart { nv_text::t("Colour checker: click the 4 corners · Esc cancels").into() } else { nv_text::t("Colour checker (click the chart's 4 corners)").into() },
                        Btn::CropTool => if self.tools.mode == Mode::Crop { nv_text::t("Crop: drag a frame · Enter applies").into() } else { nv_text::t("Crop…  (drag a frame on the picture)").into() },
                        Btn::AutoCrop => nv_text::t("Crop to the picture (no empty corners)").into(),
                        Btn::ClearCrop => nv_text::t("Remove the crop").into(),
                        Btn::ClearStrokes => if self.recipe.retouch.len() == 1 { nv_text::tf("editor.clear_one_stroke", &[&self.recipe.retouch.len()]) } else { nv_text::tf("editor.clear_strokes", &[&self.recipe.retouch.len()]) },
                    },
                },
                What::Preset(k) => {
                    let name = self.presets.get(k).map(|p| p.name.clone()).unwrap_or_default();
                    DrawKind::Preset { name: self.text.fit(&name, px(12.0), (rect[2] - rect[0] - 150.0 * d) as i32) }
                }
                What::Tools => DrawKind::Tools { active: TOOL_KINDS.iter().position(|(k, _, _)| self.tools.mode == Mode::Heal(*k)) },
                What::Stroke(k) => {
                    let s = &self.recipe.retouch[k];
                    DrawKind::Stroke { label: self.stroke_label(k), on: s.on, selected: self.selected_stroke() == Some(k) }
                }
            };
            out.push(ItemDraw { rect, kind });
        }
        out
    }

    /// "Heal 3", and " · 60%" when the stroke is not fully opaque: the kind, which stroke of that kind it is (1 = the
    /// first), oldest first.
    fn stroke_label(&self, k: usize) -> String {
        let s = &self.recipe.retouch[k];
        let name = TOOL_KINDS.iter().find(|(kind, _, _)| *kind == s.kind).map(|(_, name, _)| *name).unwrap_or("Heal");
        let n = self.recipe.retouch[..=k].iter().filter(|q| q.kind == s.kind).count();
        if s.opacity < 1.0 {
            format!("{name} {n} · {:.0}%", s.opacity * 100.0)
        } else {
            format!("{name} {n}")
        }
    }
}

pub enum DrawKind {
    Num { label: String, text: String, t: f32, dt: f32, changed: bool, track: [f32; 4] },
    Pick { label: &'static str, value: String },
    Btn { label: String },
    Preset { name: String },
    Tools { active: Option<usize> },
    Stroke { label: String, on: bool, selected: bool },
}

pub struct ItemDraw {
    pub rect: [f32; 4],
    pub kind: DrawKind,
}

/// Draw the items in the style of the slider rows.
pub fn draw_item_list(r: &mut Renderer, text: &mut Text, items: &[ItemDraw], hot: Option<usize>, d: f32) {
    let px = |n: f32| (n * d).round() as i32;
    let (text_c, dim_c, accent) = (rgb(pal::text(), 1.0), rgb(pal::dim(), 1.0), rgb(pal::accent(), 1.0));
    for (i, it) in items.iter().enumerate() {
        let hot = hot == Some(i);
        let rect = it.rect;
        match &it.kind {
            DrawKind::Num { label, text: value, t, dt, changed, track } => {
                text.draw(r, label, px(12.0), rect[0] + 14.0 * d, rect[1] + 5.0 * d, text_c);
                text.draw_right(r, value, px(12.0), rect[2] - 14.0 * d, rect[1] + 5.0 * d, if *changed { accent } else { dim_c });
                let _ = r.fill_rect(*track, rgb(0x2E3238, 1.0));
                let (a, b) = (track[0] + (track[2] - track[0]) * dt.min(*t), track[0] + (track[2] - track[0]) * dt.max(*t));
                let _ = r.fill_rect([a, track[1], b, track[3]], accent);
                let kx = track[0] + (track[2] - track[0]) * t;
                let _ = r.fill_rect([kx - 5.0 * d, track[1] - 6.0 * d, kx + 5.0 * d, track[3] + 6.0 * d], rgb(0xE8E8E8, 1.0));
            }
            DrawKind::Pick { label, value } => {
                if hot {
                    let _ = r.fill_rect(rect, rgb(pal::hover(), 1.0));
                }
                text.draw_tr(r, label, px(12.0), rect[0] + 14.0 * d, rect[1] + 6.0 * d, text_c);
                text.draw_right(r, value, px(12.0), rect[2] - 14.0 * d, rect[1] + 6.0 * d, accent);
            }
            DrawKind::Btn { label } => {
                let fill = if hot { rgb(pal::hover(), 1.0) } else { rgb(pal::tile(), 1.0) };
                let _ = r.fill_rect(rect, fill);
                text.draw_centered(r, label, px(12.0), (rect[0] + rect[2]) / 2.0, rect[1] + 8.0 * d, text_c);
            }
            DrawKind::Preset { name } => {
                if hot {
                    let _ = r.fill_rect(rect, rgb(pal::hover(), 1.0));
                }
                text.draw(r, name, px(12.0), rect[0] + 14.0 * d, rect[1] + 6.0 * d, text_c);
                text.draw_right_tr(r, "click applies · right-click deletes", px(10.0), rect[2] - 14.0 * d, rect[1] + 8.0 * d, dim_c);
            }
            DrawKind::Tools { active } => {
                let w = (rect[2] - rect[0]) / TOOL_KINDS.len() as f32;
                for (k, (_, name, key)) in TOOL_KINDS.iter().enumerate() {
                    let cell = [rect[0] + w * k as f32 + 1.0, rect[1], rect[0] + w * (k + 1) as f32 - 1.0, rect[3]];
                    let is_active = *active == Some(k);
                    let fill = if is_active { accent } else { rgb(pal::tile(), 1.0) };
                    let _ = r.fill_rect(cell, fill);
                    text.draw_centered_tr(r, name, px(10.0), (cell[0] + cell[2]) / 2.0, cell[1] + 4.0 * d, text_c);
                    text.draw_centered(r, key, px(9.0), (cell[0] + cell[2]) / 2.0, cell[1] + 17.0 * d, if is_active { text_c } else { dim_c });
                }
            }
            DrawKind::Stroke { label, on, selected } => {
                // The picked row keeps a mark even while the pointer is elsewhere; hover is the usual highlight.
                if *selected {
                    let _ = r.fill_rect(rect, rgb(pal::accent(), 0.22));
                    let _ = r.fill_rect([rect[0], rect[1], rect[0] + 3.0 * d, rect[3]], accent);
                } else if hot {
                    let _ = r.fill_rect(rect, rgb(pal::hover(), 1.0));
                }
                let (bs, bx, by) = (12.0 * d, rect[0] + 14.0 * d, rect[1] + 6.0 * d);
                let _ = r.fill_rect([bx, by, bx + bs, by + bs], rgb(0x2E3238, 1.0));
                if *on {
                    let _ = r.fill_rect([bx + 3.0 * d, by + 3.0 * d, bx + bs - 3.0 * d, by + bs - 3.0 * d], accent);
                }
                text.draw(r, label, px(12.0), bx + bs + 8.0 * d, rect[1] + 5.0 * d, if *on { text_c } else { dim_c });
                text.draw_centered(r, "x", px(12.0), rect[2] - 20.0 * d, rect[1] + 5.0 * d, dim_c);
            }
        }
    }
}

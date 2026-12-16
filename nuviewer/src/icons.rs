//! Line icons for the panels and the playback bar: one set (24 x 24, 1.5 stroke, the shapes of the lucide set the project's `icons/` folder
//! already uses), drawn once per size by resvg and kept as overlay pictures (white, tinted when drawn, so one picture serves every colour).

use super::*;
use std::hash::{Hash, Hasher};

macro_rules! ico {
    ($p:expr) => {
        concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#, $p, "</svg>")
    };
}

pub const EYE: &str = ico!(r#"<path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/>"#);
pub const EYE_OFF: &str = ico!(r#"<path d="M9.9 4.2A10 10 0 0 1 12 5c7 0 10 7 10 7a13 13 0 0 1-1.7 2.7"/><path d="M6.6 6.6A13 13 0 0 0 2 12s3 7 10 7a9.7 9.7 0 0 0 5.4-1.6"/><line x1="2" x2="22" y1="2" y2="22"/>"#);
pub const RESET: &str = ico!(r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#);
pub const CLOSE: &str = ico!(r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#);
pub const CHEVRON_DOWN: &str = ico!(r#"<path d="m6 9 6 6 6-6"/>"#);
pub const PLAY: &str = ico!(r#"<polygon points="6 3 20 12 6 21 6 3" fill="currentColor"/>"#);
pub const PAUSE: &str = ico!(r#"<rect x="14" y="4" width="4" height="16" rx="1" fill="currentColor"/><rect x="6" y="4" width="4" height="16" rx="1" fill="currentColor"/>"#);
pub const PREV: &str = ico!(r#"<path d="m11 17-5-5 5-5"/><path d="m18 17-5-5 5-5"/>"#);
pub const NEXT: &str = ico!(r#"<path d="m6 17 5-5-5-5"/><path d="m13 17 5-5-5-5"/>"#);
pub const STEP_BACK: &str = ico!(r#"<polygon points="19 20 9 12 19 4 19 20"/><line x1="5" x2="5" y1="19" y2="5"/>"#);
pub const STEP_FORWARD: &str = ico!(r#"<polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/>"#);
pub const LOOP: &str = ico!(r#"<path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/>"#);
pub const PINGPONG: &str = ico!(r#"<path d="M8 3 4 7l4 4"/><path d="M4 7h16"/><path d="m16 21 4-4-4-4"/><path d="M20 17H4"/>"#);
pub const CAMERA: &str = ico!(r#"<path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/>"#);
pub const MARK_IN: &str = ico!(r#"<line x1="6" y1="4" x2="6" y2="20"/><polygon points="10 12 20 6 20 18" fill="currentColor"/>"#);
pub const MARK_OUT: &str = ico!(r#"<line x1="18" y1="4" x2="18" y2="20"/><polygon points="14 12 4 6 4 18" fill="currentColor"/>"#);

/// Overlay ids of icons carry this in their high half (the HUD's per-frame cleanup keeps them, see `hud.rs`).
pub const ICON_ID_HIGH: u64 = 0x4943_4F4E;

impl App {
    /// The overlay picture of `svg` at `px` pixels (made the first time it is asked for).
    fn icon_id(&mut self, svg: &'static str, px: u32) -> Option<u64> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (svg, px).hash(&mut h);
        let id = (ICON_ID_HIGH << 32) | (h.finish() & 0xFFFF_FFFF);
        if !self.renderer.has_overlay(id) {
            // White on transparent, premultiplied BGRA from resvg -> straight RGBA.
            let mut data = nv_codecs::render_icon(svg, px, 0xFFFFFF)?;
            for p in data.chunks_exact_mut(4) {
                let a = p[3] as u32;
                if a > 0 && a < 255 {
                    for c in &mut p[..3] {
                        *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                }
                p.swap(0, 2);
            }
            self.renderer.upload_overlay(id, &nv_codecs::Image::new(px, px, data)).ok()?;
        }
        Some(id)
    }

    /// Draw `svg` centred in `r`, 16 logical pixels, in the colour `tint`.
    pub fn icon_draw(&mut self, svg: &'static str, r: [f32; 4], tint: [f32; 4]) {
        let px = (16.0 * self.gallery.dpi).round().max(8.0) as u32;
        if let Some(id) = self.icon_id(svg, px) {
            let x = r[0] + (r[2] - r[0] - px as f32) / 2.0;
            let y = r[1] + (r[3] - r[1] - px as f32) / 2.0;
            let _ = self.renderer.draw_overlay(id, x, y, tint);
        }
    }

    /// A square button: raised surface, a hairline all round, a lighter surface while the pointer is on it.
    pub fn button_box(&mut self, r: [f32; 4], hot: bool, on: bool) {
        let d = self.gallery.dpi;
        let _ = self.renderer.fill_rect(r, if on { ui::accent(0.35) } else if hot { srgb(0x2B2B2E, 0.95) } else { srgb(0x232325, 0.9) });
        let t = d.round().max(1.0);
        let line = ui::text(0.14);
        for e in [[r[0], r[1], r[2], r[1] + t], [r[0], r[3] - t, r[2], r[3]], [r[0], r[1], r[0] + t, r[3]], [r[2] - t, r[1], r[2], r[3]]] {
            let _ = self.renderer.fill_rect(e, line);
        }
    }
}

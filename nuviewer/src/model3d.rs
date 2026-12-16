//! Keys for 3D models: texture, normal map, wireframe, shadow, shading, projection, and turning the model about its axes.
//! They change `settings.model` (the same values as Settings > 3D) and save it, so the choice sticks.

use super::*;
use nv_core::keys::Action;

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

impl App {
    pub fn model_key(&mut self, a: Action) {
        let (textures, normal_maps) = self.meta.get(&self.id_at(self.folder.index)).map(|m| (m.textures, m.normal_maps)).unwrap_or((0, 0));
        let bones = self.renderer.bone_count(self.id_at(self.folder.index));
        let before = self.settings.clone();
        let m = &mut self.settings.model;
        let msg = match a {
            Action::ToggleTexture => {
                m.texture = !m.texture;
                format!("Texture {}{}", on_off(m.texture), if textures == 0 { " (this model has no texture)" } else { "" })
            }
            Action::ToggleNormalMap => {
                m.normal_map = !m.normal_map;
                format!("Normal map {}{}", on_off(m.normal_map), if normal_maps == 0 { " (this model has no normal map)" } else { "" })
            }
            Action::ToggleWireframe => {
                m.wireframe = !m.wireframe;
                format!("Wireframe {}", on_off(m.wireframe))
            }
            Action::ToggleShadow => {
                m.shadow = !m.shadow;
                format!("Shadow {}", on_off(m.shadow))
            }
            Action::ToggleOutline => {
                m.outline = !m.outline;
                format!("Outline {}", on_off(m.outline))
            }
            Action::ToggleSilhouette => {
                m.silhouette = !m.silhouette;
                format!("Silhouette {}", on_off(m.silhouette))
            }
            Action::ToggleSupport => {
                m.support = !m.support;
                format!("Support preview {}{}", on_off(m.support), if m.support && m.silhouette { " (hidden while the silhouette is on)" } else { "" })
            }
            Action::ToggleBones => {
                m.bones = !m.bones;
                format!("Bones {}{}", on_off(m.bones), if bones == 0 { " (this model has no skeleton)" } else { "" })
            }
            Action::ToggleBoneNames => {
                m.bone_names = !m.bone_names;
                if m.bone_names {
                    m.bones = true; // names without bones would show nothing
                }
                format!("Bone names {}{}", on_off(m.bone_names), if bones == 0 { " (this model has no skeleton)" } else { "" })
            }
            Action::ToggleTurntable => {
                self.turntable_toggle();
                return;
            }
            Action::CycleShading => {
                m.shading = m.shading.next();
                let label = nv_text::tr(m.shading.label()).into_owned();
                nv_text::tf("toast.shading", &[&label])
            }
            Action::ToggleProjection => {
                m.ortho = !m.ortho;
                if m.ortho { "Orthographic".to_string() } else { "Perspective".to_string() }
            }
            Action::ModelRotX | Action::ModelRotY | Action::ModelRotZ => {
                let k = match a {
                    Action::ModelRotX => 0,
                    Action::ModelRotY => 1,
                    _ => 2,
                };
                let back = nv_win::modifiers().shift;
                m.turns[k] = (m.turns[k] + if back { 3 } else { 1 }) % 4;
                format!("Model turned: X {}\u{00B0}  Y {}\u{00B0}  Z {}\u{00B0}", m.turns[0] as u32 * 90, m.turns[1] as u32 * 90, m.turns[2] as u32 * 90)
            }
            _ => return,
        };
        if let Err(e) = nv_core::settings::Settings::save_changes(&before, &self.settings) {
            self.toast(nv_text::tf("toast.settings_not_saved", &[&e]));
        } else {
            self.toast(msg);
        }
        invalidate(self.hwnd);
    }
}

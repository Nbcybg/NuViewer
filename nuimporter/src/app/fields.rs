//! The text fields: focus, caret placement, editing keys and cut / copy / paste.

use super::*;
use super::types::*;

impl App {
    /// Leaving a text field: a quality that is not 30-100 goes back to the setting, then (when asked) everything is saved.
    pub(super) fn commit_field(&mut self, save: bool) {
        if self.focus == Some(Field::SrcFolder) {
            self.sync_source_from_field();
        }
        // Leaving a destination field: save the transfer settings, and if its text changed
        // the frozen checklist no longer matches and must be built again.
        if let Some(field) = self.focus {
            let dest_now = match field {
                Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                _ => None,
            };
            if let (Some(now), Some(before)) = (dest_now, self.dest_text_before.take()) {
                self.save_transfer_cfg();
                if now != before {
                    self.invalidate_plan();
                }
            }
        }
        if self.focus == Some(Field::Quality) {
            let parsed = self.quality_ti.text().trim().parse::<u8>().ok().filter(|q| (30..=100).contains(q));
            let value = parsed.unwrap_or_else(|| Settings::load().more.import_quality);
            self.quality_ti = TextInput::new(&value.to_string());
        }
        self.focus = None;
        self.field_drag = false;
        if save {
            self.persist();
        }
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------- text fields

    pub(super) fn field_ti(&self, field: Field) -> &TextInput {
        match field {
            Field::Folder => &self.folder_ti,
            Field::Name => &self.name_ti,
            Field::Quality => &self.quality_ti,
            Field::Tether => &self.tether_ti,
            Field::MetaTitle => &self.meta_title_ti,
            Field::MetaDesc => &self.meta_desc_ti,
            Field::MetaCreator => &self.meta_creator_ti,
            Field::MetaCopyright => &self.meta_copyright_ti,
            Field::Keywords => &self.keywords_ti,
            Field::DestPath(i) => match self.dests.get(i) {
                Some(d) => &d.path_ti,
                None => &self.folder_ti,
            },
            Field::DestExt(i) => match self.dests.get(i) {
                Some(d) => &d.ext_ti,
                None => &self.folder_ti,
            },
            Field::SrcFolder => &self.src_ti,
        }
    }

    pub(super) fn field_ti_mut(&mut self) -> &mut TextInput {
        match self.focus {
            Some(Field::Folder) => &mut self.folder_ti,
            Some(Field::Name) => &mut self.name_ti,
            Some(Field::Quality) => &mut self.quality_ti,
            Some(Field::Tether) => &mut self.tether_ti,
            Some(Field::MetaTitle) => &mut self.meta_title_ti,
            Some(Field::MetaDesc) => &mut self.meta_desc_ti,
            Some(Field::MetaCreator) => &mut self.meta_creator_ti,
            Some(Field::MetaCopyright) => &mut self.meta_copyright_ti,
            Some(Field::Keywords) => &mut self.keywords_ti,
            Some(Field::DestPath(i)) => match self.dests.get_mut(i) {
                Some(d) => &mut d.path_ti,
                None => &mut self.folder_ti,
            },
            Some(Field::DestExt(i)) => match self.dests.get_mut(i) {
                Some(d) => &mut d.ext_ti,
                None => &mut self.folder_ti,
            },
            Some(Field::SrcFolder) => &mut self.src_ti,
            None => &mut self.folder_ti,
        }
    }

    pub(super) fn field_rect(&self, l: &Layout, field: Field) -> [f32; 4] {
        match field {
            Field::Folder => l.folder_field,
            Field::Name => l.name_field,
            // Two quality boxes share one field (Naming and Adjustments cards): while focused, the
            // box that was clicked is the one the caret math uses.
            Field::Quality => {
                if self.focus == Some(Field::Quality) && self.quality_focus_rect[2] > self.quality_focus_rect[0] {
                    self.quality_focus_rect
                } else {
                    l.quality_field
                }
            }
            Field::Tether => l.tether_field,
            Field::MetaTitle => l.meta_fields.first().copied().unwrap_or([0.0; 4]),
            Field::MetaDesc => l.meta_fields.get(1).copied().unwrap_or([0.0; 4]),
            Field::MetaCreator => l.meta_fields.get(2).copied().unwrap_or([0.0; 4]),
            Field::MetaCopyright => l.meta_fields.get(3).copied().unwrap_or([0.0; 4]),
            Field::Keywords => l.kw_field,
            Field::DestPath(i) => l.dest_cards.get(i).map(|c| c.path).unwrap_or([0.0; 4]),
            Field::DestExt(i) => l.dest_cards.get(i).map(|c| c.ext_field).unwrap_or([0.0; 4]),
            Field::SrcFolder => l.src_field,
        }
    }

    pub(super) fn hit_field(&self, x: i32, y: i32) -> Option<Field> {
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        // The Adjustments card's quality box is the same field as the Naming card's.
        if gfx::contains(l.quality_field_adj, fx, fy) {
            return Some(Field::Quality);
        }
        // Destination cards (SD / External centre): path always, extensions only when shown.
        for (i, card) in l.dest_cards.iter().enumerate() {
            if gfx::contains(card.path, fx, fy) {
                return Some(Field::DestPath(i));
            }
            if card.ext_field[2] > card.ext_field[0] && gfx::contains(card.ext_field, fx, fy) {
                return Some(Field::DestExt(i));
            }
        }
        for field in [Field::Folder, Field::Name, Field::Quality, Field::Tether, Field::MetaTitle, Field::MetaDesc, Field::MetaCreator, Field::MetaCopyright, Field::Keywords, Field::SrcFolder] {
            if gfx::contains(self.field_rect(&l, field), fx, fy) {
                return Some(field);
            }
        }
        None
    }

    /// The character boundary of `field` closest to window x (the way the box is drawn: scrolled so the caret stays in view).
    pub(super) fn index_at(&mut self, field: Field, x: i32) -> usize {
        let l = self.layout();
        let rect = self.field_rect(&l, field);
        let d = self.dpi;
        let px = (12.0 * d).round() as i32;
        let pad = 10.0 * d;
        let ti = self.field_ti(field);
        let chars = ti.chars.clone();
        let cursor = ti.cursor.min(chars.len());
        let view_w = (rect[2] - rect[0]) - 2.0 * pad;
        let caret_x = self.text.width(&chars[..cursor].iter().collect::<String>(), px) as f32;
        let shift = (caret_x - view_w + 2.0).max(0.0);
        let rel = x as f32 - rect[0] - pad + shift;
        let (mut best, mut best_d) = (0usize, f32::MAX);
        for i in 0..=chars.len() {
            let w = self.text.width(&chars[..i].iter().collect::<String>(), px) as f32;
            let dist = (w - rel).abs();
            if dist < best_d {
                best_d = dist;
                best = i;
            }
        }
        best
    }

    pub(super) fn focus_field_at(&mut self, field: Field, x: i32, y: i32) {
        if self.focus != Some(field) {
            self.commit_field(false);
            self.focus = Some(field);
            self.dest_text_before = match field {
                Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                _ => None,
            };
        }
        if field == Field::Quality {
            let l = self.layout();
            self.quality_focus_rect = if gfx::contains(l.quality_field_adj, x as f32, y as f32) {
                l.quality_field_adj
            } else {
                l.quality_field
            };
        }
        let idx = self.index_at(field, x);
        let shift = nv_win::modifiers().shift;
        match field {
            Field::Folder => self.folder_ti.click_at(idx, shift),
            Field::Name => self.name_ti.click_at(idx, shift),
            Field::Quality => self.quality_ti.click_at(idx, shift),
            Field::Tether => self.tether_ti.click_at(idx, shift),
            Field::MetaTitle => self.meta_title_ti.click_at(idx, shift),
            Field::MetaDesc => self.meta_desc_ti.click_at(idx, shift),
            Field::MetaCreator => self.meta_creator_ti.click_at(idx, shift),
            Field::MetaCopyright => self.meta_copyright_ti.click_at(idx, shift),
            Field::Keywords => self.keywords_ti.click_at(idx, shift),
            Field::DestPath(i) => {
                if let Some(d) = self.dests.get_mut(i) {
                    d.path_ti.click_at(idx, shift);
                }
            }
            Field::DestExt(i) => {
                if let Some(d) = self.dests.get_mut(i) {
                    d.ext_ti.click_at(idx, shift);
                }
            }
            Field::SrcFolder => self.src_ti.click_at(idx, shift),
        }
        self.field_drag = true;
        invalidate(self.hwnd);
    }

    pub(super) fn double_click_field(&mut self, x: i32, y: i32) {
        let Some(field) = self.hit_field(x, y) else { return };
        if self.focus != Some(field) {
            self.commit_field(false);
            self.focus = Some(field);
            self.dest_text_before = match field {
                Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                _ => None,
            };
        }
        if field == Field::Quality {
            let l = self.layout();
            self.quality_focus_rect = if gfx::contains(l.quality_field_adj, x as f32, y as f32) {
                l.quality_field_adj
            } else {
                l.quality_field
            };
        }
        let idx = self.index_at(field, x);
        let ti = match field {
            Field::Folder => &mut self.folder_ti,
            Field::Name => &mut self.name_ti,
            Field::Quality => &mut self.quality_ti,
            Field::Tether => &mut self.tether_ti,
            Field::MetaTitle => &mut self.meta_title_ti,
            Field::MetaDesc => &mut self.meta_desc_ti,
            Field::MetaCreator => &mut self.meta_creator_ti,
            Field::MetaCopyright => &mut self.meta_copyright_ti,
            Field::Keywords => &mut self.keywords_ti,
            Field::DestPath(i) => match self.dests.get_mut(i) {
                Some(d) => &mut d.path_ti,
                None => &mut self.folder_ti,
            },
            Field::DestExt(i) => match self.dests.get_mut(i) {
                Some(d) => &mut d.ext_ti,
                None => &mut self.folder_ti,
            },
            Field::SrcFolder => &mut self.src_ti,
        };
        if !ti.chars.is_empty() {
            ti.select_word_at(idx.min(ti.chars.len() - 1));
        }
        self.field_drag = false;
        invalidate(self.hwnd);
    }

    pub(super) fn field_key(&mut self, vk: u32) {
        let Some(field) = self.focus else { return };
        let m = nv_win::modifiers();
        let out = {
            let ti = match field {
                Field::Folder => &mut self.folder_ti,
                Field::Name => &mut self.name_ti,
                Field::Quality => &mut self.quality_ti,
                Field::Tether => &mut self.tether_ti,
                Field::MetaTitle => &mut self.meta_title_ti,
                Field::MetaDesc => &mut self.meta_desc_ti,
                Field::MetaCreator => &mut self.meta_creator_ti,
                Field::MetaCopyright => &mut self.meta_copyright_ti,
                Field::Keywords => &mut self.keywords_ti,
                Field::DestPath(i) => match self.dests.get_mut(i) {
                    Some(d) => &mut d.path_ti,
                    None => &mut self.folder_ti,
                },
                Field::DestExt(i) => match self.dests.get_mut(i) {
                    Some(d) => &mut d.ext_ti,
                    None => &mut self.folder_ti,
                },
                Field::SrcFolder => &mut self.src_ti,
            };
            ti.key(vk, m.ctrl, m.shift)
        };
        match out {
            Outcome::Handled => invalidate(self.hwnd),
            Outcome::Clipboard(op) => self.box_clip(op),
            Outcome::Enter | Outcome::Escape => {
                // Enter commits; Escape leaves the field (a second Escape closes, with the values saved).
                self.commit_field(true);
                invalidate(self.hwnd);
            }
            Outcome::Tab => {
                self.commit_field(false);
                // The tether field only exists on the Camera tab; Tab skips it elsewhere.
                let next = match field {
                    Field::Folder => Field::Name,
                    Field::Name => if self.active_tab == SrcTab::Camera { Field::Tether } else { Field::Quality },
                    Field::Tether => Field::Quality,
                    Field::Quality => Field::MetaTitle,
                    Field::MetaTitle => Field::MetaDesc,
                    Field::MetaDesc => Field::MetaCreator,
                    Field::MetaCreator => Field::MetaCopyright,
                    Field::MetaCopyright => Field::Keywords,
                    // Then the source folder and the destination fields (SD / External tab).
                    Field::Keywords => {
                        if self.active_tab == SrcTab::Drive {
                            Field::SrcFolder
                        } else {
                            Field::Folder
                        }
                    }
                    Field::SrcFolder => {
                        if self.dests.is_empty() {
                            Field::Folder
                        } else {
                            Field::DestPath(0)
                        }
                    }
                    Field::DestPath(i) => {
                        if self.dests.get(i).is_some_and(|d| d.filter.uses_exts()) {
                            Field::DestExt(i)
                        } else if i + 1 < self.dests.len() {
                            Field::DestPath(i + 1)
                        } else {
                            Field::Folder
                        }
                    }
                    Field::DestExt(i) => {
                        if i + 1 < self.dests.len() {
                            Field::DestPath(i + 1)
                        } else {
                            Field::Folder
                        }
                    }
                };
                self.focus = Some(next);
                self.dest_text_before = match next {
                    Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                    Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                    _ => None,
                };
                match next {
                    Field::Folder => self.folder_ti.click_at(self.folder_ti.chars.len(), false),
                    Field::Name => self.name_ti.click_at(self.name_ti.chars.len(), false),
                    Field::Quality => {
                        self.quality_focus_rect = self.layout().quality_field;
                        self.quality_ti.click_at(self.quality_ti.chars.len(), false);
                    }
                    Field::Tether => self.tether_ti.click_at(self.tether_ti.chars.len(), false),
                    Field::MetaTitle => self.meta_title_ti.click_at(self.meta_title_ti.chars.len(), false),
                    Field::MetaDesc => self.meta_desc_ti.click_at(self.meta_desc_ti.chars.len(), false),
                    Field::MetaCreator => self.meta_creator_ti.click_at(self.meta_creator_ti.chars.len(), false),
                    Field::MetaCopyright => self.meta_copyright_ti.click_at(self.meta_copyright_ti.chars.len(), false),
                    Field::Keywords => self.keywords_ti.click_at(self.keywords_ti.chars.len(), false),
                    Field::DestPath(i) => {
                        if let Some(d) = self.dests.get_mut(i) {
                            let n = d.path_ti.chars.len();
                            d.path_ti.click_at(n, false);
                        }
                    }
                    Field::DestExt(i) => {
                        if let Some(d) = self.dests.get_mut(i) {
                            let n = d.ext_ti.chars.len();
                            d.ext_ti.click_at(n, false);
                        }
                    }
                    Field::SrcFolder => {
                        let n = self.src_ti.chars.len();
                        self.src_ti.click_at(n, false);
                    }
                }
                invalidate(self.hwnd);
            }
            Outcome::Ignored => {}
        }
    }

    /// Cut / copy / paste in the focused field.
    pub(super) fn box_clip(&mut self, op: Clip) {
        let Some(field) = self.focus else { return };
        let hwnd = self.hwnd;
        match op {
            Clip::Copy => {
                let t = self.field_ti(field).selected_text();
                if !t.is_empty() {
                    let _ = nv_win::shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Cut => {
                let t = match field {
                    Field::Folder => self.folder_ti.cut(),
                    Field::Name => self.name_ti.cut(),
                    Field::Quality => self.quality_ti.cut(),
                    Field::Tether => self.tether_ti.cut(),
                    Field::MetaTitle => self.meta_title_ti.cut(),
                    Field::MetaDesc => self.meta_desc_ti.cut(),
                    Field::MetaCreator => self.meta_creator_ti.cut(),
                    Field::MetaCopyright => self.meta_copyright_ti.cut(),
                    Field::Keywords => self.keywords_ti.cut(),
                    Field::DestPath(i) => self.dests.get_mut(i).map(|d| d.path_ti.cut()).unwrap_or_default(),
                    Field::DestExt(i) => self.dests.get_mut(i).map(|d| d.ext_ti.cut()).unwrap_or_default(),
                    Field::SrcFolder => self.src_ti.cut(),
                };
                if !t.is_empty() {
                    let _ = nv_win::shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Paste => {
                if let Some(t) = nv_win::files::clipboard_text(hwnd) {
                    match field {
                        Field::Folder => self.folder_ti.insert_str(&t),
                        Field::Name => self.name_ti.insert_str(&t),
                        Field::Quality => self.quality_ti.insert_str(&t),
                        Field::Tether => self.tether_ti.insert_str(&t),
                        Field::MetaTitle => self.meta_title_ti.insert_str(&t),
                        Field::MetaDesc => self.meta_desc_ti.insert_str(&t),
                        Field::MetaCreator => self.meta_creator_ti.insert_str(&t),
                        Field::MetaCopyright => self.meta_copyright_ti.insert_str(&t),
                        Field::Keywords => self.keywords_ti.insert_str(&t),
                        Field::DestPath(i) => {
                            if let Some(d) = self.dests.get_mut(i) {
                                d.path_ti.insert_str(&t);
                            }
                        }
                        Field::DestExt(i) => {
                            if let Some(d) = self.dests.get_mut(i) {
                                d.ext_ti.insert_str(&t);
                            }
                        }
                        Field::SrcFolder => self.src_ti.insert_str(&t),
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }
}

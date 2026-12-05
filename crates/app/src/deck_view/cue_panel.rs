use eframe::egui::{self, Button, Rect, Response, Sense, TextEdit, Ui, pos2, vec2};
use fades_control::Action;
use fades_engine::{CueKind, DeckState};
use fades_library::CuePoint;

use crate::i18n::tr;
use crate::{cue_look, section_cues, theme, toolkit, waveform};

use super::{DeckEvent, DeckView};
use crate::select::select;

/// A row of the cue list: its type's shape, its name, its type, its pad.
const ROW: egui::Vec2 = vec2(230.0, 20.0);
/// The pad column at the row's right end, and the type's column before it.
const PAD_COLUMN: f32 = 14.0;
const TYPE_COLUMN: f32 = 64.0;

pub(super) fn position_label(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    format!(
        "{:02}:{:02}.{}",
        tenths / 600,
        tenths / 10 % 60,
        tenths % 10
    )
}

/// A cue of the list: its index (for picking it), its id (for its menu)
/// and the cue.
type Entry = (usize, u32, CuePoint);

impl DeckView {
    pub(super) fn cue_panel(&mut self, ui: &mut Ui, state: &DeckState) {
        let mut events = Vec::new();
        let (entries, selected): (Vec<Entry>, Option<usize>) = self.cues().map_or_default(|list| {
            let entries = list
                .entries()
                .enumerate()
                .filter(|(_, (_, c))| c.kind != CuePoint::GRID)
                .map(|(i, (id, c))| (i, id, c.clone()))
                .collect();
            (entries, list.selected())
        });
        let selected = selected.and_then(|i| entries.iter().find(|e| e.0 == i));
        // The cue's list, name, type and place, then the buttons (the
        // hotcue pads above the panel serve MAP): on one line, or on two in
        // a narrow deck.
        if self.split.cue {
            self.cue_info_row(ui, state, (&entries, selected), &mut events);
            self.cue_button_row(ui, selected.is_some(), &mut events);
        } else {
            ui.horizontal(|ui| {
                self.cue_info_row(ui, state, (&entries, selected), &mut events);
                ui.add_space(8.0);
                self.cue_button_row(ui, selected.is_some(), &mut events);
            });
        }
        self.events.extend(events);
    }

    fn cue_info_row(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (entries, selected): (&[Entry], Option<&Entry>),
        events: &mut Vec<DeckEvent>,
    ) {
        let deck = self.index;
        let mut menu = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let shown = selected.map_or_else(
                || "---".to_owned(),
                |(_, _, c)| cue_look::label(&c.name, CueKind::from(c.kind)).into_owned(),
            );
            let auto = selected.is_some_and(|(_, _, c)| section_cues::is_auto(c));
            let list = select(("cue list", deck), shown)
                .width(110.0)
                .italic(auto)
                .show(ui, |ui| {
                    ui.set_min_width(ROW.x);
                    for (i, id, cue) in entries {
                        let row = cue_row(ui, cue, selected.is_some_and(|s| s.1 == *id))
                            .on_hover_text(tr(
                                "Click: go to the cue · Right-click: name, type, pad or delete",
                            ));
                        if row.clicked() {
                            events.push(DeckEvent::CuePick { deck, index: *i });
                        }
                        if row.secondary_clicked() {
                            menu = Some(*id);
                        }
                    }
                })
                .response;
            if list.secondary_clicked() {
                menu = selected.map(|s| s.1);
            }
            let selected = selected.map(|s| &s.2);
            let mut name = self
                .cue_name
                .clone()
                .unwrap_or_else(|| selected.map_or_default(|c| c.name.clone()));
            let kind = selected.map(|c| CueKind::from(c.kind));
            let edit = ui.add_enabled(
                selected.is_some(),
                TextEdit::singleline(&mut name)
                    .hint_text(kind.map_or("", cue_look::type_word))
                    .desired_width(110.0),
            );
            if edit.changed() {
                self.cue_name = Some(name.clone());
            }
            if edit.lost_focus() {
                if let Some(name) = self.cue_name.take() {
                    events.push(DeckEvent::CueRename { deck, name });
                }
            } else if !edit.has_focus() {
                self.cue_name = None;
            }
            ui.add_enabled_ui(selected.is_some(), |ui| {
                select(
                    ("cue type", deck),
                    kind.map_or(tr("Floating"), cue_look::type_name),
                )
                .width(80.0)
                .show(ui, |ui| {
                    for k in cue_look::OFFERED {
                        if ui
                            .selectable_label(kind == Some(k), cue_look::type_name(k))
                            .clicked()
                        {
                            let kind = i32::from(k);
                            events.push(DeckEvent::Action(Action::CueType { deck, kind }));
                        }
                    }
                });
            });
            let at = selected.map_or(state.cue_s, |c| c.start_s);
            ui.label(if state.loaded {
                position_label(at)
            } else {
                "---".to_owned()
            });
        });
        if let Some(id) = menu {
            self.open_cue_menu(ui.ctx(), id);
        }
    }

    fn cue_button_row(&mut self, ui: &mut Ui, has_selection: bool, events: &mut Vec<DeckEvent>) {
        let deck = self.index;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let h = 24.0;
            if ui
                .add_sized(vec2(28.0, h), Button::new("⏮"))
                .on_hover_text(tr("Previous cue"))
                .clicked()
            {
                events.push(DeckEvent::Action(Action::CueJump {
                    deck,
                    direction: -1.0,
                }));
            }
            if ui
                .add_sized(vec2(28.0, h), Button::new("⏭"))
                .on_hover_text(tr("Next cue"))
                .clicked()
            {
                events.push(DeckEvent::Action(Action::CueJump {
                    deck,
                    direction: 1.0,
                }));
            }
            if ui
                .add(toolkit::Button::new("STORE").size(vec2(52.0, h)))
                .on_hover_text(tr("Store the cue point or loop on the next free hotcue"))
                .clicked()
            {
                events.push(DeckEvent::Action(Action::CueStore { deck }));
            }
            if ui
                .add(toolkit::Button::new("MAP").lit(self.cue_map))
                .on_hover_text(tr(
                    "Then click a hotcue pad to store the cue point or loop on it",
                ))
                .clicked()
            {
                self.cue_map = !self.cue_map;
            }
            if ui
                .add_enabled_ui(has_selection, |ui| {
                    ui.add(toolkit::Button::new("DELETE").size(vec2(52.0, h)))
                })
                .inner
                .clicked()
            {
                events.push(DeckEvent::Action(Action::CueDelete { deck }));
            }
            let show = self.automatic.show;
            if ui
                .add(toolkit::Button::new("AUTO").lit(show).size(vec2(48.0, h)))
                .on_hover_text(tr("Show the automatic hot cues on the waveforms"))
                .clicked()
            {
                self.automatic
                    .ask(crate::automatic_cues::Request::Show(!show));
            }
        });
    }
}

/// One row of the cue list: the shape of the cue's type in its colour, its
/// name (or type), its type and its pad (a dash for a memory cue).
fn cue_row(ui: &mut Ui, cue: &CuePoint, selected: bool) -> Response {
    let kind = CueKind::from(cue.kind);
    let width = ui.available_width().max(ROW.x);
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW.y), Sense::click());
    let visuals = ui.style().interact_selectable(&response, selected);
    let painter = ui.painter_at(rect);
    if selected || response.hovered() {
        painter.rect_filled(rect, 0.0, visuals.weak_bg_fill);
    }
    let ink = visuals.text_color();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mid = rect.center().y;
    let tag = Rect::from_center_size(pos2(rect.left() + 9.0, mid), vec2(10.0, 10.0));
    waveform::paint_tag(&painter, tag, (kind, None), theme::cue_type(kind));
    let pad_at = pos2(rect.right() - 4.0, mid);
    painter.text(
        pad_at,
        egui::Align2::RIGHT_CENTER,
        cue_look::pad_column(cue.hotcue),
        font.clone(),
        ink,
    );
    let type_at = pos2(pad_at.x - PAD_COLUMN - 6.0, mid);
    let dim = ink.gamma_multiply(0.6);
    painter.text(
        type_at,
        egui::Align2::RIGHT_CENTER,
        cue_look::type_name(kind),
        font.clone(),
        dim,
    );
    let name_room = type_at.x - TYPE_COLUMN - (tag.right() + 6.0);
    let fits = |text: &str| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), ink)
            .size()
            .x
            <= name_room
    };
    let name = cue_look::crop(&cue_look::label(&cue.name, kind), fits);
    let italic = section_cues::is_auto(cue);
    toolkit::button::paint_text(
        &painter,
        pos2(tag.right() + 6.0, mid),
        egui::Align2::LEFT_CENTER,
        (&name, font, ink, italic),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(position_label(83.44), "01:23.4");
        assert_eq!(position_label(59.96), "01:00.0");
        assert_eq!(position_label(-1.0), "00:00.0");
    }
}

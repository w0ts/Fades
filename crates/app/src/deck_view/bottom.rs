mod controller_row;

use eframe::egui::{Rect, Sense, Ui, vec2};
use fades_control::pad_modes::{ControllerPads, RowPad};
use fades_engine::{Command, CueKind, DeckCommand, DeckState, HOTCUES, SLICE_SIZES};

use crate::cue_look;
use crate::i18n::tr;
use crate::section_cues;
use crate::theme;
use crate::toolkit::{self, Icon, Lit, palette};

use super::{ARROW, DeckEvent, DeckView, SIZE_BUTTON, SIZES};
use crate::select::select;
use fades_control::Action;

/// The narrowest a hot cue pad gets: room for its digit.
const MIN_PAD: f32 = 14.0;

/// The play button is the widest on the row, the one found at a glance.
const PLAY_WIDTH: f32 = 72.0;
/// CUE, CUP, SLIP and REV.
const HELD_WIDTH: f32 = 42.0;
/// The extra space between groups of the transport row: CUE and CUP, REV
/// and the sizes.
const GROUP_GAP: f32 = 8.0;
/// Between two buttons of the transport row.
const SPACE: f32 = 4.0;
/// IN, OUT and the loop switch, and the space before them.
const IN_WIDTH: f32 = 34.0;
const OUT_WIDTH: f32 = 40.0;
const SWITCH_WIDTH: f32 = 34.0;
const LOOP_GAP: f32 = 6.0;
/// What the loop sizes leave on the row: the space before IN, IN, OUT,
/// the loop switch and the spaces between them.
const LOOP_TAIL: f32 = IN_WIDTH + OUT_WIDTH + SWITCH_WIDTH + 3.0 * SPACE + LOOP_GAP;
/// PLAY to REV and the space after them.
const TRANSPORT_LEAD: f32 =
    PLAY_WIDTH + HELD_WIDTH + GROUP_GAP + 3.0 * (HELD_WIDTH + SPACE) + GROUP_GAP;
/// The transport row with a single loop size between its arrows.
const TRANSPORT_LEAST: f32 =
    TRANSPORT_LEAD + 2.0 * (ARROW + SPACE) + SIZE_BUTTON + SPACE + LOOP_TAIL;

/// How much a row that needs `least` shrinks, buttons and spaces alike, to
/// fit `room`: not at all when it fits.
fn fit(room: f32, least: f32) -> f32 {
    (room / least).clamp(0.0, 1.0)
}

/// The hotcue row after FRZ (and the slice size), `room` wide with `gap`
/// between its buttons: each pad's width and the scale of the gaps and
/// the tabs. The pads share what the tabs leave, down to a digit's width;
/// narrower than that, everything shrinks together so the row still ends
/// at the deck's edge.
fn hotcue_widths(room: f32, gap: f32) -> (f32, f32) {
    let tabs = super::grid_panel::TABS_WIDTH + GROUP_GAP;
    let scale = fit(room, 8.0 * (MIN_PAD + gap) + tabs);
    let pad = (room - scale * (tabs + 8.0 * gap)) / 8.0;
    (pad.max(MIN_PAD * scale), scale)
}

/// The text size of the hotcue pads.
const PAD_TEXT: f32 = 11.5;

/// What a hotcue pad `width` wide says: its number, then the cue's name (or
/// its type) cut to fit (`cue_look::pad_label`).
pub(super) fn pad_text(ui: &Ui, cue: Option<(&str, CueKind)>, slot: usize, width: f32) -> String {
    cue_look::pad_label(slot, cue, |text| {
        toolkit::button::width(ui, text, PAD_TEXT) <= width
    })
}

/// The deck's pad row: its hot cues, or what a controller with pad modes of
/// its own plays on the deck (`controller_row`).
fn pad_row(pads: Option<ControllerPads>) -> [RowPad; HOTCUES] {
    pads.map_or_else(
        || {
            std::array::from_fn(|slot| RowPad::Hotcue {
                slot,
                reached: false,
            })
        },
        ControllerPads::row,
    )
}

impl DeckView {
    pub(super) fn bottom_bar(&mut self, ui: &mut Ui, state: &DeckState, out: &mut Vec<Command>) {
        let p = palette();
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            // A deck too narrow for the row shrinks its buttons and spaces.
            let s = fit(ui.available_width(), TRANSPORT_LEAST);
            ui.spacing_mut().item_spacing.x = SPACE * s;
            ui.spacing_mut().button_padding = vec2(3.0, 4.0);
            let h = 30.0;
            let icon = if state.playing {
                Icon::Pause
            } else {
                Icon::Play
            };
            let play = toolkit::Button::icon(icon)
                .lit(state.playing)
                .color(p.play)
                .size(vec2(PLAY_WIDTH * s, h));
            // PLAY and CUE go together: no gap between them.
            ui.spacing_mut().item_spacing.x = 0.0;
            if ui.add(play).clicked() {
                out.push(self.deck(DeckCommand::TogglePlay));
            }
            let held = Sense::click_and_drag();
            let small = vec2(HELD_WIDTH * s, h);
            let hold = |text, down: bool, color| {
                toolkit::Button::new(text)
                    .lit(down)
                    .color(color)
                    .size(small)
                    .text_size(13.0)
                    .sense(held)
            };
            let cue = ui.add(hold("CUE", self.cue_button.down(), p.cue));
            ui.spacing_mut().item_spacing.x = SPACE * s;
            if let Some(down) = self.cue_button.button(&cue) {
                out.push(self.deck(if down {
                    DeckCommand::CueDown
                } else {
                    DeckCommand::CueUp
                }));
            }
            ui.add_space(GROUP_GAP * s);
            let cup = ui.add(hold("CUP", self.cup_button.down(), p.cue));
            if let Some(down) = self.cup_button.button(&cup) {
                out.push(self.deck(if down {
                    DeckCommand::CupDown
                } else {
                    DeckCommand::CupUp
                }));
            }
            if ui
                .add(hold("SLIP", state.slip, p.lit).sense(Sense::click()))
                .on_hover_text(tr("Slip mode"))
                .clicked()
            {
                out.push(self.deck(DeckCommand::SetSlip(!state.slip)));
            }
            let rev = ui
                .add(hold("REV", state.reverse, p.lit))
                .on_hover_text(tr("Reverse while held"));
            if let Some(down) = self.rev_button.button(&rev) {
                out.push(self.deck(DeckCommand::Reverse(down)));
            }
            ui.add_space(GROUP_GAP * s);
            self.loop_controls(ui, state, (h, s), out);
        });
    }

    /// Loop sizes (also the beat-jump size), IN, OUT and the loop switch.
    /// `h` tall, `s` the transport row's scale.
    fn loop_controls(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (h, s): (f32, f32),
        out: &mut Vec<Command>,
    ) {
        let room = ui.available_width() - s * (LOOP_TAIL + 2.0 * (ARROW + SPACE));
        let visible = ((room / (s * (SIZE_BUTTON + SPACE))).floor() as usize).clamp(1, SIZES.len());
        if self.shown_size != Some((self.loop_beats, visible))
            && let Some(at) = SIZES
                .iter()
                .position(|(v, _)| (v - self.loop_beats).abs() < 1e-9)
        {
            self.size_offset = at.saturating_sub(visible / 2);
            self.shown_size = Some((self.loop_beats, visible));
        }
        self.size_offset = self.size_offset.min(SIZES.len() - visible);
        if ui
            .add_enabled_ui(self.size_offset > 0, |ui| {
                ui.add(toolkit::Button::new("<").size(vec2(ARROW * s, h)))
            })
            .inner
            .clicked()
        {
            self.size_offset -= 1;
        }
        for &(beats, label) in &SIZES[self.size_offset..self.size_offset + visible] {
            let selected = (beats - self.loop_beats).abs() < 1e-9;
            let active = selected && state.loop_active;
            let lit = match (selected, active) {
                (_, true) => Lit::On,
                (true, false) => Lit::Half,
                (false, false) => Lit::Off,
            };
            let size = toolkit::Button::new(label)
                .state(lit)
                .color(toolkit::LOOP)
                .size(vec2(SIZE_BUTTON * s, h));
            let response = ui
                .add(size)
                .on_hover_text(tr("Loop of this size (also the beat-jump size)"));
            if response.clicked() {
                self.loop_beats = beats;
                out.push(self.deck(DeckCommand::AutoLoop { beats }));
            }
        }
        if ui
            .add_enabled_ui(self.size_offset + visible < SIZES.len(), |ui| {
                ui.add(toolkit::Button::new(">").size(vec2(ARROW * s, h)))
            })
            .inner
            .clicked()
        {
            self.size_offset += 1;
        }
        ui.add_space(LOOP_GAP * s);
        if ui
            .add(toolkit::Button::new("IN").size(vec2(IN_WIDTH * s, h)))
            .clicked()
        {
            out.push(self.deck(DeckCommand::LoopIn));
        }
        if ui
            .add(toolkit::Button::new("OUT").size(vec2(OUT_WIDTH * s, h)))
            .clicked()
        {
            out.push(self.deck(DeckCommand::LoopOut));
        }
        let mut looping = ui.add(
            toolkit::Button::new("⟲")
                .lit(state.loop_active)
                .color(toolkit::LOOP)
                .size(vec2(SWITCH_WIDTH * s, h)),
        );
        if state.loop_active {
            looping = looping
                    .interact(eframe::egui::Sense::drag())
                    .on_hover_text(tr(
                        "Loop on / off. Drag the loop onto a sample deck cell or onto Loops; right-click to save it",
                    ));
            Self::loop_drag_source(&looping, self.index, &mut self.pending_save_loop);
        } else {
            looping = looping.on_hover_text(tr("Loop on / off"));
        }
        if looping.clicked() {
            let command = if state.loop_end_s.is_some() {
                DeckCommand::LoopToggle
            } else {
                DeckCommand::AutoLoop {
                    beats: self.loop_beats,
                }
            };
            out.push(self.deck(command));
        }
    }

    pub(super) fn hotcue_row(&mut self, ui: &mut Ui, state: &DeckState, out: &mut Vec<Command>) {
        ui.horizontal(|ui| {
            let freeze = state.freeze;
            let frz = ui
                .add(toolkit::Button::new("FRZ").lit(freeze.is_some()))
                .on_hover_text(tr("Freeze: the pads play slices of the region from here"));
            if frz.clicked() {
                out.push(self.deck(DeckCommand::SetFreeze {
                    on: freeze.is_none(),
                    loop_beats: self.loop_beats,
                }));
            }
            if let Some(view) = freeze {
                self.slice_size(ui, view.size_index, out);
            }
            let gap = ui.spacing().item_spacing.x;
            let (width, s) = hotcue_widths(ui.available_width(), gap);
            ui.spacing_mut().item_spacing.x = gap * s;
            if let Some(view) = freeze {
                self.slice_pads(ui, view, width, out);
            } else {
                self.hotcue_pads(ui, state, width, out);
            }
            ui.add_space(GROUP_GAP * s);
            self.panel_tabs(ui, s);
        });
    }

    /// The pad row, `width` wide each: the hot cues, or what the
    /// controller's pads play on this deck.
    fn hotcue_pads(&mut self, ui: &mut Ui, state: &DeckState, width: f32, out: &mut Vec<Command>) {
        for pad in pad_row(self.controller_pads) {
            match pad {
                RowPad::Hotcue { slot, reached } => {
                    let rect = self.hotcue_pad(ui, state, slot, width, out);
                    if reached {
                        controller_row::mark(ui, rect, self.index);
                    }
                }
                other => self.controller_pad(ui, state, other, width),
            }
        }
    }

    /// Hot cue pad `slot`, `width` wide; where it was drawn.
    fn hotcue_pad(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        slot: usize,
        width: f32,
        out: &mut Vec<Command>,
    ) -> Rect {
        let set = state.hotcues[slot];
        let listed = self.cues().and_then(|l| l.on_slot(slot));
        let menu = listed.map(|(id, _)| id);
        let name = listed.map_or("", |(_, c)| c.name.as_str());
        let fill = set.map(|h| theme::cue_type(h.kind));
        let text = pad_text(ui, set.map(|h| (name, h.kind)), slot, width);
        let pad = toolkit::Button::new(&text)
            .lit(fill.is_some())
            .color(fill.unwrap_or(palette().control))
            .size(vec2(width, 24.0))
            .text_size(PAD_TEXT)
            .italic(set.is_some() && listed.is_some_and(|(_, c)| section_cues::is_auto(c)));
        let hint = if set.is_some() {
            tr("Click: jump · Right-click: name, type, pad or delete")
        } else {
            tr("Click: set a hotcue here")
        };
        let response = ui.add(pad).on_hover_text(hint);
        if response.clicked() {
            if self.cue_map {
                // MAP in the cue panel: this pad takes the cue point.
                self.cue_map = false;
                self.events.push(DeckEvent::Action(Action::MapHotcue {
                    deck: self.index,
                    slot,
                }));
            } else {
                out.push(self.deck(DeckCommand::Hotcue(slot)));
            }
        }
        if response.secondary_clicked()
            && let Some(id) = menu
        {
            self.open_cue_menu(ui.ctx(), id);
        }
        response.rect
    }

    fn slice_size(&mut self, ui: &mut Ui, index: usize, out: &mut Vec<Command>) {
        let label = |i: usize| match SLICE_SIZES[i] {
            0.25 => "1/4".to_owned(),
            0.5 => "1/2".to_owned(),
            b => format!("{b}"),
        };
        let mut chosen = index;
        select(("slice size", self.index), label(index))
            .width(48.0)
            .options(
                ui,
                &mut chosen,
                (0..SLICE_SIZES.len()).map(|i| (i, label(i))),
            )
            .on_hover_text(tr("Slice size in beats (an active loop is cut into eight)"));
        if chosen != index {
            out.push(self.deck(DeckCommand::SetSliceSize(chosen)));
        }
    }

    fn slice_pads(
        &mut self,
        ui: &mut Ui,
        view: fades_engine::FreezeView,
        width: f32,
        out: &mut Vec<Command>,
    ) {
        for n in 0..self.slice_buttons.len() {
            let held = view.held & (1 << n) != 0;
            let lit = match (held, view.current == Some(n)) {
                (true, _) => Lit::On,
                (false, true) => Lit::Half,
                (false, false) => Lit::Off,
            };
            let number = (n + 1).to_string();
            let pad = toolkit::Button::new(&number)
                .state(lit)
                .size(vec2(width, 24.0))
                .sense(Sense::click_and_drag());
            let response = ui.add(pad).on_hover_text(tr("Plays this slice while held"));
            if let Some(pressed) = self.slice_buttons[n].button(&response) {
                out.push(self.deck(DeckCommand::FreezeSlice { slice: n, pressed }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck_view::grid_panel::TABS_WIDTH;

    #[test]
    fn the_controller_marks_the_hot_cues_its_colour_pads_reach() {
        let marked = |pads| -> Vec<usize> {
            pad_row(pads)
                .iter()
                .filter_map(|p| match p {
                    RowPad::Hotcue {
                        slot,
                        reached: true,
                    } => Some(*slot),
                    _ => None,
                })
                .collect()
        };
        let hotcues = |upper, stems| Some(ControllerPads::Hotcues { upper, stems });
        assert!(marked(hotcues(false, false)).is_empty(), "eight on cues");
        assert!(marked(hotcues(true, false)).is_empty(), "flipped, no stems");
        assert_eq!(marked(hotcues(false, true)), [0, 1, 2, 3]);
        assert_eq!(marked(hotcues(true, true)), [4, 5, 6, 7], "on pads 1–4");
        assert!(marked(Some(ControllerPads::Loops)).is_empty(), "loops");
        assert!(marked(None).is_empty(), "no such controller");
        assert_eq!(
            pad_row(None)[7],
            RowPad::Hotcue {
                slot: 7,
                reached: false
            }
        );
    }

    #[test]
    fn a_row_that_fits_keeps_its_size_and_a_narrow_one_shrinks_to_the_room() {
        assert_eq!(fit(TRANSPORT_LEAST + 50.0, TRANSPORT_LEAST), 1.0);
        assert_eq!(fit(TRANSPORT_LEAST, TRANSPORT_LEAST), 1.0);
        let s = fit(300.0, TRANSPORT_LEAST);
        assert!((s * TRANSPORT_LEAST - 300.0).abs() < 1e-3);
        assert_eq!(fit(-5.0, TRANSPORT_LEAST), 0.0);
    }

    #[test]
    fn the_hotcue_row_ends_at_the_room_it_is_given() {
        let gap = 4.0;
        for room in [60.0, 150.0, 290.0, 300.0, 400.0, 683.0, 1200.0] {
            let (pad, s) = hotcue_widths(room, gap);
            // Eight pads with the gap after each, the group gap, the tabs.
            let row = 8.0 * (pad + gap * s) + s * (GROUP_GAP + TABS_WIDTH);
            assert!(row <= room + 1e-3, "{room}: the row takes {row}");
            assert!(pad >= MIN_PAD * s - 1e-3, "{room}: pads of {pad}");
            if s < 1.0 {
                assert!((row - room).abs() < 1e-3, "{room}: shrunk to fit, {row}");
            } else {
                assert!(pad >= MIN_PAD, "{room}: full-size pads of {pad}");
            }
        }
        // Wide enough: the tabs keep their size and the pads take the rest.
        let (pad, s) = hotcue_widths(683.0, gap);
        assert_eq!(s, 1.0);
        assert!((8.0 * (pad + gap) + GROUP_GAP + TABS_WIDTH - 683.0).abs() < 1e-3);
    }
}

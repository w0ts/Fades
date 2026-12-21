mod controller_row;
mod pickers;

pub(crate) use pickers::{PAD_MODE_WIDTH, SLICE_SIZE_WIDTH};

use crate::toolkit::Space;
use eframe::egui::{self, Rect, Sense, Ui, vec2};
use fades_control::pad_modes::{ControllerPads, PadMode, RowPad};
use fades_engine::{Command, CueKind, DeckCommand, DeckState, HOTCUES};

use crate::cue_look;
use crate::i18n::tr;
use crate::section_cues;
use crate::toolkit::{self, Icon, Lit, palette};

use super::{ARROW, DeckEvent, DeckView, Perform, SIZE_BUTTON, SIZES, pad_drag};
use fades_control::Action;

/// The height of the pad row's buttons: the pads, the pickers, the tabs.
pub(crate) const PAD_HEIGHT: f32 = if cfg!(target_os = "ios") { 36.0 } else { 24.0 };

/// The narrowest a hot cue pad gets: room for its digit.
const MIN_PAD: f32 = 14.0;

/// The play button is the widest on the row, the one found at a glance.
const PLAY_WIDTH: f32 = 72.0;
/// The play button's size on a deck's transport row at full size.
pub(super) const PLAY_SIZE: egui::Vec2 = vec2(PLAY_WIDTH, super::heights::TRANSPORT - 2.0);

/// The deck's play button: PLAY, or pause lit while it plays.
pub(super) fn play_look(playing: bool) -> toolkit::Button<'static> {
    let icon = if playing { Icon::Pause } else { Icon::Play };
    toolkit::Button::icon(icon)
        .lit(playing)
        .color(palette().play)
}

/// CUE, CUP and REV.
const HELD_WIDTH: f32 = 42.0;
/// The extra space between groups of the transport row: CUE and CUP, REV
/// and the sizes.
const GROUP_GAP: f32 = 8.0;
/// Between two buttons of the transport row.
const SPACE: f32 = 4.0;
/// The tiny gap between PLAY and CUE.
const PLAY_CUE_GAP: f32 = 2.0;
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
    PLAY_WIDTH + PLAY_CUE_GAP + HELD_WIDTH + GROUP_GAP + 2.0 * (HELD_WIDTH + SPACE) + GROUP_GAP;
/// The transport row with a single loop size between its arrows.
const TRANSPORT_LEAST: f32 =
    TRANSPORT_LEAD + 2.0 * (ARROW + SPACE) + SIZE_BUTTON + SPACE + LOOP_TAIL;

/// How much a row that needs `least` shrinks, buttons and spaces alike, to
/// fit `room`: not at all when it fits.
fn fit(room: f32, least: f32) -> f32 {
    (room / least).clamp(0.0, 1.0)
}

/// What follows the eight pads (each with `gap` after it) at full size:
/// the pad mode picker, the slice size list when `slice`, the gap after
/// each, and with `tabs` the group gap and the panel tabs.
fn pad_row_tail(gap: f32, slice: bool, tabs: bool) -> f32 {
    let slice = if slice { SLICE_SIZE_WIDTH + gap } else { 0.0 };
    let tabs = if tabs {
        GROUP_GAP + super::grid_panel::TABS_WIDTH
    } else {
        0.0
    };
    PAD_MODE_WIDTH + gap + slice + tabs
}

/// The pad row `room` wide with `gap` between its buttons and `tail`
/// after the pads (`pad_row_tail`): each pad's width and the scale of the
/// gaps, the pickers and the tabs. The pads share what the rest leaves,
/// down to a digit's width; narrower than that, everything shrinks
/// together. Either way the last tab ends at the row's right edge, where
/// the transport row's loop switch ends.
fn hotcue_widths(room: f32, gap: f32, tail: f32) -> (f32, f32) {
    let scale = fit(room, 8.0 * (MIN_PAD + gap) + tail);
    let pad = (room - scale * (tail + 8.0 * gap)) / 8.0;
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

/// The deck's pad row in pad mode `mode` on a deck with `stems`: what a
/// controller with pad modes of its own plays on the deck
/// (`controller_row`), or else the pads of the mode.
fn pad_row(controller: Option<ControllerPads>, mode: PadMode, stems: bool) -> [RowPad; HOTCUES] {
    controller
        .unwrap_or_else(|| ControllerPads::of_mode(mode, stems))
        .row()
}

/// What the hot cue row shows besides the pads: the slice size list only
/// in Freeze.
fn shows_slice_size(mode: PadMode) -> bool {
    mode == PadMode::Freeze
}

/// Why the controls in `rect` are greyed on an exact DVS deck, on hover.
fn exact_hint(ui: &Ui, rect: Rect, id: (usize, &str)) {
    ui.interact(rect, egui::Id::unique(id), Sense::hover())
        .on_disabled_hover_text(tr(crate::timecode::exact::HINT))
        .on_hover_text(tr(crate::timecode::exact::HINT));
}

impl DeckView {
    pub(super) fn bottom_bar(&mut self, ui: &mut Ui, state: &DeckState, out: &mut Vec<Command>) {
        let p = palette();
        ui.add_space(Space::XS);
        ui.horizontal(|ui| {
            // A deck too narrow for the row shrinks its buttons and spaces.
            let s = fit(ui.available_width(), TRANSPORT_LEAST);
            ui.spacing_mut().item_spacing.x = SPACE * s;
            ui.spacing_mut().button_padding = vec2(3.0, 4.0);
            let h = super::heights::TRANSPORT - 2.0;
            // PLAY and CUE (or a DVS deck's DVS and mode buttons, in their
            // place) go together: no gap between them.
            ui.spacing_mut().item_spacing.x = 0.0;
            let small = vec2(HELD_WIDTH * s, h);
            if self.dvs.is_some() {
                // A DVS deck's two buttons are as small as the others, with
                // the usual space between them.
                ui.spacing_mut().item_spacing.x = SPACE * s;
                self.dvs_button(ui, small);
                let mode = self
                    .dvs
                    .as_deref()
                    .map_or_else(Default::default, |d| d.deck.mode);
                self.timecode_mode_button(ui, (self.timecode, mode), Some((small, 13.0)));
                ui.spacing_mut().item_spacing.x = 0.0;
            } else {
                // A tiny gap between PLAY and CUE.
                ui.spacing_mut().item_spacing.x = PLAY_CUE_GAP * s;
                self.play_and_cue(ui, state, (h, s), out);
                ui.spacing_mut().item_spacing.x = 0.0;
            }
            ui.spacing_mut().item_spacing.x = SPACE * s;
            ui.add_space(GROUP_GAP * s);
            let held = Sense::click_and_drag();
            let hold = |text, down: bool, color| {
                toolkit::Button::new(text)
                    .lit(down)
                    .color(color)
                    .size(small)
                    .text_size(13.0)
                    .sense(held)
            };
            let deck = self.index;
            // A DVS deck has no CUP: the record plays the deck, and a CUP
            // held on it would fight the record.
            if self.dvs.is_none() {
                let cup = ui.add(hold("CUP", self.cup_button.down(), p.cue));
                crate::learn_mode::tag(ui, cup.rect, Action::Cup { deck });
                if let Some(down) = self.cup_button.button(&cup) {
                    out.push(self.deck(if down {
                        DeckCommand::CupDown
                    } else {
                        DeckCommand::CupUp
                    }));
                }
            }
            // An exact DVS deck goes where its record is, nowhere else.
            let exact = self.exact();
            let from = ui.cursor().min;
            if exact {
                ui.disable();
            }
            let rev = ui
                .add(hold("REV", state.reverse, p.lit))
                .on_hover_text(tr("Reverse while held"));
            crate::learn_mode::tag(ui, rev.rect, Action::Reverse { deck });
            if let Some(down) = self.rev_button.button(&rev) {
                out.push(self.deck(DeckCommand::Reverse(down)));
            }
            ui.add_space(GROUP_GAP * s);
            self.loop_controls(ui, state, (h, s), out);
            if exact {
                let row = Rect::from_min_max(from, ui.min_rect().max);
                exact_hint(ui, row, (self.index, "exact transport"));
            }
        });
    }

    /// The PLAY / pause button, `size` big.
    pub(super) fn play_button(
        &self,
        ui: &mut Ui,
        state: &DeckState,
        size: egui::Vec2,
        out: &mut Vec<Command>,
    ) -> egui::Response {
        let play = ui.add(play_look(state.playing).size(size));
        let deck = self.index;
        crate::learn_mode::tag(ui, play.rect, Action::PlayPause { deck });
        if play.clicked() {
            out.push(self.deck(DeckCommand::TogglePlay));
        }
        play
    }

    /// PLAY and CUE, `h` tall, `s` the transport row's scale.
    fn play_and_cue(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        (h, s): (f32, f32),
        out: &mut Vec<Command>,
    ) {
        let p = palette();
        self.play_button(ui, state, vec2(PLAY_WIDTH * s, h), out);
        let deck = self.index;
        let cue = toolkit::Button::new("CUE")
            .lit(self.cue_button.down())
            .color(p.cue)
            .size(vec2(HELD_WIDTH * s, h))
            .text_size(13.0)
            .sense(Sense::click_and_drag());
        let cue = ui.add(cue);
        crate::learn_mode::tag(ui, cue.rect, Action::Cue { deck });
        if let Some(down) = self.cue_button.button(&cue) {
            out.push(self.deck(if down {
                DeckCommand::CueDown
            } else {
                DeckCommand::CueUp
            }));
        }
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
            let deck = self.index;
            crate::learn_mode::tag(ui, response.rect, Action::LoopSize { deck, beats });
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
        // IN, OUT and the loop switch end at the row's right edge, as the
        // pad row's last tab does: what the loop sizes leave goes before IN.
        let ends = s * (IN_WIDTH + OUT_WIDTH + SWITCH_WIDTH + 2.0 * SPACE);
        ui.add_space((ui.available_width() - ends).max(LOOP_GAP * s));
        let deck = self.index;
        let loop_in = ui.add(toolkit::Button::new("IN").size(vec2(IN_WIDTH * s, h)));
        crate::learn_mode::tag(ui, loop_in.rect, Action::LoopIn { deck });
        if loop_in.clicked() {
            out.push(self.deck(DeckCommand::LoopIn));
        }
        let loop_out = ui.add(toolkit::Button::new("OUT").size(vec2(OUT_WIDTH * s, h)));
        crate::learn_mode::tag(ui, loop_out.rect, Action::LoopOut { deck });
        if loop_out.clicked() {
            out.push(self.deck(DeckCommand::LoopOut));
        }
        let mut looping = ui.add(
            toolkit::Button::new(crate::theme::RESET)
                .lit(state.loop_active)
                .color(toolkit::LOOP)
                .size(vec2(SWITCH_WIDTH * s, h)),
        );
        crate::learn_mode::tag(ui, looping.rect, Action::LoopActive { deck });
        let goes = self.features.deck_loop();
        if let Some(hint) = goes.hint().filter(|_| state.loop_active) {
            looping = looping
                .interact(eframe::egui::Sense::drag())
                .on_hover_text(format!("{}. {}", tr("Loop on / off"), tr(hint)));
            let save = &mut self.pending.save_loop;
            Self::loop_drag_source(&looping, self.index, goes, save);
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
            let mode = self.pad_mode.mode();
            // Freeze not taken yet (no track): the pads still show, unlit.
            let freeze = shows_slice_size(mode).then(|| state.freeze.unwrap_or_default());
            let gap = ui.spacing().item_spacing.x;
            // The pads, the pad mode picker (and the slice size), the tabs:
            // the pads take what the rest leaves.
            // A performance deck has no panel under it, so no tabs for one.
            let tabs = self.perform == Perform::Off;
            let tail = pad_row_tail(gap, freeze.is_some(), tabs);
            let (width, s) = hotcue_widths(ui.available_width(), gap, tail);
            ui.spacing_mut().item_spacing.x = gap * s;
            let exact = self.exact();
            let pads = ui.add_enabled_ui(!exact, |ui| {
                if let Some(view) = freeze {
                    self.slice_pads(ui, (view, state.freeze.is_some()), width, out);
                } else {
                    self.hotcue_pads(ui, state, width, out);
                }
            });
            if exact {
                exact_hint(ui, pads.response.rect, (self.index, "exact pads"));
            }
            let picker = self.pad_mode_picker(ui, mode, s);
            let slice = freeze.map(|view| self.slice_size(ui, (view.size_index, s), out));
            self.pickers_drawn = (Some(picker), slice);
            if tabs {
                ui.add_space(GROUP_GAP * s);
                self.panel_tabs(ui, s);
            }
        });
    }

    /// The pad row, `width` wide each: the pads of the deck's mode, as the
    /// controller's pads play them when one with pad modes plays the deck.
    fn hotcue_pads(&mut self, ui: &mut Ui, state: &DeckState, width: f32, out: &mut Vec<Command>) {
        let row = pad_row(self.controller_pads, self.pad_mode.mode(), state.stems);
        let controller = self.controller_pads.is_some();
        for pad in row {
            match pad {
                RowPad::Hotcue { slot, reached } => {
                    let rect = self.hotcue_pad(ui, state, slot, width, out);
                    if reached && controller {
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
        let fill = set.map(|h| cue_look::colour(h.kind, name));
        let text = pad_text(ui, set.map(|h| (name, h.kind)), slot, width);
        let italic = set.is_some() && listed.is_some_and(|(_, c)| section_cues::is_auto(c));
        // A pad with a cue in the deck's list drags it to another pad.
        let movable = set.is_some() && menu.is_some();
        let pad = toolkit::Button::new(&text)
            .lit(fill.is_some())
            .color(fill.unwrap_or(palette().control))
            .size(vec2(width, self.pad_height()))
            .text_size(PAD_TEXT)
            .italic(italic)
            .sense(pad_drag::pad_sense(movable));
        let hint = if set.is_some() {
            tr("Click: jump · Drag: to another pad · Right-click: name, type, pad or delete")
        } else {
            tr("Click: set a hotcue here")
        };
        let response = ui.add(pad).on_hover_text(hint);
        let face = fill.filter(|_| movable).map(|fill| pad_drag::PadFace {
            text: &text,
            text_size: PAD_TEXT,
            fill,
            italic,
        });
        self.pad_drag(ui, &response, slot, face);
        let deck = self.index;
        crate::learn_mode::tag(ui, response.rect, Action::Hotcue { deck, slot });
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

    /// The eight slice pads of Freeze; `frozen` while the deck is (a slice
    /// pressed on a deck not frozen yet freezes it first).
    fn slice_pads(
        &mut self,
        ui: &mut Ui,
        (view, frozen): (fades_engine::FreezeView, bool),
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
                .size(vec2(width, self.pad_height()))
                .sense(Sense::click_and_drag());
            let response = ui.add(pad).on_hover_text(tr("Plays this slice while held"));
            let deck = self.index;
            crate::learn_mode::tag(ui, response.rect, Action::Slice { deck, slot: n });
            if let Some(pressed) = self.slice_buttons[n].button(&response) {
                if pressed && !frozen {
                    out.push(self.deck(DeckCommand::SetFreeze {
                        on: true,
                        loop_beats: self.loop_beats,
                    }));
                }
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
            pad_row(pads, PadMode::Hotcues, false)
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
            pad_row(None, PadMode::Hotcues, true)[7],
            RowPad::Hotcue {
                slot: 7,
                reached: false
            }
        );
    }

    #[test]
    fn without_a_controller_the_row_shows_the_deck_s_mode() {
        let row = |mode, stems| pad_row(None, mode, stems);
        assert_eq!(row(PadMode::HotcuesStems, true)[4], RowPad::Stem(0));
        assert_eq!(
            row(PadMode::HotcuesStems, false)[4],
            RowPad::Hotcue {
                slot: 4,
                reached: false
            },
            "no stems: eight hot cues"
        );
        assert_eq!(row(PadMode::BeatJump, true)[0], RowPad::Jump(-1.0));
        assert_eq!(row(PadMode::Loops, true), ControllerPads::Loops.row());
        assert_eq!(row(PadMode::Freeze, true)[3], RowPad::Slice(3));
        assert_eq!(row(PadMode::Move, false)[7], RowPad::Move(0.25));
        let s4 = Some(ControllerPads::BeatJump);
        assert_eq!(
            pad_row(s4, PadMode::BeatJump, false),
            ControllerPads::BeatJump.row(),
            "the controller's pads as it plays them"
        );
        assert!(shows_slice_size(PadMode::Freeze));
        assert!(
            PadMode::ALL
                .into_iter()
                .filter(|&m| m != PadMode::Freeze)
                .all(|m| !shows_slice_size(m))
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
        for slice in [false, true] {
            let tail = pad_row_tail(gap, slice, true);
            for room in [60.0, 150.0, 290.0, 300.0, 400.0, 683.0, 1200.0] {
                let (pad, s) = hotcue_widths(room, gap, tail);
                // Eight pads with the gap after each, the pad mode picker
                // and its gap, the slice size and its gap, the group gap,
                // the tabs: each as wide as drawn.
                let slice_size = if slice { SLICE_SIZE_WIDTH + gap } else { 0.0 };
                let row = 8.0 * (pad + gap * s)
                    + s * (PAD_MODE_WIDTH + gap + slice_size + GROUP_GAP + TABS_WIDTH);
                assert!(
                    (row - room).abs() < 1e-3,
                    "{room}, slice {slice}: the row takes {row}"
                );
                assert!(pad >= MIN_PAD * s - 1e-3, "{room}: pads of {pad}");
                if s >= 1.0 {
                    assert!(pad >= MIN_PAD, "{room}: full-size pads of {pad}");
                }
            }
        }
        // Wide enough: the rest keeps its size and the pads take what is
        // left.
        let (pad, s) = hotcue_widths(683.0, gap, pad_row_tail(gap, false, true));
        assert_eq!(s, 1.0);
        assert!(
            (8.0 * (pad + gap) + PAD_MODE_WIDTH + gap + GROUP_GAP + TABS_WIDTH - 683.0).abs()
                < 1e-3
        );
    }
}

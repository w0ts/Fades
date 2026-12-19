//! The deck's pad row in the modes that play no hot cue (beat jump, loops,
//! move, the stems), and while a controller with pad modes of its own (the
//! S4 MK2) plays the deck: it shows what the controller's pads do, in
//! place, and a click does what the controller's pad does. The hot cues the
//! controller's colour pads reach carry a dot in the deck's colour.

use eframe::egui::{Rect, Stroke, Ui, vec2};
use fades_control::pad_modes::RowPad;
use fades_engine::DeckState;

use crate::i18n::tr;
use crate::theme;
use crate::toolkit::{self, Lit, palette};

use super::{DeckEvent, DeckView, PAD_TEXT};

/// The radius of the dot on a hot cue the controller reaches, its dark ring
/// and its inset from the pad's corner.
pub(super) const MARK_RADIUS: f32 = 3.25;
const MARK_RING: f32 = 1.0;
const MARK_INSET: f32 = 6.0;

/// The dot in the deck's colour, ringed dark so it reads on any pad fill,
/// at a pad's top right corner.
pub(super) fn mark(ui: &Ui, rect: Rect, deck: usize) {
    let t = theme::get(ui.ctx());
    let at = rect.right_top() + vec2(-MARK_INSET, MARK_INSET);
    let painter = ui.painter();
    painter.circle_filled(at, MARK_RADIUS, t.deck(deck));
    painter.circle_stroke(at, MARK_RADIUS, Stroke::new(MARK_RING, t.well));
}

/// What a pad that plays no hot cue says.
pub(super) fn label(pad: RowPad) -> String {
    let beats = |b: f64| crate::screen::beats_label(b.abs());
    match pad {
        RowPad::Hotcue { slot, .. } => (slot + 1).to_string(),
        RowPad::Stem(stem) => format!("{} {}", tr("Stem"), stem + 1),
        RowPad::Jump(b) if b < 0.0 => format!("◀ {}", beats(b)),
        RowPad::Jump(b) => format!("{} ▶", beats(b)),
        RowPad::Loop(b) => beats(b),
        RowPad::Slice(n) => (n + 1).to_string(),
        RowPad::Move(b) if b < 0.0 => format!("‹ {}", beats(b)),
        RowPad::Move(b) => format!("{} ›", beats(b)),
    }
}

/// How lit a pad that plays no hot cue is: a jump half lit; a loop half lit,
/// fully while it is the loop playing (`loop_beats` long, `looping`); a stem
/// lit while it plays (not `muted`).
pub(super) fn lit(pad: RowPad, (looping, loop_beats): (bool, f64), muted: bool) -> Lit {
    match pad {
        RowPad::Loop(b) if looping && (b - loop_beats).abs() < 1e-9 => Lit::On,
        RowPad::Jump(_) | RowPad::Loop(_) | RowPad::Move(_) => Lit::Half,
        RowPad::Stem(_) => (!muted).into(),
        RowPad::Hotcue { .. } | RowPad::Slice(_) => Lit::Off,
    }
}

impl DeckView {
    /// A pad that plays what the controller's pad plays: a beat jump, a
    /// loop or a stem, `width` wide.
    pub(super) fn controller_pad(
        &mut self,
        ui: &mut Ui,
        state: &DeckState,
        pad: RowPad,
        width: f32,
    ) {
        let t = theme::get(ui.ctx());
        let muted = match pad {
            RowPad::Stem(stem) => self.stem_controls.get(stem).is_some_and(|c| c.mute),
            _ => false,
        };
        let colour = match pad {
            RowPad::Jump(_) => t.master,
            RowPad::Loop(_) => toolkit::LOOP,
            RowPad::Move(_) => palette().cue,
            RowPad::Stem(_) | RowPad::Hotcue { .. } | RowPad::Slice(_) => palette().lit,
        };
        let text = label(pad);
        let button = toolkit::Button::new(&text)
            .state(lit(pad, (state.loop_active, self.loop_beats()), muted))
            .color(colour)
            .size(vec2(width, self.pad_height()))
            .text_size(PAD_TEXT);
        let action = pad.action(self.index);
        let hint = tr("Plays what this pad plays in the pad mode (on the controller too)");
        let usable = !matches!(pad, RowPad::Stem(_)) || self.stems_usable();
        let response = ui.add_enabled(usable, button).on_hover_text(hint);
        crate::learn_mode::tag(ui, response.rect, action);
        if response.clicked() {
            self.events.push(DeckEvent::Action(action));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_control::pad_modes::ControllerPads;

    #[test]
    fn jump_loop_and_stem_pads_say_what_they_do() {
        let labels = |pads: ControllerPads| pads.row().map(label);
        assert_eq!(
            labels(ControllerPads::BeatJump),
            ["◀ 1", "◀ 2", "◀ 4", "◀ 8", "1 ▶", "2 ▶", "4 ▶", "8 ▶"]
        );
        assert_eq!(
            labels(ControllerPads::Loops),
            ["1", "2", "4", "8", "1/4", "1/2", "16", "32"]
        );
        let stems = labels(ControllerPads::Hotcues {
            upper: false,
            stems: true,
        });
        assert_eq!(stems[4..], ["Stem 1", "Stem 2", "Stem 3", "Stem 4"]);
        assert_eq!(
            labels(ControllerPads::Move),
            [
                "‹ 1/4", "‹ 1/8", "‹ 1/16", "‹ 1/32", "1/32 ›", "1/16 ›", "1/8 ›", "1/4 ›"
            ]
        );
        assert_eq!(labels(ControllerPads::Freeze)[7], "8");
    }

    #[test]
    fn the_playing_loop_and_the_stems_that_play_are_lit() {
        let four = RowPad::Loop(4.0);
        assert_eq!(lit(four, (true, 4.0), false), Lit::On);
        assert_eq!(lit(four, (false, 4.0), false), Lit::Half, "no loop");
        assert_eq!(lit(RowPad::Loop(2.0), (true, 4.0), false), Lit::Half);
        assert_eq!(lit(RowPad::Jump(-1.0), (true, 4.0), false), Lit::Half);
        assert_eq!(lit(RowPad::Stem(0), (false, 4.0), false), Lit::On);
        assert_eq!(lit(RowPad::Stem(0), (false, 4.0), true), Lit::Off, "muted");
    }
}

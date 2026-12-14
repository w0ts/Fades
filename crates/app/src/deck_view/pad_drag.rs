//! A hot cue pad dragged onto another pad of its deck moves its cue there,
//! swapping with the cue that pad had (`crate::pad_move`).

use eframe::egui::{Color32, Response, Sense, Ui};

use crate::cue_list::CueEdit;
use crate::pad_move::PadDrag;
use crate::toolkit::button::carried;
use crate::widgets;

use super::DeckView;

/// How a set pad looks: what its copy under the pointer shows.
pub(super) struct PadFace<'a> {
    pub text: &'a str,
    pub text_size: f32,
    pub fill: Color32,
    pub italic: bool,
}

/// What a pad senses: a set pad also drags. A press that moves past
/// egui's click distance is a drag and no longer a click, so a drag never
/// plays the cue.
pub(super) fn pad_sense(set: bool) -> Sense {
    if set {
        Sense::click_and_drag()
    } else {
        Sense::click()
    }
}

impl DeckView {
    /// Pad `slot`, drawn as `response`, in a move of hot cues: a set pad
    /// (`face`) drags its cue, a copy of it following the pointer; a pad of
    /// the deck is outlined while another one of its pads is held over it,
    /// and that pad's cue moves to it when it is dropped there.
    pub(super) fn pad_drag(
        &mut self,
        ui: &Ui,
        response: &Response,
        slot: usize,
        face: Option<PadFace>,
    ) {
        let deck = self.index;
        if let Some(face) = face {
            response.dnd_set_drag_payload(PadDrag { deck, slot });
            if response.dragged() {
                let look = (face.text, face.text_size, face.fill, face.italic);
                carried::ghost(ui.ctx(), response.rect, look);
            }
        }
        if response
            .dnd_hover_payload::<PadDrag>()
            .is_some_and(|d| d.onto(deck, slot).is_some())
        {
            carried::landing(ui, response.rect);
        }
        let from = widgets::released::<PadDrag>(response).and_then(|d| d.onto(deck, slot));
        let cue = from.and_then(|from| self.cues()?.on_slot(from).map(|(id, _)| id));
        if let Some(id) = cue {
            self.cue_edits.push((id, CueEdit::MovePad(slot)));
        }
    }
}

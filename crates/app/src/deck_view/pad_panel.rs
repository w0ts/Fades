use eframe::egui::{Ui, vec2};
use fades_control::pad_modes::PADS;
use fades_engine::DeckState;

use crate::i18n::tr;
use crate::section_cues;
use crate::theme;
use crate::toolkit::{self, palette};
use crate::widgets;

use super::DeckView;

/// The pads of a controller that changes them with mode buttons, in the
/// mode it is in.
#[derive(Debug, Clone, PartialEq)]
pub struct PadModeView {
    pub names: Vec<String>,
    /// The mode shown.
    pub mode: usize,
    /// The mode the controller is in.
    pub controller_mode: usize,
    pub pads: [PadLabel; PADS],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PadLabel {
    pub text: String,
    pub lit: bool,
    /// The hot cue the pad plays, shown with its name in its type's colour.
    pub hotcue: Option<usize>,
}

impl DeckView {
    pub(super) fn pad_mode_panel(&mut self, ui: &mut Ui, state: &DeckState) {
        let Some(view) = &self.pad_modes else {
            return;
        };
        let t = theme::get(ui.ctx());
        let mut picked = None;
        ui.spacing_mut().item_spacing.y = 3.0;
        // One row of modes, as the deck's height counts it.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
            for (i, name) in view.names.iter().enumerate() {
                let colour = if i == view.mode {
                    crate::toolkit::ink::Ink::Accent.color()
                } else {
                    t.text_dim
                };
                let hint = if i == view.controller_mode {
                    tr("The mode the controller is in")
                } else {
                    tr("Show the pads of this mode; the controller's mode buttons switch back")
                };
                if widgets::chip_button(ui, name, colour)
                    .on_hover_text(hint)
                    .clicked()
                {
                    picked = Some(i);
                }
            }
        });
        if let Some(i) = picked {
            self.pad_mode_pick = (i != view.controller_mode).then_some(i);
        }
        let Some(view) = &self.pad_modes else {
            return;
        };
        let pads = view.pads.clone();
        let mut menu = None;
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let room = ui.available_width() - gap * 7.0;
            let width = (room / 8.0).max(24.0);
            for pad in &pads {
                let cue = pad
                    .hotcue
                    .and_then(|slot| Some((slot, state.hotcues.get(slot).copied().flatten()?)));
                let listed = cue.and_then(|(slot, _)| self.cues()?.on_slot(slot));
                let listed_id = listed.map(|(id, _)| id);
                let italic = cue.is_some() && listed.is_some_and(|(_, c)| section_cues::is_auto(c));
                let (text, fill) = match cue {
                    Some((slot, h)) => {
                        let name = listed.map_or("", |(_, c)| c.name.as_str());
                        let text = super::bottom::pad_text(ui, Some((name, h.kind)), slot, width);
                        (text, Some(crate::cue_look::colour(h.kind, name)))
                    }
                    None => (pad.text.clone(), pad.lit.then_some(palette().lit)),
                };
                // A pad playing a hot cue of the deck's list drags it to
                // another hot cue pad.
                let movable = cue.is_some() && listed_id.is_some();
                let button = toolkit::Button::new(&text)
                    .lit(fill.is_some())
                    .color(fill.unwrap_or(palette().control))
                    .size(vec2(width, 22.0))
                    .italic(italic)
                    .sense(super::pad_drag::pad_sense(movable));
                let response = ui
                    .add(button)
                    .on_hover_text(tr("What this pad does on the controller in this mode"));
                if response.secondary_clicked() {
                    menu = listed_id;
                }
                if let Some(slot) = pad.hotcue {
                    let face = fill
                        .filter(|_| movable)
                        .map(|fill| super::pad_drag::PadFace {
                            text: &text,
                            text_size: toolkit::button::TEXT_SIZE,
                            fill,
                            italic,
                        });
                    self.pad_drag(ui, &response, slot, face);
                }
            }
        });
        if let Some(id) = menu {
            self.open_cue_menu(ui.ctx(), id);
        }
    }
}

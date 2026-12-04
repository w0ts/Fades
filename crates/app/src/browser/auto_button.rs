//! The AUTO button in the bar over the matches ("Next"): its modes act
//! only on the tracks loaded from there. The modes and their rules are in `crate::automation`; the app
//! carries them out (`app/automation.rs`).

use std::collections::HashSet;

use eframe::egui::{self, Color32, RichText, Ui};

use crate::automation::Mode;
use crate::i18n::tr;
use crate::theme;
use crate::toolkit::button::{self, Icon, Lit};

use super::Browser;

/// What the button shows, set by the app every frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoView {
    pub mode: Mode,
    /// An Auto DJ transition is in flight.
    pub in_flight: bool,
}

/// What a click asks the app for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRequest {
    Cycle,
    Choose(Mode),
    CancelTransition,
}

#[derive(Debug, Default)]
pub struct AutoButton {
    pub view: AutoView,
    requests: Vec<AutoRequest>,
}

impl AutoButton {
    pub fn take_requests(&mut self) -> Vec<AutoRequest> {
        std::mem::take(&mut self.requests)
    }

    /// AUTO and its mode: a click moves to the next mode, a right-click
    /// lists the modes (and cancels an Auto DJ transition in flight).
    pub fn ui(&mut self, ui: &mut Ui) {
        let view = self.view;
        let size = egui::vec2(ui.available_width(), 20.0);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let pressed = response.is_pointer_button_down_on();
        let fill = button::fill(Lit::Off, OFF, response.hovered(), pressed);
        ui.painter().rect_filled(rect, 2.0, fill);
        let (icon, ink) = look(view, &theme::get(ui.ctx()));
        button::paint_icon(ui.painter(), rect.center(), icon, ink);
        let response = response.on_hover_text(tooltip(view.mode));
        if response.clicked() {
            self.requests.push(AutoRequest::Cycle);
        }
        response.context_menu(|ui| self.menu(ui));
    }

    fn menu(&mut self, ui: &mut Ui) {
        let view = self.view;
        if view.mode == Mode::AutoDj && view.in_flight {
            if ui.button(tr("Cancel transition")).clicked() {
                self.requests.push(AutoRequest::CancelTransition);
                ui.close();
            }
            ui.separator();
        }
        ui.label(RichText::new(tr("Automation for the tracks loaded from Next")).weak());
        for mode in Mode::ALL {
            let tick = if mode == view.mode { "✓" } else { "   " };
            let picked = ui
                .button(format!("{tick}  {}", tr(mode.name())))
                .on_hover_text(tooltip(mode))
                .clicked();
            if picked {
                self.requests.push(AutoRequest::Choose(mode));
                ui.close();
            }
        }
    }
}

/// The Off icon's grey, and the green of a mode that is on.
const OFF: Color32 = Color32::from_rgb(0x55, 0x55, 0x77);
const ON: Color32 = Color32::from_rgb(0xbd, 0xf1, 0x64);

/// Each mode's icon and colour; Auto DJ turns orange while it mixes.
fn look(view: AutoView, t: &theme::Theme) -> (Icon, Color32) {
    match view.mode {
        Mode::Off => (Icon::Off, OFF),
        Mode::PlayCue => (Icon::Headphones, ON),
        Mode::AutoMix => (Icon::Play, ON),
        Mode::AutoDj if view.in_flight => (Icon::Wand, t.cue),
        Mode::AutoDj => (Icon::Wand, ON),
    }
}

fn tooltip(mode: Mode) -> String {
    let steps: Vec<String> = mode
        .steps()
        .iter()
        .map(|s| format!("• {}", tr(s)))
        .collect();
    format!(
        "{}: {}\n{}",
        tr("Automation"),
        tr(mode.name()),
        steps.join("\n")
    )
}

impl Browser {
    /// The tracks played this session.
    pub(crate) fn played_tracks(&self) -> &HashSet<i64> {
        &self.played
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_asks_for_the_next_mode_once() {
        let mut b = AutoButton::default();
        b.requests.push(AutoRequest::Cycle);
        assert_eq!(b.take_requests(), [AutoRequest::Cycle]);
        assert_eq!(b.take_requests(), []);
    }

    #[test]
    fn each_mode_has_its_own_icon_and_auto_dj_turns_orange_while_mixing() {
        let t = theme::get(&egui::Context::default());
        let icons: HashSet<_> = Mode::ALL
            .iter()
            .map(|&mode| {
                look(
                    AutoView {
                        mode,
                        in_flight: false,
                    },
                    &t,
                )
                .0
            })
            .collect();
        assert_eq!(icons.len(), Mode::ALL.len());
        assert_eq!(look(AutoView::default(), &t), (Icon::Headphones, ON));
        let mixing = AutoView {
            mode: Mode::AutoDj,
            in_flight: true,
        };
        assert_eq!(look(mixing, &t), (Icon::Wand, t.cue));
    }

    #[test]
    fn the_tooltip_lists_the_steps() {
        let text = tooltip(Mode::PlayCue);
        assert!(text.contains("Play + Cue"));
        assert!(text.contains("Start playback with beat-sync"));
    }
}

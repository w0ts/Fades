//! An Overbridge deck's two panels, kept for its box: its settings (Low
//! latency or Normal, the safety buffer, tight starts and the shift on a
//! Digitone II) and a Digitone II's routes (where each of its pairs goes:
//! a stem, the deck under no stem, or the headphones; on a box running
//! Wishes the input is its cue mix, locked to the headphones).

use eframe::egui::{self, Ui, vec2};
use fades_dn2::audio::{SAFETY_MS, SAFETY_RANGE};
use fades_dn2::route::{self, PAIRS, Route};
use fades_engine::dn2_deck::SHIFT_MS;

use super::DeckView;
use super::dn2::Dn2Panel;
use super::dvs_calibration::slider;
use super::layout_menu::{ROW, TEXT};
use crate::dn2::box_settings::{BoxSettings, Latency};
use crate::i18n::tr;
use crate::toolkit::popup::{self, Popup, Size};
use crate::toolkit::{self, Space};

/// The sliders' length in the settings panel.
const SLIDER: f32 = 220.0;
/// The routes panel's size.
const ROUTES_SIZE: egui::Vec2 = vec2(620.0, 560.0);
const ROUTES_MIN: egui::Vec2 = vec2(480.0, 300.0);

/// What a route reads as in the panel.
pub(crate) fn route_label(route: Route) -> &'static str {
    match route {
        Route::Stem1 => "Stem 1",
        Route::Stem2 => "Stem 2",
        Route::Stem3 => "Stem 3",
        Route::Stem4 => "Stem 4",
        Route::Main => "No stem",
        Route::Headphones => "Headphones",
    }
}

/// The routes with pair `p` sent to `to`; the locked input stays where it
/// is.
pub(crate) fn routed(settings: BoxSettings, p: usize, to: Route, wishes: bool) -> BoxSettings {
    if p >= PAIRS || (p == route::IN && wishes) {
        return settings;
    }
    let mut routes = settings.routes;
    routes[p] = to;
    BoxSettings { routes, ..settings }
}

impl DeckView {
    /// Draws the open panel, if any.
    pub(super) fn dn2_panels(&mut self, ctx: &egui::Context) {
        let Some(panel) = self.dn2_panel else {
            return;
        };
        let Some(look) = self.dn2.look.clone() else {
            self.dn2_panel = None;
            return;
        };
        let (title, size) = match panel {
            Dn2Panel::Settings => ("Box Settings", Size::Medium),
            Dn2Panel::Routes => (
                "Box Routes",
                Size::Large {
                    default: ROUTES_SIZE,
                    min: ROUTES_MIN,
                },
            ),
        };
        let mut edited = look.settings;
        let shown = Popup::new(("overbridge panel", self.index, panel), title)
            .size(size)
            .primary("Done")
            .show(ctx, |ui| match panel {
                Dn2Panel::Settings => settings_body(ui, &mut edited, look.groups()),
                Dn2Panel::Routes => routes_body(ui, &mut edited, look.wishes),
            });
        self.send_box_settings(edited.clamped());
        if shown.answer.is_some() {
            self.dn2_panel = None;
        }
    }
}

fn settings_body(ui: &mut Ui, s: &mut BoxSettings, digitone_ii: bool) {
    popup::field(ui, "Latency", |ui| {
        for latency in Latency::ALL {
            let on = Latency::of(s.safety_ms) == Some(latency);
            if ui
                .add(toolkit::Button::new(tr(latency.label())).lit(on))
                .clicked()
            {
                *s = s.with_latency(latency);
            }
        }
    });
    popup::field(ui, "Safety buffer", |ui| {
        let range = (SAFETY_RANGE, SAFETY_MS);
        slider(ui, &mut s.safety_ms, range, SLIDER, &|v| {
            format!("{v:.0} ms")
        });
    });
    popup::hint(
        ui,
        "Room for late USB transfers: less is heard sooner, more never drops out.",
    );
    if !digitone_ii {
        return;
    }
    ui.add_space(Space::S);
    popup::field(ui, "Tight starts", |ui| {
        let on = s.tight_starts;
        if ui
            .add(toolkit::Button::new(if on { tr("On") } else { tr("Off") }).lit(on))
            .clicked()
        {
            s.tight_starts = !on;
        }
    });
    popup::hint(
        ui,
        "A start keeps its first beat when it reaches the box a little late, instead of waiting for the next bar.",
    );
    popup::field(ui, "Shift", |ui| {
        let range = (SHIFT_MS, 0.0);
        slider(ui, &mut s.shift_ms, range, SLIDER, &|v| {
            format!("{v:+.2} ms")
        });
    });
    popup::hint(ui, "The box against the master's beats: more is later.");
}

fn routes_body(ui: &mut Ui, s: &mut BoxSettings, wishes: bool) {
    popup::hint(
        ui,
        "Where each of the box's pairs goes: a stem, the deck under no stem, or the headphones only.",
    );
    ui.add_space(Space::S);
    let label = popup::LABEL_COLUMN;
    let gap = ui.spacing().item_spacing.x;
    let cells = Route::ALL.len() as f32;
    let cell = ((ui.available_width() - label - cells * gap) / cells).max(ROW);
    for p in 0..PAIRS {
        let locked = p == route::IN && wishes;
        let current = s.routes(wishes)[p];
        popup::field(ui, route::pair_name(p), |ui| {
            for to in Route::ALL {
                let text = if locked && to == Route::Headphones {
                    tr("Headphones (cue)")
                } else {
                    tr(route_label(to))
                };
                if locked && to != Route::Headphones {
                    continue;
                }
                let button = toolkit::Button::new(text)
                    .lit(current == to)
                    .text_size(TEXT)
                    .size(vec2(cell, ROW));
                let clicked = ui.add_enabled(!locked, button).clicked();
                if clicked {
                    *s = routed(*s, p, to, wishes);
                }
            }
        });
    }
    if wishes {
        popup::hint(
            ui,
            "The box runs Wishes: its IN pair is its cue mix, always in the headphones.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_goes_where_it_is_sent_but_the_locked_input_stays() {
        let s = BoxSettings::default();
        let moved = routed(s, 2, Route::Headphones, true);
        assert_eq!(moved.routes[2], Route::Headphones);
        assert_eq!(routed(s, route::IN, Route::Stem1, true), s, "locked");
        assert_eq!(
            routed(s, route::IN, Route::Stem1, false).routes[route::IN],
            Route::Stem1,
            "a stock box's input is a pair like the others"
        );
        assert_eq!(routed(s, PAIRS, Route::Stem1, false), s);
    }

    #[test]
    fn every_route_has_a_label() {
        let labels: std::collections::BTreeSet<_> = Route::ALL.map(route_label).into();
        assert_eq!(labels.len(), Route::ALL.len());
    }
}

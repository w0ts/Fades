//! An Overbridge deck's one panel, kept for its box: the latency it adds,
//! on a Digitone II the latency switch (Low latency, or Normal with its
//! early start), the safety buffer, and on a Digitone II its routes under
//! them (where each of its pairs goes: a stem, the deck under no stem, or
//! the headphones; on a box running Wishes the input is its cue mix, locked
//! to the headphones).

use eframe::egui::{self, Ui, vec2};
use fades_dn2::audio::{SAFETY_MS, SAFETY_RANGE};
use fades_dn2::route::{self, PAIRS, Route};

use super::DeckView;
use super::dvs_calibration::slider;
use super::layout_menu::{ROW, TEXT};
use crate::dn2::box_settings::{BoxSettings, Latency, LatencyParts};
use crate::i18n::tr;
use crate::toolkit::popup::{self, Popup, Size};
use crate::toolkit::{self, Space};

/// The sliders' length in the settings panel.
const SLIDER: f32 = 220.0;
/// The panel's size with the routes in it.
const ROUTES_SIZE: egui::Vec2 = vec2(620.0, 720.0);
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
    /// Draws the panel while it is open.
    pub(super) fn dn2_panels(&mut self, ctx: &egui::Context) {
        if !self.dn2_panel {
            return;
        }
        let Some(look) = self.dn2.look.clone() else {
            self.dn2_panel = false;
            return;
        };
        let groups = look.groups();
        let size = if groups {
            Size::Large {
                default: ROUTES_SIZE,
                min: ROUTES_MIN,
            }
        } else {
            Size::Medium
        };
        let mut edited = look.settings;
        let shown = Popup::new(("overbridge panel", self.index), "Box Settings")
            .size(size)
            .primary("Done")
            .show(ctx, |ui| {
                if !groups {
                    settings_body(ui, &mut edited, false, look.latency);
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt(("overbridge panel body", self.index))
                    .show(ui, |ui| {
                        settings_body(ui, &mut edited, true, look.latency);
                        ui.add_space(Space::M);
                        routes_body(ui, &mut edited, look.wishes);
                    });
            });
        self.send_box_settings(edited.clamped());
        if shown.answer.is_some() {
            self.dn2_panel = false;
        }
    }
}

/// The latency's line ("45.3 ms", "—" while the deck does not run) and
/// its parts.
pub(crate) fn latency_text(latency: Option<LatencyParts>) -> (String, Option<String>) {
    let Some(l) = latency else {
        return ("—".to_owned(), None);
    };
    let parts = format!(
        "{} {:.1} ms · {} {:.1} ms · {} {:.1} ms",
        tr("Box ring and resampler"),
        l.ring,
        tr("Early start"),
        l.lead,
        tr("Output device"),
        l.output,
    );
    (format!("{:.1} ms", l.total_ms()), Some(parts))
}

fn settings_body(
    ui: &mut Ui,
    s: &mut BoxSettings,
    digitone_ii: bool,
    latency: Option<LatencyParts>,
) {
    let (total, parts) = latency_text(latency);
    popup::field(ui, "Latency", |ui| {
        ui.label(toolkit::ink::rich(total, toolkit::ink::Ink::Text))
    });
    if let Some(parts) = parts {
        toolkit::text::hint(ui, parts);
    }
    ui.add_space(Space::S);
    if digitone_ii {
        popup::field(ui, "Starts", |ui| {
            for latency in Latency::ALL {
                let on = s.latency() == latency;
                if ui
                    .add(toolkit::Button::new(tr(latency.label())).lit(on))
                    .clicked()
                {
                    *s = s.with_latency(latency);
                }
            }
        });
        popup::hint(
            ui,
            "Normal: a start keeps its first beat when it reaches the box a little late, instead of waiting for the next bar; the box is heard 36 ms later.",
        );
        ui.add_space(Space::S);
    }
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
}

fn routes_body(ui: &mut Ui, s: &mut BoxSettings, wishes: bool) {
    toolkit::text::caption(ui, tr("Routes"));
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
    fn the_latency_reads_in_ms_with_its_parts_or_a_dash() {
        assert_eq!(latency_text(None), ("—".to_owned(), None));
        let (total, parts) = latency_text(Some(LatencyParts {
            ring: 9.3,
            lead: 0.0,
            output: 36.0,
        }));
        assert_eq!(total, "45.3 ms");
        let parts = parts.unwrap();
        assert!(
            parts.contains("9.2 ms") || parts.contains("9.3 ms"),
            "{parts}"
        );
        assert!(parts.contains("Early start 0.0 ms"), "{parts}");
        assert!(parts.contains("Output device 36.0 ms"), "{parts}");
    }

    #[test]
    fn every_route_has_a_label() {
        let labels: std::collections::BTreeSet<_> = Route::ALL.map(route_label).into();
        assert_eq!(labels.len(), Route::ALL.len());
    }
}

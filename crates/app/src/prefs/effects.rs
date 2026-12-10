use crate::toolkit::Space;
use eframe::egui::{self, Ui};
use fades_engine::FxRouting;

use super::Settings;
use super::search;
use crate::i18n::tr;
use crate::select::select;

pub(super) fn unit_grid(ui: &mut Ui, id: &str, units: usize, mut cell: impl FnMut(&mut Ui, usize)) {
    egui::Grid::new(id)
        .num_columns(4)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            for row in [[0, 1], [2, 3]] {
                for u in row {
                    ui.label(format!("FX{}", u + 1));
                    ui.add_enabled_ui(u < units, |ui| cell(ui, u));
                }
                ui.end_row();
            }
        });
}

pub(super) fn routing_name(r: FxRouting) -> &'static str {
    match r {
        FxRouting::Send => "Send",
        FxRouting::Insert => "Insert",
        FxRouting::PostFader => "Post Fader",
    }
}

pub(super) fn routing_help(r: FxRouting) -> &'static str {
    match r {
        FxRouting::Send => {
            "One effect fed by the assigned decks after their faders; D/W becomes the return level"
        }
        FxRouting::Insert => "On each assigned deck, before its channel strip",
        FxRouting::PostFader => {
            "On each assigned deck, after its fader: tails ring on when the fader closes"
        }
    }
}

pub(super) fn effects(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "FX unit routing");
    unit_grid(ui, "fx-routing", s.fx_units, |ui, u| {
        select(("fx-routing", u), routing_name(s.fx_routing[u]))
            .width(110.0)
            .show(ui, |ui| {
                for r in [FxRouting::Send, FxRouting::Insert, FxRouting::PostFader] {
                    ui.selectable_value(&mut s.fx_routing[u], r, routing_name(r))
                        .on_hover_text(routing_help(r));
                }
            });
    });
    // 2 or 4 FX units: in the FX row's and the mixer's right-click
    // panels.
    search::check(
        ui,
        &mut s.fx_restore_params,
        "Restore parameters when switching FX",
    )
    .on_hover_text(tr(
        "Selecting an effect again brings back the settings it last had",
    ));
}

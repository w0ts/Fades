//! The second step: the models to download, all ticked, and one button.

use eframe::egui::Ui;

use super::Action;
use super::view::{Primary, Show};
use crate::device_test::performance::flow::{Fetch, Flow, Model, ModelRow};
use crate::i18n::tr;
use crate::toolkit::ink::{Ink, label};
use crate::toolkit::option::{Choice, Mark};
use crate::toolkit::{Space, text};

pub(super) fn question() -> (&'static str, String) {
    let about = tr(
        "With these, Fades separates stems, finds beats and hears which tracks sound \
         alike, on your own device. Untick what you do not want; you can still get it later.",
    );
    (tr("Download the models"), about.to_owned())
}

pub(super) fn show(ui: &mut Ui, show: &Show<'_>) -> Option<Action> {
    let rows = rows(show);
    let mut pressed = None;
    for row in rows {
        pressed = pressed.or(model(ui, row, show.control));
        ui.add_space(Space::L);
    }
    if rows.iter().any(|r| r.fetch == Fetch::Failed) {
        label(
            ui,
            tr("Some did not arrive. Check the network and try again, or go on."),
            Ink::Danger,
        );
    } else if arriving(rows) {
        text::note(ui, tr("You can go on while they arrive."));
    } else if wanted_mb(rows) > 0 {
        let text = tr("{n} MB in all, checked after the download.");
        text::note(ui, text.replace("{n}", &wanted_mb(rows).to_string()));
    }
    pressed
}

/// Download while something ticked is missing, else on to the next step.
pub(super) fn primary(show: &Show<'_>) -> Primary {
    if show.flow.is_some_and(Flow::can_download) {
        Primary::new("Download", Action::Download)
    } else {
        Primary::new("Continue", Action::Continue)
    }
}

fn rows<'a>(show: &Show<'a>) -> &'a [ModelRow] {
    show.flow.map_or(&[], |f| f.models())
}

pub(super) fn arriving(rows: &[ModelRow]) -> bool {
    rows.iter()
        .any(|r| matches!(r.fetch, Fetch::Queued | Fetch::Downloading(_)))
}

/// What the Download button would fetch.
fn wanted_mb(rows: &[ModelRow]) -> u32 {
    rows.iter()
        .filter(|r| matches!(r.fetch, Fetch::Missing | Fetch::Failed))
        .filter_map(|r| r.size_mb)
        .sum()
}

fn name(model: Model) -> &'static str {
    match model {
        Model::StemFast => "Stems, fast",
        Model::StemBest => "Stems, best",
        Model::CoreMl => "Stems, for Apple chips",
        Model::Beat => "Beats",
        Model::Sound => "Similarity",
    }
}

fn about(model: Model) -> &'static str {
    match model {
        Model::StemFast => "Splits a track into drums, bass, vocals and the rest.",
        Model::StemBest => "The same in better quality. Takes longer.",
        Model::CoreMl => "The fast model, built for Apple chips.",
        Model::Beat => "Finds the beats and the first beat of a bar.",
        Model::Sound => "Lets Next suggest tracks that sound like the one playing.",
    }
}

fn model(ui: &mut Ui, row: &ModelRow, height: f32) -> Option<Action> {
    let size = row.size_mb.map_or_default(|mb| format!("{mb} MB"));
    let (mark, side) = match row.fetch {
        Fetch::Installed => (Mark::Done, tr("On this device").to_owned()),
        Fetch::Queued => (Mark::Tick, tr("Waiting").to_owned()),
        Fetch::Downloading(part) => (Mark::Tick, format!("{:.0} %", part * 100.0)),
        Fetch::Failed => (Mark::Tick, tr("Failed").to_owned()),
        Fetch::Missing | Fetch::Skipped => (Mark::Tick, size),
        Fetch::Unavailable => (Mark::Tick, tr("Not available").to_owned()),
    };
    let on = !matches!(row.fetch, Fetch::Skipped | Fetch::Unavailable);
    let progress = match row.fetch {
        Fetch::Downloading(part) => Some(part),
        _ => None,
    };
    let response = ui
        .add_enabled_ui(row.fetch != Fetch::Unavailable, |ui| {
            Choice::new(mark, on, tr(name(row.model)))
                .note(tr(about(row.model)))
                .side(&side)
                .progress(progress)
                .min_height(height)
                .show(ui)
        })
        .inner;
    (mark == Mark::Tick && response.clicked()).then_some(Action::Want(row.model, !on))
}

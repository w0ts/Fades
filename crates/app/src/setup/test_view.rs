//! The third step: the performance test, its rows as the Performance page
//! draws them.

use eframe::egui::Ui;

use super::Action;
use super::models_view::arriving;
use super::storage_view::device;
use super::view::{Primary, Show, Test};
use crate::device_test::performance::flow::{Flow, Stage};
use crate::device_test::performance::ui as rows;
use crate::i18n::tr;
use crate::theme;
use crate::toolkit::ink::{Ink, label};
use crate::toolkit::{Space, text};

pub(super) fn question(show: &Show<'_>) -> (&'static str, String) {
    let about = tr(
        "Fades plays on every deck, without a sound, to find out how many decks and \
         live stems {device} can take. Leave it alone meanwhile.",
    );
    let about = about.replace("{device}", tr(device(show)));
    (tr("Test the performance"), about)
}

pub(super) fn show(ui: &mut Ui, show: &Show<'_>) {
    if stage(show) == Stage::Idle {
        before(ui, show);
    } else {
        if stage(show) == Stage::Finished {
            after(ui, &show.test);
        }
        if let Some(flow) = show.flow {
            theme::card(&theme::get(ui.ctx())).show(ui, |ui| {
                ui.set_width(ui.available_width());
                rows::test(ui, flow);
            });
        }
    }
}

pub(super) fn stage(show: &Show<'_>) -> Stage {
    show.flow.map_or(Stage::Idle, Flow::stage)
}

pub(super) fn running(show: &Show<'_>) -> bool {
    stage(show) == Stage::Running
}

fn waits_for_models(show: &Show<'_>) -> bool {
    show.flow.is_some_and(|f| arriving(f.models()))
}

pub(super) fn primary(show: &Show<'_>) -> Primary {
    match stage(show) {
        Stage::Running => Primary::new("Stop", Action::Cancel),
        Stage::Finished if show.test.stopped.is_none() => {
            Primary::new("Continue", Action::Continue)
        }
        Stage::Idle | Stage::Finished => Primary::new("Test", Action::Test)
            .enabled(show.test.refusal.is_none() && !waits_for_models(show)),
    }
}

/// Before the test: how long it takes, or why it cannot start.
fn before(ui: &mut Ui, show: &Show<'_>) {
    if waits_for_models(show) {
        ui.label(tr(
            "The models are still arriving. The test can start after that.",
        ));
    } else if let Some(why) = &show.test.refusal {
        label(
            ui,
            format!("{}: {why}", tr("It cannot start now")),
            Ink::Danger,
        );
        text::note(
            ui,
            tr("Skip it for now: it is in Preferences \u{203a} Performance."),
        );
    } else {
        ui.label(format!("{}.", rows::promise(show.test.secs)));
    }
    if let Some((decks, stems)) = show.test.result {
        ui.add_space(Space::L);
        text::note(
            ui,
            format!("{}: {}", tr("Last result"), result_text(decks, stems)),
        );
    }
}

/// After it: what it came to, or what stopped it.
fn after(ui: &mut Ui, test: &Test) {
    if let Some(why) = test.stopped {
        label(ui, tr(why), Ink::Danger);
        ui.add_space(Space::L);
    } else if let Some((decks, stems)) = test.result {
        label(ui, result_text(decks, stems), Ink::Good);
        ui.add_space(Space::L);
    }
}

/// "4 decks, live stems on 2".
pub(super) fn result_text(decks: u8, stems: u8) -> String {
    let decks = format!("{decks} {}", tr("decks"));
    if stems == 0 {
        format!("{decks}, {}", tr("no live stems"))
    } else {
        format!("{decks}, {} {stems}", tr("live stems on"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_is_one_short_line() {
        assert_eq!(result_text(4, 2), "4 decks, live stems on 2");
        assert_eq!(result_text(2, 0), "2 decks, no live stems");
    }
}

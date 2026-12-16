//! The last page: one line for each step, and the way into Fades.

use eframe::egui::Ui;

use super::storage_view::{counted, folder_text};
use super::test_view::result_text;
use super::view::Show;
use super::{Answer, Step, models_view};
use crate::device_test::performance::flow::Fetch;
use crate::i18n::tr;
use crate::toolkit::Space;
use crate::toolkit::option::{Choice, Mark};

pub(super) fn question() -> (&'static str, String) {
    let about =
        tr("Change any of this later: Preferences \u{203a} General \u{203a} Run setup again.");
    (tr("Ready"), about.to_owned())
}

pub(super) fn show(ui: &mut Ui, show: &Show<'_>) {
    for (step, answer) in show.open.answers() {
        let done = answer == Answer::Done;
        let line = if done {
            outcome(show, step)
        } else {
            tr("Skipped").to_owned()
        };
        let mark = if done { Mark::Done } else { Mark::None };
        Choice::new(mark, done, tr(title(step)))
            .note(&line)
            .min_height(show.control)
            .show(ui);
        ui.add_space(Space::L);
    }
}

fn title(step: Step) -> &'static str {
    match step {
        Step::Root => "Music folder",
        Step::Models => "Models",
        Step::Test => "Performance",
    }
}

/// What came of a step that was answered.
fn outcome(show: &Show<'_>, step: Step) -> String {
    match step {
        Step::Root => {
            let root = &show.open.root;
            let folder = root.chosen().map_or_else(String::new, |f| {
                folder_text(show.env, show.phone, root.kind, f)
            });
            if root.can_move() && root.move_files {
                let files = root.checked().map_or(0, |c| c.plan.total().files);
                let moving = counted(files, "1 file moves there", "{n} files move there");
                let undo = tr("You can undo it for a week.");
                format!("{folder}. {moving}. {undo}")
            } else {
                folder
            }
        }
        Step::Models => {
            let rows = show.flow.map_or(&[][..], |f| f.models());
            if models_view::arriving(rows) {
                return tr("Downloading. You can start playing.").to_owned();
            }
            let there = rows.iter().filter(|r| r.fetch == Fetch::Installed).count();
            counted(there, "1 model on this device", "{n} models on this device")
        }
        Step::Test => show
            .test
            .result
            .map_or_else(|| tr("Tested").to_owned(), |(d, s)| result_text(d, s)),
    }
}

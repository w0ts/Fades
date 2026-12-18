//! The add-ons in files of their own: a switch each, and a button that adds one.

use eframe::egui::Ui;

use crate::addon::files::{self, AddonFile, Answer};
use crate::i18n::tr;
use crate::prefs::{Global, search};
use crate::toolkit::{Button, text};

/// A file, as the list shows it.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub(crate) file: AddonFile,
    /// Made for this build of the app.
    pub(crate) fits: bool,
}

pub(super) fn rows(ui: &mut Ui, answers: &mut Vec<Answer>, listed: &[Listed]) -> Option<Global> {
    let mut action = None;
    search::heading(ui, "Add-ons");
    for (place, Listed { file, fits }) in listed.iter().enumerate() {
        let name = format!("{} {}", file.mark.name, file.mark.version);
        if !fits {
            search::title(ui, &name);
            text::hint(
                ui,
                tr("Made for another version of Fades: it does not open."),
            );
            continue;
        }
        let mut on = answers.iter().any(|a| a.sha256 == file.sha256 && a.open);
        if search::check(ui, &mut on, &name)
            .on_hover_text(tr("Switched off, it stays until Fades quits"))
            .changed()
        {
            if on {
                action = Some(Global::AskAddon(place));
            } else {
                *answers = files::answered(answers, &file.sha256, false);
            }
        }
    }
    if ui
        .add(Button::new(tr("Add an Add-on…")))
        .on_hover_text(tr("Adds an add-on from its file"))
        .clicked()
    {
        action = Some(Global::AddAddon);
    }
    action
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::*;
    use crate::addon::mark::Mark;
    use crate::prefs::search::Search;

    fn listed(name: &str, fits: bool) -> Listed {
        Listed {
            file: AddonFile {
                path: name.into(),
                mark: Mark {
                    name: name.into(),
                    version: "1.0.0".into(),
                    build: "build".into(),
                    origin: None,
                },
                sha256: name.into(),
            },
            fits,
        }
    }

    /// The titles of the rows and what a click at `click` asks for.
    fn drawn(
        answers: &mut Vec<Answer>,
        listed: &[Listed],
        click: egui::Pos2,
    ) -> (Vec<String>, Option<Global>) {
        let ctx = egui::Context::default();
        let button = |pressed| egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (mut titles, mut action) = (Vec::new(), None);
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(click)],
            vec![button(true)],
            vec![button(false)],
        ] {
            let input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                titles = Search::collect(ui, |ui| action = rows(ui, answers, listed).or(action));
            });
            output.textures_delta.clear();
        }
        (titles, action)
    }

    /// What the clicks down the column of switches ask for.
    fn clicks(answers: &mut Vec<Answer>, listed: &[Listed]) -> Vec<Global> {
        (0u8..30)
            .filter_map(|row| {
                let at = egui::pos2(16.0, 4.0 * f32::from(row));
                drawn(answers, listed, at).1
            })
            .collect()
    }

    #[test]
    fn switching_an_addon_on_asks_and_off_is_kept_at_once() {
        let files = [listed("Other", false), listed("Trial", true)];
        let mut answers = Vec::new();
        let (titles, _) = drawn(&mut answers, &files, egui::Pos2::ZERO);
        assert_eq!(titles, ["Add-ons", "Other 1.0.0", "Trial 1.0.0"]);

        assert!(clicks(&mut answers, &files).contains(&Global::AskAddon(1)));
        assert_eq!(answers, [], "nothing is a yes before the question");

        answers = files::answered(&[], "Trial", true);
        clicks(&mut answers, &files);
        assert_eq!(answers, files::answered(&[], "Trial", false));
    }
}

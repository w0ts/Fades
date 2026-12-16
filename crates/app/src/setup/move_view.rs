//! The page of the move: what it waits for, how far it is, and what came
//! of it. It takes the place of the decks while files move.

use std::path::PathBuf;

use eframe::egui::{Align, Layout, ScrollArea, Ui, vec2};

use super::storage_view::counted;
use super::view::{button, column};
use crate::i18n::tr;
use crate::storage::move_run::Finished;
use crate::storage::mover::{At, Halt, Way};
use crate::toolkit::ink::{Ink, label, rich};
use crate::toolkit::{Role, Space, Type, page, text};
use crate::wifi_sync::rules::group_digits;

/// The files that stayed shown one by one, at most.
const LISTED: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Stop,
    Undo,
    Rest,
    Close,
}

/// What came of a run, as it is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub way: Way,
    pub moved: usize,
    /// On a deck: they go at the next start.
    pub loaded: usize,
    /// The files that are where they were, and why.
    pub stay: Vec<(PathBuf, String)>,
    /// Why it ended early.
    pub halted: Option<Halt>,
    /// It did not run at all.
    pub error: Option<String>,
    /// There is a rest that can go on.
    pub rest: bool,
}

impl Report {
    pub fn nothing(way: Way) -> Self {
        Self {
            way,
            moved: 0,
            loaded: 0,
            stay: Vec::new(),
            halted: None,
            error: None,
            rest: false,
        }
    }

    pub fn failed(way: Way, error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::nothing(way)
        }
    }

    pub fn of(way: Way, finished: Finished, rest: bool) -> Self {
        let end = finished.end;
        let other = tr("It would be in another collection there.").to_owned();
        let apart = finished.stay.into_iter().map(|f| (f, other.clone()));
        Self {
            moved: end.moved,
            loaded: end.loaded,
            stay: end.failed.into_iter().chain(apart).collect(),
            halted: end.halted,
            rest,
            ..Self::nothing(way)
        }
    }
}

pub(crate) enum Page {
    /// For these to end.
    Waits(Vec<&'static str>),
    Preparing,
    Running {
        way: Way,
        at: At,
        stopping: bool,
    },
    Over {
        report: Report,
        undo: bool,
    },
}

/// Draws the page over the room `ui` has. Gives what was pressed.
pub(crate) fn show(ui: &mut Ui, page: &Page, control: f32, phone: bool) -> Option<Action> {
    column(ui, phone, |ui, size, _| {
        let (title, about) = head(page);
        ui.label(rich(title, Ink::Text).size(Type::DISPLAY));
        ui.add_space(Space::S);
        ui.label(rich(about, Ink::Dim));
        ui.add_space(Space::XXL);
        let room = vec2(
            size.x,
            (ui.available_height() - control - Space::XL).max(0.0),
        );
        ui.allocate_ui_with_layout(room, Layout::top_down(Align::Min), |ui| {
            ui.set_min_size(room);
            body(ui, page);
        });
        let mut pressed = None;
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let row = vec2(size.x, control);
            ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                for (words, role, enabled, action) in buttons(page) {
                    if button(ui, words, role, enabled, control).clicked() {
                        pressed = Some(action);
                    }
                }
            });
        });
        pressed
    })
}

fn head(page: &Page) -> (&'static str, String) {
    match page {
        Page::Waits(_) => (tr("Your files move soon"), tr("Waiting for:").to_owned()),
        Page::Preparing => (
            tr("Getting ready"),
            tr("Your library is copied first.").to_owned(),
        ),
        Page::Running { way, .. } => (
            match way {
                Way::There => tr("Moving your files"),
                Way::Back => tr("Putting your files back"),
            },
            tr("Sharing and sync pause until it is done.").to_owned(),
        ),
        Page::Over { report, .. } => outcome(report),
    }
}

fn outcome(report: &Report) -> (&'static str, String) {
    if let Some(error) = &report.error {
        return (tr("Nothing moved"), error.clone());
    }
    let files = match report.way {
        Way::There => counted(report.moved, "1 file moved.", "{n} files moved."),
        Way::Back => counted(report.moved, "1 file is back.", "{n} files are back."),
    };
    let title = match (&report.halted, report.way) {
        (Some(_), _) => tr("Stopped"),
        (None, Way::There) => tr("Your files are in the music folder"),
        (None, Way::Back) => tr("Your files are back"),
    };
    let why = match &report.halted {
        None | Some(Halt::Asked) => None,
        Some(Halt::Away(folder)) => Some(crate::storage::folders::away_text(folder)),
        Some(Halt::Full) => Some(tr("The drive is full.").to_owned()),
        Some(Halt::Log(e)) => Some(e.clone()),
    };
    (
        title,
        [Some(files), why]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn body(ui: &mut Ui, page: &Page) {
    match page {
        Page::Waits(busy) => {
            for task in busy {
                ui.label(tr(task));
            }
        }
        Page::Preparing => page::progress(ui, None),
        Page::Running { at, stopping, .. } => {
            page::progress(ui, Some(page::part(at.done, at.total)));
            ui.add_space(Space::S);
            let of = tr("{done} of {total}")
                .replace("{done}", &group_digits(at.done))
                .replace("{total}", &group_digits(at.total));
            ui.label(of);
            let line = if *stopping {
                tr("Stopping\u{2026}")
            } else {
                &at.name
            };
            text::note(ui, line);
        }
        Page::Over { report, .. } => stayed(ui, report),
    }
}

fn stayed(ui: &mut Ui, report: &Report) {
    if report.loaded > 0 {
        ui.label(counted(
            report.loaded,
            "1 file is on a deck and moves at the next start.",
            "{n} files are on the decks and move at the next start.",
        ));
        ui.add_space(Space::L);
    }
    if report.stay.is_empty() {
        return;
    }
    let count = report.stay.len();
    let text = counted(
        count,
        "1 file stayed where it was:",
        "{n} files stayed where they were:",
    );
    label(ui, text, Ink::Text);
    ui.add_space(Space::S);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (file, why) in report.stay.iter().take(LISTED) {
            ui.label(file.display().to_string());
            text::note(ui, why);
            ui.add_space(Space::S);
        }
        if count > LISTED {
            text::note(ui, tr("The log has the rest."));
        }
    });
}

/// The buttons from the right.
fn buttons(page: &Page) -> Vec<(&'static str, Role, bool, Action)> {
    match page {
        Page::Waits(_) => vec![("Not now", Role::Plain, true, Action::Stop)],
        Page::Preparing => Vec::new(),
        Page::Running { stopping, .. } => vec![("Stop", Role::Plain, !stopping, Action::Stop)],
        Page::Over { report, undo } => {
            let mut out = vec![("Open Fades", Role::Primary, true, Action::Close)];
            if report.rest && report.way == Way::There {
                out.push(("Move the rest", Role::Plain, true, Action::Rest));
            }
            if *undo && report.moved > 0 && (report.way == Way::There || report.rest) {
                out.push(("Undo the move", Role::Plain, true, Action::Undo));
            }
            out
        }
    }
}

//! The first step: where Fades keeps its files, and whether the ones it
//! has now move there.

use std::path::Path;

use eframe::egui::Ui;

use super::view::{Primary, Show, button};
use super::{Action, Env};
use crate::i18n::tr;
use crate::storage::move_check::Checked;
use crate::storage::move_plan::{Group, Plan};
use crate::storage::root::RootKind;
use crate::toolkit::ink::{Ink, label};
use crate::toolkit::option::{Choice, Mark};
use crate::toolkit::{Role, Space, text};
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

/// `stay`: nothing there is now is offered to move.
pub(super) fn question(stay: bool) -> (&'static str, String) {
    let about = if stay {
        tr(
            "New recordings, sets, samples, stems and music you receive go in one folder. \
             Everything you have now stays where it is.",
        )
    } else {
        tr(
            "Recordings, sets, samples, stems and music you receive go in one folder. \
             Folders you add yourself stay where they are.",
        )
    };
    (tr("Where does Fades keep your music?"), about.to_owned())
}

pub(super) fn show(ui: &mut Ui, show: &Show<'_>) -> Option<Action> {
    let mut pressed = None;
    for kind in kinds(show.env.ios) {
        pressed = pressed.or(place(ui, show, *kind));
        ui.add_space(Space::L);
    }
    pressed.or(existing(ui, show))
}

pub(super) fn primary(show: &Show<'_>) -> Primary {
    let root = &show.open.root;
    Primary::new("Continue", Action::Continue).enabled(root.chosen().is_some() && !root.looking())
}

/// The places to choose from.
fn kinds(ios: bool) -> &'static [RootKind] {
    if ios {
        &[RootKind::InFades, RootKind::DeviceMusic, RootKind::Custom]
    } else {
        &[RootKind::InFades, RootKind::Custom]
    }
}

/// What the device is called in a sentence.
pub(super) fn device(show: &Show<'_>) -> &'static str {
    match (show.env.ios, show.phone) {
        (false, _) => "this computer",
        (true, true) => "this iPhone",
        (true, false) => "this iPad",
    }
}

/// The name the Files app gives the device's own storage.
fn on_my(phone: bool) -> &'static str {
    if phone { "On My iPhone" } else { "On My iPad" }
}

/// A folder as a person knows it: without the home folder, and by its name
/// alone where paths are never shown.
pub(super) fn folder_text(env: &Env, phone: bool, kind: RootKind, folder: &Path) -> String {
    if env.ios {
        return match kind {
            RootKind::InFades => format!("{} \u{203a} Fades", on_my(phone)),
            RootKind::DeviceMusic | RootKind::Custom => folder.file_name().map_or_else(
                || folder.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
        };
    }
    folder.strip_prefix(&env.home).map_or_else(
        |_| folder.display().to_string(),
        |inside| Path::new("~").join(inside).display().to_string(),
    )
}

fn title(show: &Show<'_>, kind: RootKind) -> &'static str {
    match (kind, show.env.ios, show.phone) {
        (RootKind::InFades, true, _) => "In Fades",
        (RootKind::InFades, false, _) => "Music folder",
        (RootKind::DeviceMusic, _, true) => "Music on my iPhone",
        (RootKind::DeviceMusic, _, false) => "Music on my iPad",
        (RootKind::Custom, ..) => "Other folder",
    }
}

/// What the line under a place says: its folder, else what it is.
fn about(show: &Show<'_>, kind: RootKind) -> String {
    let folder = show
        .open
        .root
        .folder(kind)
        .map(|f| folder_text(show.env, show.phone, kind, f));
    match (kind, folder) {
        (RootKind::InFades, Some(folder)) if show.env.ios => {
            format!("{folder}. {}", tr("Deleted together with the app."))
        }
        (_, Some(folder)) => folder,
        (RootKind::DeviceMusic, None) => tr("Stays when the app is deleted.").to_owned(),
        (_, None) if show.env.ios => tr("Any folder in Files, or on a drive.").to_owned(),
        (_, None) => tr("Any folder, also on another drive.").to_owned(),
    }
}

/// One place; the chosen one says the room there, and has the button that
/// picks its folder.
fn place(ui: &mut Ui, show: &Show<'_>, kind: RootKind) -> Option<Action> {
    let root = &show.open.root;
    let on = root.kind == kind;
    let free = root
        .checked()
        .filter(|_| on)
        .and_then(|c| c.free)
        .map(|bytes| format!("{} {}", size_text(bytes), tr("free")));
    let chosen = Choice::new(Mark::Dot, on, tr(title(show, kind)))
        .note(&about(show, kind))
        .side(free.as_deref().unwrap_or_default())
        .min_height(show.control)
        .show(ui)
        .clicked();
    let mut pressed = chosen.then_some(Action::Choose(kind));
    if on && kind != RootKind::InFades {
        ui.add_space(Space::L);
        if kind == RootKind::DeviceMusic && root.chosen().is_none() {
            text::note(ui, how_to_pick(show.phone));
            ui.add_space(Space::L);
        }
        let name = if root.chosen().is_some() {
            "Choose another\u{2026}"
        } else {
            "Choose folder\u{2026}"
        };
        if button(ui, name, Role::Plain, true, show.control).clicked() {
            pressed = Some(Action::Pick(kind));
        }
    }
    pressed
}

fn how_to_pick(phone: bool) -> String {
    tr("In Files, tap {place}, then Music (or New Folder \u{203a} Music), then Open.")
        .replace("{place}", on_my(phone))
}

/// What Fades has now, and whether it moves. Nothing for a new user.
fn existing(ui: &mut Ui, show: &Show<'_>) -> Option<Action> {
    let root = &show.open.root;
    if root.looking() {
        ui.add_space(Space::L);
        text::note(ui, tr("Looking at the files Fades has now\u{2026}"));
        return None;
    }
    let checked = root.checked()?;
    if checked.plan.total().files == 0 {
        return None;
    }
    ui.add_space(Space::L);
    text::section_title(ui, tr("Files Fades has now"));
    ui.add_space(Space::S);
    ui.label(summary(&checked.plan));
    ui.add_space(Space::L);
    let note = tr(
        "Your library follows. A backup is made first, and every copy is checked before the \
         old file goes.",
    );
    let on = root.move_files && root.can_move();
    let response = ui
        .add_enabled_ui(root.can_move(), |ui| {
            Choice::new(Mark::Tick, on, tr("Move them here"))
                .note(note)
                .min_height(show.control)
                .show(ui)
        })
        .inner;
    ui.add_space(Space::L);
    if let Some(short) = checked.plan.short_of(checked.free) {
        let text = tr("Not enough room there: {size} more is needed.");
        label(ui, text.replace("{size}", &size_text(short)), Ink::Danger);
    }
    for line in exceptions(checked) {
        text::note(ui, line);
    }
    response.clicked().then_some(Action::MoveFiles(!on))
}

/// "1,204 files, 38 GB: 900 music, 36 recordings".
fn summary(plan: &Plan) -> String {
    let total = plan.total();
    let parts: Vec<String> = plan
        .groups()
        .into_iter()
        .map(|(group, count)| format!("{} {}", group_digits(count.files), tr(group_name(group))))
        .collect();
    format!(
        "{}, {}: {}",
        counted(total.files, "1 file", "{n} files"),
        size_text(total.bytes),
        parts.join(", ")
    )
}

fn group_name(group: Group) -> &'static str {
    match group {
        Group::Music => "music",
        Group::Received => "received",
        Group::Imported => "imported",
        Group::Recordings => "recordings",
        Group::Sets => "sets",
        Group::Samples => "samples",
        Group::Stems => "stems",
    }
}

/// `one`, or `many` with the number in it (translated here).
pub(super) fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        tr(one).to_owned()
    } else {
        tr(many).replace("{n}", &group_digits(n))
    }
}

/// What does not move as it is, a line each.
fn exceptions(checked: &Checked) -> Vec<String> {
    let plan = &checked.plan;
    let lines = [
        (
            plan.stays.len(),
            "1 folder of your own stays where it is.",
            "{n} folders of your own stay where they are.",
        ),
        (
            plan.numbered,
            "1 file gets a number behind its name: the name is taken.",
            "{n} files get a number behind their name: the name is taken.",
        ),
        (
            plan.already.len(),
            "1 file is there already and is not copied again.",
            "{n} files are there already and are not copied again.",
        ),
        (
            plan.loaded.len(),
            "1 file is loaded on a deck and moves at the next start.",
            "{n} files are loaded on a deck and move at the next start.",
        ),
        (
            plan.missing.len(),
            "1 track was not found and stays as it is.",
            "{n} tracks were not found and stay as they are.",
        ),
    ];
    lines
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| counted(n, one, many))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::Setup;
    use std::path::PathBuf;

    #[test]
    fn folders_are_named_as_a_person_knows_them() {
        let mut env = Setup::default().env;
        env.home = PathBuf::from("/me");
        let text = |env: &Env, kind, path: &str| folder_text(env, true, kind, Path::new(path));
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            text(&env, RootKind::InFades, "/me/Music"),
            format!("~{sep}Music")
        );
        assert_eq!(text(&env, RootKind::Custom, "/usb/Fades"), "/usb/Fades");
        env.ios = true;
        assert_eq!(
            text(&env, RootKind::InFades, "/x/Documents"),
            "On My iPhone \u{203a} Fades"
        );
        assert_eq!(text(&env, RootKind::DeviceMusic, "/y/123/Music"), "Music");
    }

    #[test]
    fn what_stays_behind_is_said_in_the_right_number() {
        let plan = Plan {
            missing: vec![PathBuf::from("/a")],
            loaded: vec![PathBuf::from("/b"), PathBuf::from("/c")],
            ..Plan::default()
        };
        assert_eq!(
            exceptions(&Checked { plan, free: None }),
            [
                "2 files are loaded on a deck and move at the next start.",
                "1 track was not found and stays as it is."
            ]
        );
    }
}

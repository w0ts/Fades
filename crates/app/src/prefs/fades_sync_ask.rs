//! Two own devices that each have a different list (or collection) of the
//! same name, one of them ticked: both devices ask what to do, in a dialog
//! and on the device's card. The first answer counts for both; Later leaves
//! the question on the card. The rules are `fades_syncdata::pair`.

use eframe::egui::{self, Ui};
use fades_syncdata::pair::{Answer, Conflict, ConflictKind};

use super::Settings;
use super::fades_sync_devices::{OVER, text_button};
use crate::i18n::tr;
use crate::sync_host::Handle;
use crate::sync_host::device_shares::short_name;
use crate::toolkit::popup::{self, Popup};
use crate::toolkit::text;

/// A name being typed for the one here, instead of merging.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Renaming {
    /// The device and the item of the conflict.
    device: String,
    item: String,
    name: String,
    error: String,
}

/// "Merge into one list" or "... collection".
fn merge_words(c: &Conflict) -> &'static str {
    match c.kind {
        ConflictKind::Collection => "Merge into one collection",
        ConflictKind::List => "Merge into one list",
    }
}

/// What is asked about `c`; `device`: the other one's name.
fn question(c: &Conflict, device: &str) -> String {
    let what = match c.kind {
        ConflictKind::Collection => tr("a collection"),
        ConflictKind::List => tr("a list"),
    };
    format!(
        "{} {device} {} {what} {} \"{}\". {}",
        tr("This device and"),
        tr("each have"),
        tr("called"),
        c.name,
        tr("Merge keeps every track of both.")
    )
}

/// The questions on the card of device `id`, each with its answers.
pub(super) fn rows(ui: &mut Ui, s: &mut Settings, handle: &Handle, id: &str, name: &str) {
    let conflicts = handle.borrow_mut().conflicts_with(&s.fades_sync, id);
    for c in &conflicts {
        super::wifi::problem(ui, &question(c, name));
        ui.horizontal_wrapped(|ui| {
            if text_button(ui, merge_words(c)).clicked() {
                merge(s, handle, id, c);
            }
            if text_button(ui, "Rename the one here…").clicked() {
                start_renaming(handle, id, c);
            }
        });
    }
}

fn start_renaming(handle: &Handle, id: &str, c: &Conflict) {
    handle.borrow_mut().scope.renaming = Some(Renaming {
        device: id.to_owned(),
        item: c.item.clone(),
        name: c.name.clone(),
        error: String::new(),
    });
}

fn answer(s: &mut Settings, handle: &Handle, id: &str, c: &Conflict, answer: Answer) {
    let own = handle.borrow().own_text();
    let now = crate::collections::now_ms();
    s.fades_sync = s
        .fades_sync
        .with_pair(id, |p| p.answered(c, answer, now, &own));
}

fn merge(s: &mut Settings, handle: &Handle, id: &str, c: &Conflict) {
    answer(s, handle, id, c, Answer::Merge);
}

/// Gives the one on this device the name `name`; why not, when it cannot.
fn rename(
    s: &mut Settings,
    handle: &Handle,
    id: &str,
    c: &Conflict,
    name: &str,
) -> Result<(), String> {
    if name.trim().to_lowercase() == c.name.trim().to_lowercase() {
        return Err(tr("Please enter another name.").to_owned());
    }
    match c.kind {
        ConflictKind::Collection => {
            let index = s
                .collections
                .index_of_id(&c.here)
                .ok_or_else(|| tr("The collection is not here any more.").to_owned())?;
            let next = s
                .collections
                .renamed(index, name)
                .map_err(|e| tr(e.text()).to_owned())?;
            s.fades_sync = s.fades_sync.with_collection_renamed(&c.name, name.trim());
            s.collections = next;
        }
        ConflictKind::List => handle.borrow_mut().rename_list(&c.here, name)?,
    }
    answer(s, handle, id, c, Answer::Rename);
    Ok(())
}

/// The dialog of the first question not put off, or of the name being
/// typed. Drawn wherever the app is.
pub(crate) fn dialog(ctx: &egui::Context, s: &mut Settings, handle: &Handle) {
    let typing = handle.borrow_mut().scope.renaming.take();
    if let Some(typing) = typing {
        name_dialog(ctx, s, handle, typing);
        return;
    }
    let Some((id, name, c)) = first_open(s, handle) else {
        return;
    };
    let answered = Popup::new("fades-sync-same-name", "Same name on both devices")
        .order(OVER)
        .extra("Rename the one here…")
        .cancel("Later")
        .primary(merge_words(&c))
        .show(ctx, |ui| popup::lead(ui, &question(&c, &name)))
        .answer;
    match answered {
        Some(popup::Answer::Primary) => merge(s, handle, &id, &c),
        Some(popup::Answer::Extra(_)) => start_renaming(handle, &id, &c),
        Some(popup::Answer::Cancel) => {
            let mut host = handle.borrow_mut();
            host.scope.later.insert((id, c.item));
        }
        None => {}
    }
}

/// The first conflict of any own device the person did not put off, with
/// the device's ID and short name.
fn first_open(s: &Settings, handle: &Handle) -> Option<(String, String, Conflict)> {
    let mut host = handle.borrow_mut();
    let devices = s
        .fades_sync
        .devices
        .iter()
        .filter(|d| s.fades_sync.takes_part(d));
    for d in devices {
        let open = host
            .conflicts_with(&s.fades_sync, &d.id)
            .into_iter()
            .find(|c| !host.scope.later.contains(&(d.id.clone(), c.item.clone())));
        if let Some(c) = open {
            let name = short_name(&host.name_of(&d.id, &d.name));
            return Some((d.id.clone(), name, c));
        }
    }
    None
}

fn name_dialog(ctx: &egui::Context, s: &mut Settings, handle: &Handle, mut typing: Renaming) {
    let found = handle
        .borrow_mut()
        .conflicts_with(&s.fades_sync, &typing.device)
        .into_iter()
        .find(|c| c.item == typing.item);
    // Answered on the other device meanwhile: nothing left to ask.
    let Some(c) = found else {
        return;
    };
    let answered = Popup::new("fades-sync-rename-here", "Rename the one here")
        .order(OVER)
        .cancel("Cancel")
        .primary("Rename")
        .error(typing.error.clone())
        .show(ctx, |ui| {
            popup::lead(ui, tr("A name for the one on this device:"));
            ui.add(egui::TextEdit::singleline(&mut typing.name).desired_width(f32::INFINITY))
                .request_focus();
            text::hint(ui, tr("The other device keeps its own."));
        })
        .answer;
    match answered {
        Some(popup::Answer::Cancel) => {
            let mut host = handle.borrow_mut();
            host.scope.later.insert((typing.device, typing.item));
        }
        Some(popup::Answer::Primary) => {
            let device = typing.device.clone();
            if let Err(error) = rename(s, handle, &device, &c, &typing.name) {
                typing.error = error;
                handle.borrow_mut().scope.renaming = Some(typing);
            }
        }
        Some(popup::Answer::Extra(_)) | None => {
            handle.borrow_mut().scope.renaming = Some(typing);
        }
    }
}

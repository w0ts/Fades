//! Most of a shared collection gone at once on this device: the person is
//! asked whether the tracks leave the other devices too, in a dialog and on
//! the cards of those devices. Until the answer nothing is removed anywhere;
//! Later leaves the question on the card. The rules are
//! `sync_host::removals`.

use eframe::egui::{self, Ui};
use fades_syncdata::leaving::Reply;

use super::Settings;
use super::fades_sync_devices::{OVER, text_button};
use crate::i18n::tr;
use crate::sync_host::device_shares::short_name;
use crate::sync_host::removals::Question;
use crate::sync_host::{Handle, SyncHost};
use crate::toolkit::popup::{self, Popup};

const REMOVE: &str = "Remove there too";
const KEEP: &str = "Keep them";

/// What is asked about `q`; `devices`: the other ones it is shared with.
fn question(q: &Question, devices: &str) -> String {
    format!(
        "{} {} {} {} \"{}\" {} {} {devices} {} {}",
        q.gone,
        tr("of"),
        q.of,
        tr("tracks of"),
        q.name,
        tr("are gone from this device."),
        tr("Remove them on"),
        tr("too? There the files go to the trash, unless something else there uses them."),
        tr("If kept, they come back here."),
    )
}

/// The names of the other devices the collection of `q` is shared with.
fn devices(s: &Settings, handle: &Handle, q: &Question) -> String {
    let host = handle.borrow();
    let ids = SyncHost::shared_with(&s.fades_sync, &q.id);
    let listed = s.fades_sync.devices.iter().filter(|d| ids.contains(&d.id));
    let names: Vec<String> = listed
        .map(|d| short_name(&host.name_of(&d.id, &d.name)))
        .collect();
    names.join(", ")
}

/// The questions on the card of device `id`, each with its answers.
pub(super) fn rows(ui: &mut Ui, s: &Settings, handle: &Handle, id: &str) {
    let Some(d) = s.fades_sync.devices.iter().find(|d| d.id == id) else {
        return;
    };
    let questions = handle.borrow_mut().removals_with(d, &s.collections);
    for q in &questions {
        super::wifi::problem(ui, &question(q, &devices(s, handle, q)));
        ui.horizontal_wrapped(|ui| {
            if text_button(ui, REMOVE).clicked() {
                handle.borrow_mut().reply_removal(q, Reply::Remove);
            }
            if text_button(ui, KEEP).clicked() {
                handle.borrow_mut().reply_removal(q, Reply::Keep);
            }
        });
    }
}

/// The first question of any own device not put off.
fn first_open(s: &Settings, handle: &Handle) -> Option<Question> {
    let mut host = handle.borrow_mut();
    let devices = s.fades_sync.devices.iter();
    devices
        .filter(|d| s.fades_sync.takes_part(d))
        .flat_map(|d| host.removals_with(d, &s.collections))
        .collect::<Vec<_>>()
        .into_iter()
        .find(|q| !host.scope.removals_later.contains(&(q.id.clone(), q.at)))
}

/// The dialog of the first question not put off. Drawn wherever the app is;
/// Enter does not answer it. Whether one is on show.
pub(super) fn dialog(ctx: &egui::Context, s: &Settings, handle: &Handle) -> bool {
    let Some(q) = first_open(s, handle) else {
        return false;
    };
    let text = question(&q, &devices(s, handle, &q));
    let answered = Popup::new("fades-sync-removal", "Remove on the other device too?")
        .order(OVER)
        .extra(KEEP)
        .cancel("Later")
        .danger(REMOVE)
        .enter(false)
        .show(ctx, |ui| popup::lead(ui, &text))
        .answer;
    let mut host = handle.borrow_mut();
    match answered {
        Some(popup::Answer::Primary) => host.reply_removal(&q, Reply::Remove),
        Some(popup::Answer::Extra(_)) => host.reply_removal(&q, Reply::Keep),
        Some(popup::Answer::Cancel) => {
            host.scope.removals_later.insert((q.id, q.at));
        }
        None => {}
    }
    true
}

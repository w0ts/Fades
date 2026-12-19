//! The sharing terms dialog: shown before a device becomes someone else's
//! here (added, accepted or made so), with what the person agrees to. I
//! agree goes on with what waited; Cancel leaves everything as it was. Only
//! a click agrees, never Enter. The rules and the words are
//! `sync_host::terms`.

use eframe::egui;

use super::Settings;
use super::fades_sync_devices::{self as devices, OVER};
use crate::i18n::tr;
use crate::sync_host::guests::Role;
use crate::sync_host::pending::Answer;
use crate::sync_host::terms::{self, Pairing};
use crate::sync_host::{Handle, SyncHost};
use crate::toolkit::popup::{self, Popup};

/// The dialog, while something waits for the terms. Whether it is on show.
pub(super) fn dialog(ctx: &egui::Context, s: &mut Settings, handle: &Handle) -> bool {
    let mut host = handle.borrow_mut();
    let Some(pairing) = host.scope.agreeing.clone() else {
        return false;
    };
    let answer = Popup::new("fades-sync-terms", terms::TITLE)
        .order(OVER)
        .cancel("Cancel")
        .primary(terms::AGREE)
        .enter(false)
        .show(ctx, |ui| popup::lead(ui, terms::TEXT))
        .answer;
    match answer {
        Some(popup::Answer::Primary) => {
            host.scope.agreeing = None;
            go_on(s, &mut host, pairing);
        }
        Some(popup::Answer::Cancel) => host.scope.agreeing = None,
        Some(popup::Answer::Extra(_)) | None => {}
    }
    true
}

/// What waited for the yes, done.
fn go_on(s: &mut Settings, host: &mut SyncHost, pairing: Pairing) {
    match pairing {
        Pairing::Typed => devices::add(s, host),
        Pairing::Nearby(device) => devices::add_nearby(s, host, &device),
        Pairing::Request(id) => {
            let accept = Answer::Accept(Role::Someone);
            if let Some(next) = host.answer_request(id, accept, &s.fades_sync) {
                s.fades_sync = next;
            }
        }
        Pairing::Matched { id, name } => {
            s.fades_sync = s.fades_sync.with_role_matched(&id);
            host.note(format!("{} {name}", tr("Made someone else's:")));
        }
        Pairing::Offer {
            id,
            list,
            since,
            collection,
        } => {
            let next = s.fades_sync.with_answer(&id, &list, since, true);
            s.fades_sync = next.with_guest_collection(&id, &collection);
            host.place_soon();
        }
    }
}

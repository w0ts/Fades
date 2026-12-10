//! The card of someone else's device: what is shared with it. The playlists
//! of this library show as a tree with a tick each (tick = share, untick =
//! stop sharing); a shared playlist is Read only (the other level, Read and
//! write, is not offered yet). The rules are `sync_host::guests` and the cut
//! `fades_syncdata::share_export`; this only draws them.

use std::time::Instant;

use eframe::egui::Ui;
use fades_syncdata::{ListKind, Parts};

use super::Settings;
use super::fades_sync_devices::text_button;
use crate::i18n::tr;
use crate::sync_host::scope_edit::{Row, ScopeEdit};
use crate::sync_host::{DeviceView, Handle};
use crate::toolkit::Space;
use crate::toolkit::text;
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

/// The card's body for a guest: what it is, what is shared, the tick list.
pub(super) fn section(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, name: &str) {
    let Some(guest) = &d.guest else {
        return;
    };
    let shares = &guest.shares;
    ui.add_space(Space::S);
    ui.label(egui_strong(&format!("{} {name}", tr("Shared with"))));
    text::note(
        ui,
        tr(
            "Someone else's device. It gets only the playlists ticked here, one way: nothing of your library, settings or other audio is sent to it.",
        ),
    );
    let mut takes = guest.takes_shares;
    if crate::widgets::check(ui, &mut takes, tr("Take the playlists it shares with me")).changed() {
        s.fades_sync = s.fades_sync.with_takes_shares(&d.id, takes);
    }
    text::note(
        ui,
        tr("Off to begin with: nothing is taken from someone else's device unless you tick this."),
    );
    let summary = handle.borrow_mut().own_lists(Instant::now()).cloned();
    let Some(summary) = summary else {
        text::note(ui, tr("Your playlists show here once the library is open."));
        return;
    };
    let picked = Parts {
        playlists: shares.iter().map(|x| x.list.clone()).collect(),
        ..Parts::default()
    };
    let edit = ScopeEdit::new(&summary, picked);
    let rows = edit.rows();
    if shares.is_empty() {
        text::note(ui, tr("Nothing is shared with this device yet."));
    } else {
        let (lists, tracks, bytes) = edit.totals();
        text::note(
            ui,
            format!(
                "{} {}, {} {} {}, {}",
                group_digits(lists),
                tr("lists"),
                tr("up to"),
                group_digits(tracks),
                tr("tracks"),
                size_text(bytes)
            ),
        );
    }
    if rows.is_empty() {
        text::note(ui, tr("There are no playlists in this library yet."));
    }
    for row in &rows {
        if let Some(next) = row_ui(ui, &edit, row, &d.id, &s.fades_sync) {
            s.fades_sync = next;
        }
    }
    gone(ui, s, d, &summary);
    text::note(
        ui,
        tr(
            "Read only: they can listen and use it, nothing they do comes back. Unticking stops sharing it; what they already received stays with them.",
        ),
    );
}

fn egui_strong(text: &str) -> eframe::egui::RichText {
    eframe::egui::RichText::new(text).strong()
}

/// One playlist: its tick, and what it brings. The settings after a tick
/// or an untick.
fn row_ui(
    ui: &mut Ui,
    edit: &ScopeEdit,
    row: &Row,
    id: &str,
    now: &crate::sync_host::SyncSettings,
) -> Option<crate::sync_host::SyncSettings> {
    let Row::List {
        key,
        name,
        kind,
        depth,
        tracks,
        bytes,
    } = row
    else {
        return None;
    };
    let mark = if *kind == ListKind::Folder {
        format!("  ({})", tr("folder"))
    } else {
        String::new()
    };
    let mut on = edit.is_picked(row);
    let was = on;
    ui.horizontal_wrapped(|ui| {
        let levels = u16::try_from((*depth).min(8)).unwrap_or(8);
        ui.add_space(Space::XXL * f32::from(levels));
        crate::widgets::check(ui, &mut on, format!("{name}{mark}"));
        text::note(
            ui,
            format!(
                "{} {}, {}",
                group_digits(*tracks),
                tr("tracks"),
                size_text(*bytes)
            ),
        );
        if on {
            text::note(ui, tr("Read only"));
        }
    });
    (on != was).then(|| {
        if on {
            now.with_share(id, key)
        } else {
            now.without_share(id, key)
        }
    })
}

/// Shared playlists that are no longer in the library: each can be unshared.
fn gone(ui: &mut Ui, s: &mut Settings, d: &DeviceView, summary: &fades_syncdata::Summary) {
    let Some(guest) = &d.guest else {
        return;
    };
    for share in guest
        .shares
        .iter()
        .filter(|x| !summary.lists.iter().any(|l| l.key == x.list))
    {
        ui.horizontal_wrapped(|ui| {
            text::note(
                ui,
                tr("A shared playlist that is no longer in this library"),
            );
            if text_button(ui, "Unshare").clicked() {
                s.fades_sync = s.fades_sync.without_share(&d.id, &share.list);
            }
        });
    }
}

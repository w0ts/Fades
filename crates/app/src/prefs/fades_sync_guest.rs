//! The card of someone else's device: what is shared with it. The playlists
//! of this library show as a tree with a tick each (tick = share, untick =
//! stop sharing), and each ticked one says what the other person may do:
//! Read only, or Read and write. The rules are `sync_host::guests`, the cut
//! `fades_syncdata::share_export` and what comes back
//! `fades_syncdata::share_intake`; this only draws them.

use std::time::Instant;

use eframe::egui::Ui;
use fades_syncdata::{ListKind, Parts};

use super::Settings;
use super::fades_sync_devices::text_button;
use crate::i18n::tr;
use crate::sync_host::guests::{Access, Share};
use crate::sync_host::scope_edit::{Row, ScopeEdit};
use crate::sync_host::{DeviceView, Handle};
use crate::toolkit::{Button, Space, text};
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

/// The card's body for a guest, in two parts: what this person shares (the
/// tick list) and what the other one shares, when it shares anything.
pub(super) fn section(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, name: &str) {
    let Some(guest) = &d.guest else {
        return;
    };
    ui.add_space(Space::S);
    super::fades_sync_share::heading(ui, name);
    you_share(ui, s, handle, d, &guest.shares);
    they_share(ui, s, d, name);
}

/// What the other one shares: each name, and for what was not accepted the
/// way to accept it.
fn they_share(ui: &mut Ui, s: &mut Settings, d: &DeviceView, name: &str) {
    if d.theirs.is_empty() {
        return;
    }
    ui.add_space(Space::M);
    ui.label(egui_strong(&format!("{name} {}", tr("shares"))));
    for t in &d.theirs {
        ui.horizontal_wrapped(|ui| {
            ui.label(&t.name);
            if t.accepted == Some(false) {
                text::note(ui, tr("Declined"));
            }
            if t.accepted != Some(true) && text_button(ui, "Accept").clicked() {
                s.fades_sync = s.fades_sync.with_answer(&d.id, &t.list, t.since, true);
            }
        });
    }
}

/// This person's playlists, each with its tick and its level.
fn you_share(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, shares: &[Share]) {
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
        text::note(ui, tr("None of your playlists is shared with this device."));
    } else {
        let (lists, tracks, bytes) = edit.totals();
        text::note(
            ui,
            format!(
                "{} {} · {} {} · {}",
                group_digits(lists),
                tr("lists"),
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
    text::note(ui, tr("Unticking keeps received audio on their device."));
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
    let ticked = now
        .guests
        .iter()
        .filter(|g| g.id == id)
        .flat_map(|g| &g.shares)
        .find(|s| s.list == *key)
        .map(|s| s.access);
    let mut level = None;
    ui.horizontal_wrapped(|ui| {
        let levels = u16::try_from((*depth).min(8)).unwrap_or(8);
        ui.add_space(Space::XXL * f32::from(levels));
        crate::widgets::check(ui, &mut on, format!("{name}{mark}"));
        text::note(
            ui,
            format!(
                "{} {} · {}",
                group_digits(*tracks),
                tr("tracks"),
                size_text(*bytes)
            ),
        );
        match ticked {
            // A smartlist fills itself: there is nothing to write.
            Some(_) if *kind == ListKind::Smart => {
                text::note(ui, tr("Read only"));
            }
            Some(access) => level = level_choice(ui, access),
            None => {}
        }
    });
    if on != was {
        return Some(if on {
            now.with_share(id, key)
        } else {
            now.without_share(id, key)
        });
    }
    level.map(|access| now.with_access(id, key, access))
}

/// The two levels; the one picked when it is not the one set.
fn level_choice(ui: &mut Ui, set: Access) -> Option<Access> {
    let mut picked = None;
    for (access, label) in [
        (Access::Read, "Read only"),
        (Access::ReadWrite, "Read and write"),
    ] {
        let on = set == access;
        let button = ui.add(Button::new(tr(label)).lit(on));
        button.widget_info(|| {
            eframe::egui::WidgetInfo::selected(eframe::egui::Role::RadioButton, true, on, tr(label))
        });
        if button.clicked() && !on {
            picked = Some(access);
        }
    }
    picked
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

//! What to sync, on the Fades Sync page: ONE list for this device, applied
//! to every other device (the receiver chooses what comes to it): the
//! identity in the tags, mappings, kits, preferences, and at the bottom
//! Music, a dropdown: None (to begin with) / All / Some. With Some the other
//! devices' playlists, folders and collections show inline, to tick. Nothing
//! syncs until the Sync checkbox is ticked; after that a
//! smaller choice asks Keep / Remove / Remove with audio first. The rules are
//! `sync_host::scope_edit`.

use crate::toolkit::Space;
use crate::toolkit::text;
use eframe::egui::{self, Ui};
use fades_syncdata::{ListKind, Parts};

use super::Settings;
use super::search;
use crate::i18n::tr;
use crate::modal::{self, Ask};
use crate::sync_host::Handle;
use crate::sync_host::scope_edit::{
    MusicKind, Row, ScopeEdit, ShrinkAnswer, applied, shrink_question,
};
use crate::sync_host::settings::Music;
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

pub(super) fn what(ui: &mut Ui, s: &mut Settings, handle: &Handle) {
    search::heading(ui, "What to sync");
    switches(ui, s);
    ui.add_space(Space::M);
    music(ui, s, handle);
}

fn switches(ui: &mut Ui, s: &mut Settings) {
    search::check_with(
        ui,
        &mut s.wifi_sync.burn_identity.0,
        "Write an identity into my tracks' tags",
        "identity id uid fingerprint hidden field tags id3 write files",
    );
    let f = &mut s.fades_sync;
    search::check_with(
        ui,
        &mut f.settings.mappings,
        "Controller mappings",
        "midi mapping",
    );
    // The drum machine is not on iOS, so its kits are not offered there.
    if !cfg!(target_os = "ios") {
        search::check_with(ui, &mut f.settings.kits, "Kits", "drum kits");
    }
    search::check_with(
        ui,
        &mut f.settings.prefs,
        "Preferences",
        "settings portable",
    );
}

/// The picks of Some as they stand: the choice being made's, the saved
/// choice's, or the list's.
fn picks_now(s: &Settings, handle: &Handle) -> Parts {
    let host = handle.borrow();
    match (&host.scope.draft, &s.fades_sync.music) {
        (Some(Music::Picked(p)), _) | (_, Some(Music::Picked(p))) => p.clone(),
        _ => host
            .scope
            .edit
            .as_ref()
            .map_or_else(Parts::default, |e| e.picked.clone()),
    }
}

/// The words of a Music choice.
fn kind_label(kind: MusicKind) -> &'static str {
    match kind {
        MusicKind::None => "None",
        MusicKind::All => "All",
        MusicKind::Some => "Some",
    }
}

/// The Music row: None / All / Some, and the list of items under it, always:
/// empty with None, all ticked with All, the picks with Some (a tick with
/// None makes it Some). The choice being made (`draft`) shows first: before
/// the first tick it is the whole choice; after it, Some applies with the
/// first tick of an item.
fn music(ui: &mut Ui, s: &mut Settings, handle: &Handle) {
    let chosen = s.fades_sync.chosen();
    let was = {
        let host = handle.borrow();
        host.scope
            .draft
            .as_ref()
            .or(s.fades_sync.music.as_ref())
            .map_or(MusicKind::None, MusicKind::of)
    };
    let mut kind = was;
    ui.horizontal(|ui| {
        search::title_with(
            ui,
            "Music",
            "audio files none all some playlists collections",
        );
        egui::ComboBox::from_id_salt("fades-sync-music")
            .selected_text(tr(kind_label(kind)))
            .show_ui(ui, |ui| {
                for value in [MusicKind::None, MusicKind::All, MusicKind::Some] {
                    ui.selectable_value(&mut kind, value, tr(kind_label(value)));
                }
            });
    });
    remove_row(ui, handle);
    if kind != was {
        let picks = picks_now(s, handle);
        if chosen && kind == MusicKind::Some {
            // Nothing changes before a tick: Some with nothing picked yet
            // would leave everything out.
            handle.borrow_mut().scope.draft = Some(kind.music(&picks));
        } else {
            set_music(s, handle, kind.music(&picks));
        }
    }
    if handle.borrow().scope.edit.is_none() {
        let picks = picks_now(s, handle);
        handle
            .borrow_mut()
            .open_list(&s.fades_sync, &s.collections, picks);
    }
    list(ui, s, handle, kind);
}

/// The button that deletes the tracks without a file on this device, and
/// how many the last press deleted.
fn remove_row(ui: &mut Ui, handle: &Handle) {
    ui.horizontal(|ui| {
        if ui
            .button(tr("Remove tracks without audio"))
            .on_hover_text(tr(
                "Deletes the tracks that have no audio file on this device. The other devices keep theirs.",
            ))
            .clicked()
        {
            handle.borrow_mut().remove_audioless_tracks();
        }
        if let Some(n) = handle.borrow().removed_audioless() {
            text::note(ui, format!("{} {}", group_digits(n), tr("removed")));
        }
    });
}

/// A new Music choice: before the first start it is only the choice being
/// made; after it, it applies at once, or asks first when it leaves
/// something out.
fn set_music(s: &mut Settings, handle: &Handle, music: Music) {
    let mut host = handle.borrow_mut();
    if !s.fades_sync.chosen() {
        host.scope.draft = Some(music);
        return;
    }
    if s.fades_sync.music.as_ref() == Some(&music) {
        host.scope.draft = None;
        return;
    }
    let change = host.plan_music(&s.fades_sync, music.clone());
    // While asked, the page shows the choice asked about.
    host.scope.draft = change.asks().then_some(music);
    if change.asks() {
        let ask = Ask::new("Fades Sync", shrink_question(&change))
            .cancel("Cancel")
            .button("Keep them", ShrinkAnswer::Keep)
            .danger("Remove them", ShrinkAnswer::Remove)
            .danger("Remove them and their audio", ShrinkAnswer::RemoveWithAudio)
            .order(super::fades_sync_devices::OVER);
        host.scope.change = Some(change);
        host.scope.ask = Some(ask);
    } else {
        s.fades_sync = applied(&s.fades_sync, &change, ShrinkAnswer::Keep);
    }
}

/// The list, inline: the other devices' collections and lists with the
/// totals and a checkbox each; or what it waits for. It follows the dropdown:
/// nothing ticked with None, everything with All (not to change).
fn list(ui: &mut Ui, s: &mut Settings, handle: &Handle, kind: MusicKind) {
    if let Some(note) = handle.borrow().list_note(&s.fades_sync) {
        text::note(ui, tr(&note));
    }
    let Some(mut edit) = handle.borrow_mut().scope.edit.take() else {
        return;
    };
    if kind == MusicKind::None && edit.picked != Parts::default() {
        edit.picked = Parts::default();
    }
    let before = edit.picked.clone();
    body(ui, &mut edit, kind == MusicKind::All);
    let picks = (edit.picked != before).then(|| edit.picked.clone());
    handle.borrow_mut().scope.edit = Some(edit);
    if let Some(picks) = picks {
        set_music(s, handle, Music::Picked(picks));
    }
}

fn body(ui: &mut Ui, edit: &mut ScopeEdit, all: bool) {
    if let Some(why) = &edit.waiting {
        ui.horizontal_wrapped(|ui| {
            // Turning only while a device really is about to share its list,
            // not while there is no device at all.
            if why.starts_with(tr("Waiting for")) {
                ui.spinner();
            }
            ui.label(why.as_str());
        });
        return;
    }
    let rows = edit.rows();
    if rows.is_empty() {
        text::note(
            ui,
            tr("No playlists or collections on your other devices yet."),
        );
        return;
    }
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
    let mut heading = None;
    for row in &rows {
        let now = matches!(row, Row::Collection { .. });
        if heading != Some(now) {
            heading = Some(now);
            crate::toolkit::text::caption(ui, tr(if now { "Collections" } else { "Playlists" }));
        }
        row_ui(ui, edit, row, all);
    }
}

fn row_ui(ui: &mut Ui, edit: &mut ScopeEdit, row: &Row, all: bool) {
    let (label, depth, tracks, bytes) = match row {
        Row::Collection {
            name,
            tracks,
            bytes,
        } => (name.clone(), 0, *tracks, *bytes),
        Row::List {
            name,
            kind,
            depth,
            tracks,
            bytes,
            ..
        } => {
            let mark = match kind {
                ListKind::Smart => format!("  ({})", tr("smart")),
                ListKind::Folder => format!("  ({})", tr("folder")),
                ListKind::Playlist => String::new(),
            };
            (format!("{name}{mark}"), *depth, *tracks, *bytes)
        }
    };
    ui.horizontal_wrapped(|ui| {
        let levels = u16::try_from(depth.min(8)).unwrap_or(8);
        ui.add_space(Space::XXL * f32::from(levels));
        let mut on = all || edit.is_picked(row);
        let changed = ui
            .add_enabled_ui(!all, |ui| {
                crate::widgets::check(ui, &mut on, label).changed()
            })
            .inner;
        if changed {
            edit.toggle(row);
        }
        text::note(
            ui,
            format!(
                "{} {}, {}",
                group_digits(tracks),
                tr("tracks"),
                size_text(bytes)
            ),
        );
        let held = edit.held_by(row);
        if !held.is_empty() {
            text::note(ui, held.join(", "));
        }
    });
}

/// The question when a smaller choice leaves something out, while it is
/// open. Drawn by the Fades Sync page while it shows, else by the app.
pub(crate) fn dialogs(ctx: &egui::Context, s: &mut Settings, handle: &Handle) {
    let mut host = handle.borrow_mut();
    if let Some((id, name, ask)) = host.scope.forget.take() {
        let mut slot = Some(ask);
        let answer = modal::show(ctx, &mut slot);
        match (slot, answer) {
            (Some(ask), _) => host.scope.forget = Some((id, name, ask)),
            (None, Some(())) => {
                s.fades_sync = s.fades_sync.without_device(&id);
                host.note(format!("{} {name}", tr("Removed")));
            }
            (None, None) => {}
        }
    }
    if host.scope.ask.is_none() {
        return;
    }
    let mut slot = host.scope.ask.take();
    let answer = modal::show(ctx, &mut slot);
    if slot.is_some() {
        host.scope.ask = slot;
        return;
    }
    let Some(change) = host.scope.change.take() else {
        return;
    };
    host.scope.draft = None;
    let Some(answer) = answer else {
        // Cancel: the choice stays as it was, and the list shows it again.
        match (&s.fades_sync.music, &mut host.scope.edit) {
            (Some(Music::Picked(p)), Some(edit)) => edit.picked = p.clone(),
            _ => host.scope.edit = None,
        }
        return;
    };
    if answer == ShrinkAnswer::RemoveWithAudio {
        for d in &change.devices {
            host.remove_audio(&d.device, &d.left.tracks);
        }
    }
    s.fades_sync = applied(&s.fades_sync, &change, answer);
    host.note(match answer {
        ShrinkAnswer::Keep => "Smaller choice: kept what came before",
        ShrinkAnswer::Remove => "Smaller choice: removed the lists left out",
        ShrinkAnswer::RemoveWithAudio => {
            "Smaller choice: removed the lists left out and their audio files"
        }
    });
}

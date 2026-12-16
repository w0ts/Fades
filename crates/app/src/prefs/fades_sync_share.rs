//! What this device shares with one own device, in that device's open card:
//! the music (Nothing / Everything / Some, with the collections and
//! playlists to tick), the kinds of settings, and a line of what that device
//! shares with this one. The rules are `sync_host::given`; nothing here
//! deletes anything on any device.

use std::time::Instant;

use eframe::egui::{self, Ui};
use fades_syncdata::ListKind;

use super::Settings;
use super::fades_sync_devices::text_button;
use crate::features::Feature;
use crate::i18n::tr;
use crate::sync_host::device_shares::{Taking, short_name};
use crate::sync_host::given::{self, Item, Line, MusicKind, Shared};
use crate::sync_host::sharing::Offer;
use crate::sync_host::{DeviceView, Handle};
use crate::toolkit::{Button, Space, text};
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

/// The card's part for an own device called `name`.
pub(super) fn section(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, name: &str) {
    if d.guest.is_some() || d.roles_differ.is_some() {
        return;
    }
    ui.add_space(Space::S);
    heading(ui, name);
    kinds(ui, s, &d.id);
    music(ui, s, handle, &d.id, name);
    theirs(ui, s, handle, &d.id, name);
}

/// "Share with <name>", above what goes to a device.
pub(super) fn heading(ui: &mut Ui, name: &str) {
    let name = short_name(name);
    text::caption(ui, &format!("{} {name}", tr("Share with")));
}

/// Nothing / Everything / Some, and with Some what to tick.
fn music(ui: &mut Ui, s: &mut Settings, handle: &Handle, id: &str, name: &str) {
    let Some(device) = s.fades_sync.devices.iter().find(|x| x.id == id).cloned() else {
        return;
    };
    let now = given::music(&device, &s.collections);
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("Music"));
        for (kind, label) in [
            (MusicKind::Nothing, "Nothing"),
            (MusicKind::Everything, "Everything"),
            (MusicKind::Some, "Some"),
        ] {
            if choice(ui, label, now == kind).clicked() {
                picked = Some(kind);
            }
        }
    });
    if let Some(kind) = picked {
        s.fades_sync = s.fades_sync.with_shared(id, |was| Shared {
            music: Some(kind),
            ..was.clone()
        });
    }
    let taken = handle.borrow().taken_by(id);
    if given::chosen_there(&device, &s.collections, &taken) {
        let name = short_name(name);
        text::note(
            ui,
            format!(
                "{name} {}",
                tr("still takes the music chosen on it before. Choose here what it gets.")
            ),
        );
    }
    let library = handle
        .borrow_mut()
        .own_library(Instant::now())
        .cloned()
        .unwrap_or_default();
    match now {
        MusicKind::Nothing => {}
        MusicKind::Everything => {
            if library.tracks > 0 {
                text::note(ui, size_words(library.tracks, library.bytes));
            }
        }
        MusicKind::Some => {
            let given = given::given(&device, &s.fades_sync, &s.collections);
            let lines = given::lines(&given, &s.collections, &library, &taken);
            some(ui, s, id, &lines);
        }
    }
}

/// One of a row of choices of which one is on.
fn choice(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let button = ui.add(Button::new(tr(label)).lit(on));
    button.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tr(label)));
    button
}

/// "1 track", "12 tracks · 80 MB": the size only when it is known.
fn size_words(tracks: usize, bytes: u64) -> String {
    let unit = if tracks == 1 {
        tr("track")
    } else {
        tr("tracks")
    };
    let count = format!("{} {unit}", group_digits(tracks));
    if bytes == 0 {
        count
    } else {
        format!("{count} · {}", size_text(bytes))
    }
}

/// Whether the whole list shows for device `id`, kept in egui's memory.
fn listing_id(id: &str) -> egui::Id {
    egui::Id::unique(("fades-sync-share-listing", id))
}

/// The ticked collections and playlists; Choose… shows all there are.
fn some(ui: &mut Ui, s: &mut Settings, id: &str, lines: &[Line]) {
    let (count, tracks, bytes) = given::total(lines);
    let key = listing_id(id);
    let listing = ui.ctx().data(|m| m.get_temp(key)).unwrap_or(false) || count == 0;
    ui.indent(key, |ui| {
        for line in lines.iter().filter(|l| listing || (l.on && !l.within)) {
            line_row(ui, s, id, line, listing);
        }
        ui.horizontal_wrapped(|ui| {
            if count > 0 {
                let label = if listing { "Done" } else { "Choose…" };
                if text_button(ui, label).clicked() {
                    ui.ctx().data_mut(|m| m.insert_temp(key, !listing));
                }
                text::note(ui, format!("{} {}", tr("Up to"), size_words(tracks, bytes)));
            } else {
                text::note(ui, tr("Nothing is ticked yet."));
            }
        });
    });
}

/// One collection or playlist: its tick, its tracks and size, and how much
/// of it the device takes when that is not all. `tree`: in its folder.
fn line_row(ui: &mut Ui, s: &mut Settings, id: &str, line: &Line, tree: bool) {
    let mark = match line.kind {
        Some(ListKind::Folder) => format!(" ({})", tr("folder")),
        Some(ListKind::Smart) => format!(" ({})", tr("smart")),
        None => format!(" ({})", tr("collection")),
        Some(ListKind::Playlist) => String::new(),
    };
    let mut on = line.on;
    let changed = ui
        .horizontal_wrapped(|ui| {
            if tree {
                let levels = u16::try_from(line.depth.min(8)).unwrap_or(8);
                ui.add_space(Space::XXL * f32::from(levels));
            }
            let label = format!("{}{mark}", line.name);
            let tick = ui
                .add_enabled_ui(!line.within, |ui| crate::widgets::check(ui, &mut on, label))
                .inner;
            let mut notes: Vec<String> = Vec::new();
            notes.extend(line.size.map(|(tracks, bytes)| size_words(tracks, bytes)));
            if line.on {
                notes.extend(taking_words(line.taking));
            }
            if !notes.is_empty() {
                text::note(ui, notes.join(" · "));
            }
            tick.changed()
        })
        .inner;
    if !changed {
        return;
    }
    if tree {
        // The first tick does not fold the list: Done does.
        ui.ctx().data_mut(|m| m.insert_temp(listing_id(id), true));
    }
    match &line.item {
        Item::List(key) => s.fades_sync = s.fades_sync.with_shared_list(id, key, on),
        Item::Collection(index) => {
            if let Some(next) = s.collections.with_shared(*index, id, on) {
                s.collections = next;
                s.fades_sync = s.fades_sync.with_shared(id, |was| Shared {
                    music: Some(MusicKind::Some),
                    ..was.clone()
                });
            }
        }
    }
}

/// How much of a ticked collection the device takes, when it is not all.
fn taking_words(taking: Taking) -> Option<String> {
    match taking {
        Taking::Unknown | Taking::All => None,
        Taking::Nothing => Some(tr("not taken there yet").to_owned()),
        Taking::Some(n) => Some(format!("{} {}", group_digits(n), tr("taken there"))),
    }
}

/// The kinds of settings that go to the device.
fn kinds(ui: &mut Ui, s: &mut Settings, id: &str) {
    let Some(device) = s.fades_sync.devices.iter().find(|x| x.id == id) else {
        return;
    };
    let was = given::kinds(device, &s.fades_sync);
    let mut now = was;
    ui.horizontal_wrapped(|ui| {
        crate::widgets::check(ui, &mut now.mappings, "Controller mappings");
        // The kits are the drum machine's.
        if s.features.on(Feature::DrumMachine) {
            crate::widgets::check(ui, &mut now.kits, "Kits");
        }
        crate::widgets::check(ui, &mut now.prefs, "Preferences");
    });
    if now != was {
        s.fades_sync = s.fades_sync.with_shared(id, |was| Shared {
            kinds: Some(now),
            ..was.clone()
        });
    }
}

/// What the device shares with this one, in a line; what is not here yet
/// (it was ignored, or is not added by itself) has its button.
fn theirs(ui: &mut Ui, s: &mut Settings, handle: &Handle, id: &str, name: &str) {
    let (shared, root) = {
        let mut host = handle.borrow_mut();
        (
            host.shared_here(&s.fades_sync, id),
            host.received_root().to_owned(),
        )
    };
    if shared.is_empty() {
        return;
    }
    let names: Vec<&str> = shared.iter().map(|o| o.info.name.as_str()).collect();
    ui.add_space(Space::XS);
    text::note(
        ui,
        format!(
            "{} {} {}",
            short_name(name),
            tr("shares with this device:"),
            names.join(", ")
        ),
    );
    for offer in &shared {
        if s.collections.index_of_id(&offer.info.id).is_none() {
            add_row(ui, s, offer, &root);
        }
    }
}

fn add_row(ui: &mut Ui, s: &mut Settings, offer: &Offer, root: &std::path::Path) {
    ui.horizontal_wrapped(|ui| {
        ui.label(&offer.info.name);
        text::note(
            ui,
            format!(
                "{} · {}",
                size_words(offer.tracks, offer.bytes),
                tr("not here yet")
            ),
        );
        if text_button(ui, "Add").clicked()
            && let Some(next) = crate::sync_host::sharing::added(&s.collections, offer, root)
        {
            s.collections = next;
            s.fades_sync.ignored.retain(|i| *i != offer.info.id);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::size_words;

    #[test]
    fn one_track_is_singular_and_an_unknown_size_is_left_out() {
        assert_eq!(size_words(1, 0), "1 track");
        assert_eq!(size_words(2, 0), "2 tracks");
        assert!(size_words(1, 5_000_000).starts_with("1 track · "));
    }
}

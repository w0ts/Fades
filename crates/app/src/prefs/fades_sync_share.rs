//! What this device and one own device share, in that device's open card:
//! the kinds of settings, then the collections and playlists of both
//! libraries to tick. It is the pair's one list: a tick on either device is
//! a tick on both, and what is ticked goes both ways. The rules are
//! `sync_host::given` and `fades_syncdata::pair`; nothing here deletes
//! anything on any device.

use std::time::Instant;

use eframe::egui::{self, Ui};
use fades_syncdata::{ListKind, pair};

use super::Settings;
use super::fades_sync_ask;
use super::fades_sync_devices::text_button;
use crate::features::Feature;
use crate::i18n::tr;
use crate::sync_host::device_shares::short_name;
use crate::sync_host::given::{self, Line, With};
use crate::sync_host::{DeviceView, Handle};
use crate::toolkit::{Space, text};
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::group_digits;

/// The card's part for an own device called `name`.
pub(super) fn section(ui: &mut Ui, s: &mut Settings, handle: &Handle, d: &DeviceView, name: &str) {
    if d.guest.is_some() || d.roles_differ.is_some() {
        return;
    }
    let own = handle.borrow().own_text();
    let name = short_name(name);
    ui.add_space(Space::S);
    text::caption(ui, &format!("{} {name}", tr("Shared with")));
    text::note(
        ui,
        tr("Both devices show this list. What is ticked goes both ways."),
    );
    text::note(ui, tr("A collection brings the playlists with its tracks."));
    kinds(ui, s, &d.id, &own);
    super::fades_sync_removal::rows(ui, s, handle, &d.id);
    fades_sync_ask::rows(ui, s, handle, &d.id, &name);
    music(ui, s, handle, &d.id, (&name, &own));
}

/// "Share with <name>", above what goes to someone else's device.
pub(super) fn heading(ui: &mut Ui, name: &str) {
    let name = short_name(name);
    text::caption(ui, &format!("{} {name}", tr("Share with")));
}

/// The kinds of settings the pair shares.
fn kinds(ui: &mut Ui, s: &mut Settings, id: &str, own: &str) {
    let Some(was) = s.fades_sync.devices.iter().find(|x| x.id == id) else {
        return;
    };
    let was = was.pair.kinds();
    let mut now = was;
    ui.horizontal_wrapped(|ui| {
        crate::widgets::check(ui, &mut now.mappings, "Controller mappings");
        // The kits are the drum machine's.
        if s.features.on(Feature::DrumMachine) {
            crate::widgets::check(ui, &mut now.kits, "Kits");
        }
        crate::widgets::check(ui, &mut now.prefs, "Preferences");
    });
    for (kind, before, after) in [
        (pair::MAPPINGS, was.mappings, now.mappings),
        (pair::KITS, was.kits, now.kits),
        (pair::PREFS, was.prefs, now.prefs),
    ] {
        if before != after {
            s.fades_sync = s.fades_sync.with_kind_ticked(id, kind, after, own);
        }
    }
}

/// Whether the whole list shows for device `id`, kept in egui's memory.
fn listing_id(id: &str) -> egui::Id {
    egui::Id::unique(("fades-sync-share-listing", id))
}

/// The ticked collections and playlists; Choose… shows all there are.
fn music(ui: &mut Ui, s: &mut Settings, handle: &Handle, id: &str, (name, own): (&str, &str)) {
    let lines = {
        let mut host = handle.borrow_mut();
        let library = host
            .own_library(Instant::now())
            .cloned()
            .unwrap_or_default();
        host.pair_lines(&s.fades_sync, id, (&s.collections, &library))
    };
    let (count, tracks, bytes) = given::total(&lines);
    let key = listing_id(id);
    let listing = ui.ctx().data(|m| m.get_temp(key)).unwrap_or(false) || count == 0;
    let along = lines
        .iter()
        .filter(|l| l.with == Some(With::Collection))
        .count();
    for line in lines
        .iter()
        .filter(|l| listing || (l.on && l.with.is_none()))
    {
        line_row(ui, s, (id, own), (line, name), listing);
    }
    ui.horizontal_wrapped(|ui| {
        if count > 0 {
            let label = if listing { "Done" } else { "Choose…" };
            if text_button(ui, label).clicked() {
                ui.ctx().data_mut(|m| m.insert_temp(key, !listing));
            }
            text::note(ui, total_words(tracks, bytes, along));
        } else {
            text::note(ui, tr("Nothing is ticked yet."));
        }
    });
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

/// What all that is ticked comes to; `along`: the playlists that come with
/// the collections.
fn total_words(tracks: usize, bytes: u64, along: usize) -> String {
    let total = format!("{} {}", tr("Up to"), size_words(tracks, bytes));
    match along {
        0 => total,
        1 => format!("{total} · 1 {}", tr("playlist")),
        n => format!("{total} · {} {}", group_digits(n), tr("playlists")),
    }
}

/// What is said beside a line: its tracks where it is, and the one device
/// it is on when the other does not have it. `name`: the other device's.
fn line_words(line: &Line, name: &str) -> String {
    let mut words = match (line.here, line.there) {
        (Some(h), Some(t)) if h.0 == t.0 => size_words(t.0, h.1.max(t.1)),
        (Some(h), Some(t)) => format!(
            "{} {} · {name} {}",
            tr("here"),
            group_digits(h.0),
            group_digits(t.0)
        ),
        (Some(h), None) => format!("{} · {}", size_words(h.0, h.1), tr("on this device")),
        (None, Some(t)) => format!("{} · {} {name}", size_words(t.0, t.1), tr("on")),
        (None, None) => String::new(),
    };
    if line.held {
        words = format!("{} · {words}", tr("waits for your answer"));
    }
    words
}

/// One collection or playlist: its tick, and its tracks on both devices.
/// `tree`: in its folder.
fn line_row(
    ui: &mut Ui,
    s: &mut Settings,
    (id, own): (&str, &str),
    (line, name): (&Line, &str),
    tree: bool,
) {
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
                .add_enabled_ui(line.with != Some(With::Folder), |ui| {
                    crate::widgets::check(ui, &mut on, label)
                })
                .inner;
            let words = line_words(line, name);
            if !words.is_empty() {
                text::note(ui, words);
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
    s.fades_sync = s.fades_sync.with_ticked(id, &line.item, on, own);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_total_names_the_playlists_that_come_along() {
        assert_eq!(total_words(2, 0, 0), "Up to 2 tracks");
        assert_eq!(total_words(2, 0, 1), "Up to 2 tracks · 1 playlist");
        assert_eq!(total_words(2, 0, 17), "Up to 2 tracks · 17 playlists");
    }

    #[test]
    fn one_track_is_singular_and_an_unknown_size_is_left_out() {
        assert_eq!(size_words(1, 0), "1 track");
        assert_eq!(size_words(2, 0), "2 tracks");
        assert!(size_words(1, 5_000_000).starts_with("1 track · "));
    }

    #[test]
    fn a_line_says_where_its_tracks_are() {
        let line = |here, there, held| Line {
            item: "c:1".to_owned(),
            name: "Party".to_owned(),
            kind: None,
            depth: 0,
            here,
            there,
            on: true,
            with: None,
            held,
        };
        let words = |h, t, held| line_words(&line(h, t, held), "mopad");
        assert_eq!(words(Some((3, 0)), Some((3, 0)), false), "3 tracks");
        assert_eq!(words(Some((3, 0)), Some((2, 0)), false), "here 3 · mopad 2");
        assert_eq!(
            words(Some((3, 0)), None, false),
            "3 tracks · on this device"
        );
        assert_eq!(words(None, Some((1, 0)), false), "1 track · on mopad");
        assert_eq!(
            words(None, Some((1, 0)), true),
            "waits for your answer · 1 track · on mopad"
        );
    }
}

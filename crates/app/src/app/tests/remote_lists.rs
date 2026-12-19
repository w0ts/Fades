//! The libraries pulled from paired computers in the browser: what a row
//! shows, what loading one does, and that nothing local is written. The
//! pulled data is put in the tables directly; no network is used.

use eframe::egui::{Pos2, Rect};
use fades_library::remote::Table;
use serde_json::json;

use super::Harness;
use super::cues::{frame_with, texts};
use super::layout::themed;
use crate::browser::LoadOf;

const DEVICE: &str = "sam-laptop";

/// Two local tracks that the computer has too (`bare` without cues,
/// `cued` with one of its own), and one it has that is not here.
struct Pulled {
    bare: i64,
    cued: i64,
}

fn pulled(h: &mut Harness) -> Pulled {
    let ids = h.tracks(&["Bare", "Cued"]);
    let lib = h.app.browser.library().unwrap();
    assert!(lib.set_track_uid(ids[0], "uid-bare").unwrap());
    assert!(lib.set_track_uid(ids[1], "uid-cued").unwrap());
    let own = fades_library::CuePoint {
        kind: fades_library::CuePoint::CUE,
        name: "mine".into(),
        start_s: 0.25,
        len_s: 0.0,
        hotcue: Some(0),
        display_order: 0,
        repeats: -1,
        color: None,
    };
    lib.save_cues(ids[1], &[own]).unwrap();
    lib.remote_begin(DEVICE, "Sam's laptop", true).unwrap();
    let tracks = ["bare", "cued", "away"]
        .map(|n| json!({"uid": format!("uid-{n}"), "title": format!("Their {n}"), "rating": 3}));
    lib.remote_import_batch(DEVICE, Table::Tracks, &tracks, 3)
        .unwrap();
    let cues = ["bare", "cued"].map(
        |n| json!({"track_uid": format!("uid-{n}"), "name": "theirs", "start_s": 0.5, "hotcue": 2}),
    );
    lib.remote_import_batch(DEVICE, Table::Cues, &cues, 2)
        .unwrap();
    let list = [json!({"key": "p1", "kind": "playlist", "name": "Warm up"})];
    lib.remote_import_batch(DEVICE, Table::Playlists, &list, 1)
        .unwrap();
    let entries = [("uid-away", 0), ("uid-bare", 1)]
        .map(|(uid, at)| json!({"node_key": "p1", "position": at, "track_uid": uid}));
    lib.remote_import_batch(DEVICE, Table::Entries, &entries, 2)
        .unwrap();
    h.app.browser.refresh_remote();
    Pulled {
        bare: ids[0],
        cued: ids[1],
    }
}

/// The id of the shown row whose load comes to local track `local`
/// (`None`: the row whose audio is not here).
fn row_for(h: &Harness, local: Option<i64>) -> i64 {
    h.app
        .browser
        .view_ids()
        .iter()
        .copied()
        .find(|&id| match h.app.browser.load_target(id) {
            LoadOf::Here { local: found, .. } => Some(found) == local,
            LoadOf::NotHere => local.is_none(),
            LoadOf::Elsewhere => false,
        })
        .expect("the row is listed")
}

#[test]
fn rows_of_a_computer_load_the_local_file_and_never_take_over_local_cues() {
    let mut h = Harness::new("remote-load");
    let p = pulled(&mut h);
    h.app.browser.show_remote(DEVICE, None);
    assert_eq!(h.app.browser.view_ids().len(), 3);
    assert!(h.app.browser.view_ids().iter().all(|&id| id < 0));

    // Without cues of its own, the computer's go along.
    let bare = row_for(&h, Some(p.bare));
    let LoadOf::Here { cues, .. } = h.app.browser.load_target(bare) else {
        panic!("the audio is here");
    };
    assert_eq!(cues.len(), 1);
    assert_eq!((cues[0].name.as_str(), cues[0].hotcue), ("theirs", Some(2)));
    // With one of its own, only that one counts.
    let cued = row_for(&h, Some(p.cued));
    assert_eq!(
        h.app.browser.load_target(cued),
        LoadOf::Here {
            local: p.cued,
            cues: Vec::new()
        }
    );

    h.app.load_from_library(0, bare);
    h.until("deck A loads the local track", |app| {
        app.decks[0].track_id() == Some(p.bare)
    });
    assert!(h.app.decks[0].cues().unwrap().hotcues()[2].is_some());
    assert_eq!(h.app.browser.library_cues(p.bare), Vec::new(), "not saved");
    assert_eq!(h.app.browser.library_track(p.bare).unwrap().rating, 0);
}

#[test]
fn a_row_whose_audio_is_not_here_cannot_load_or_join_the_library() {
    let mut h = Harness::new("remote-away");
    pulled(&mut h);
    h.app.browser.show_remote(DEVICE, None);
    let away = row_for(&h, None);
    assert_eq!(h.app.browser.resolve(away), None);
    h.app.load_from_library(0, away);
    h.frame();
    assert_eq!(h.app.decks[0].track_id(), None);
    assert!(h.app.decks[0].cues().is_none());
    assert!(crate::toast::showing(crate::toast::Kind::Warning, |t| {
        t == "The audio of this track is not on this device."
    }));
    assert_eq!(h.app.browser.library().unwrap().tracks().unwrap().len(), 2);
}

#[test]
fn a_computer_s_playlist_keeps_its_order_and_forgetting_it_returns_to_the_collection() {
    let mut h = themed("remote-forget");
    let p = pulled(&mut h);
    h.frame();
    let said: Vec<String> = texts(&frame_with(&mut h, Vec::new()))
        .into_iter()
        .filter(|(_, r)| Rect::from_min_size(Pos2::ZERO, h.screen).contains(r.center()))
        .map(|(t, _)| t)
        .collect();
    assert!(
        said.iter().any(|t| t == "Sam's laptop (not finished)"),
        "an unfinished pull says so: {said:?}"
    );

    h.app.browser.show_remote(DEVICE, Some("p1"));
    let view = h.app.browser.view_ids().to_vec();
    assert_eq!(view.len(), 2);
    assert_eq!(h.app.browser.load_target(view[0]), LoadOf::NotHere);
    assert!(matches!(
        h.app.browser.load_target(view[1]),
        LoadOf::Here { local, .. } if local == p.bare
    ));

    h.app.browser.forget_remote(DEVICE);
    let mut shown = h.app.browser.view_ids().to_vec();
    shown.sort_unstable();
    assert_eq!(shown, [p.bare, p.cued], "back to the collection");
    assert_eq!(h.app.browser.load_target(view[0]), LoadOf::Elsewhere);
    let devices = h.app.browser.library().unwrap().remote_devices().unwrap();
    assert_eq!(devices, Vec::new());
    assert_eq!(h.app.browser.library_cues(p.cued).len(), 1);
}

#[test]
fn a_row_whose_track_is_here_gets_the_full_panel_of_the_local_track() {
    let mut h = Harness::new("remote-menu-here");
    let p = pulled(&mut h);
    h.app.browser.show_remote(DEVICE, None);
    let bare = row_for(&h, Some(p.bare));
    assert_eq!(h.app.browser.menu_acts_on(bare), p.bare);
    let labels = h.app.browser.menu_labels(bare);
    for full in [
        "Add to playlist…",
        "Analyze",
        "Edit… (1)",
        "Delete (1)",
        "Lock",
    ] {
        assert!(labels.iter().any(|l| l == full), "{full}: {labels:?}");
    }
    assert!(
        matches!(
            h.app.browser.menu_click(bare, "A"),
            Some(crate::browser::BrowserAction::Load { deck: 0, track }) if track == bare
        ),
        "a deck loads the row: the computer's cues come when the copy has none"
    );
    h.app.browser.menu_click(bare, "Lock");
    assert!(
        h.app.browser.library_track(p.bare).unwrap().locked,
        "the local track"
    );
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.tracks().unwrap().len(), 2, "no row added");
    assert_eq!(
        lib.remote_tracks(DEVICE, 0, 10).unwrap().len(),
        3,
        "the computer's list is left as it was"
    );
}

#[test]
fn add_to_playlist_on_a_row_whose_track_is_here_adds_the_local_track() {
    let mut h = Harness::new("remote-menu-add");
    let p = pulled(&mut h);
    let lib = h.app.browser.library().unwrap();
    let mine = lib.create_playlist_named(None, "Mine").unwrap();
    h.app.browser.refresh();
    h.app.browser.show_remote(DEVICE, None);
    let bare = row_for(&h, Some(p.bare));
    h.app.browser.menu_click(bare, "Add to playlist…");
    assert_eq!(h.app.browser.playlist_picker_tracks(), [p.bare]);
    h.app.browser.pick_in_picker(mine);
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.node_tracks(mine).unwrap(), [p.bare]);
    assert_eq!(lib.tracks().unwrap().len(), 2, "no row added");
}

#[test]
fn a_row_whose_audio_is_not_here_keeps_the_short_panel_and_changes_nothing() {
    let mut h = Harness::new("remote-menu-away");
    h.app.settings.show_track_editor = true;
    pulled(&mut h);
    h.app.browser.show_remote(DEVICE, None);
    h.frame();
    let away = row_for(&h, None);
    assert_eq!(h.app.browser.menu_acts_on(away), away);
    let labels = h.app.browser.menu_labels(away);
    assert_eq!(labels, ["A", "B", "Preview", "Edit in Track Editor"]);
    assert!(h.app.browser.menu_click(away, "Add to playlist…").is_none());
    assert!(!h.app.browser.playlist_picker_open());
    assert_eq!(h.app.browser.library().unwrap().tracks().unwrap().len(), 2);
}

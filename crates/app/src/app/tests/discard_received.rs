//! Discarding a playlist someone shared (RECEIVED in the left pane): a right
//! click offers Discard, Cancel keeps it, Discard takes it and the tracks
//! only it brought (their received audio too), the person's heading stays,
//! and nothing brings it back but a new offer. The received data is put in
//! the tables directly; no network is used.

use eframe::egui::{self, Pos2, Rect};
use fades_library::remote::{ROLE_GIVER, Table};
use serde_json::json;

use super::Harness;
use super::cues::{click, frame_with, texts};
use super::layout::themed;

const GIVER: &str = "salim-laptop";

/// Salim shared "vari bpm" (tracks One and Two, received with their audio)
/// and "Other" (Two). One of the User's own tracks is in "vari bpm" too.
pub(super) struct Given {
    one: i64,
    two: i64,
    own: i64,
}

pub(super) fn given(h: &mut Harness) -> Given {
    let ids = h.tracks(&["One", "Two", "Own"]);
    let lib = h.app.browser.library().unwrap();
    for (id, uid) in ids.iter().zip(["u-one", "u-two", "u-own"]) {
        assert!(lib.set_track_uid(*id, uid).unwrap());
    }
    for id in &ids[..2] {
        lib.mark_received(*id, GIVER, "Salim").unwrap();
    }
    lib.remote_begin(GIVER, "Salim's Laptop", true).unwrap();
    lib.remote_set_role(GIVER, ROLE_GIVER).unwrap();
    let tracks = ["u-one", "u-two", "u-own"].map(|u| json!({"uid": u, "title": u}));
    lib.remote_import_batch(GIVER, Table::Tracks, &tracks, 3)
        .unwrap();
    let lists = [("vb", "vari bpm"), ("ot", "Other")]
        .map(|(k, n)| json!({"key": k, "kind": "playlist", "name": n}));
    lib.remote_import_batch(GIVER, Table::Playlists, &lists, 2)
        .unwrap();
    let entries = [
        ("vb", "u-one"),
        ("vb", "u-two"),
        ("vb", "u-own"),
        ("ot", "u-two"),
    ]
    .map(|(k, u)| json!({"node_key": k, "position": 0, "track_uid": u}));
    lib.remote_import_batch(GIVER, Table::Entries, &entries, 4)
        .unwrap();
    lib.remote_finish(GIVER).unwrap();
    h.app.browser.refresh_remote();
    Given {
        one: ids[0],
        two: ids[1],
        own: ids[2],
    }
}

/// Where the text `start` is drawn on screen, when it is.
fn drawn(h: &mut Harness, start: &str) -> Option<Rect> {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    texts(&frame_with(h, Vec::new()))
        .into_iter()
        .find(|(t, r)| t.starts_with(start) && whole.contains(r.center()))
        .map(|(_, r)| r)
}

/// Right-clicks "vari bpm" and picks the menu entry starting `entry`.
fn pick(h: &mut Harness, entry: &str) {
    h.frame();
    let row = drawn(h, "vari bpm").expect("the received playlist is listed");
    click(h, row.center(), egui::PointerButton::Secondary);
    let item = drawn(h, entry).expect("its menu offers the entry");
    click(h, item.center(), egui::PointerButton::Primary);
    h.frame();
}

/// Picks "Stop receiving and delete": the question is up.
fn ask_discard(h: &mut Harness) {
    pick(h, "Stop receiving and delete");
    assert!(
        drawn(h, "Stop receiving “vari bpm”? Its tracks").is_some(),
        "the question names the playlist"
    );
}

fn names(h: &mut Harness) -> Vec<String> {
    let lib = h.app.browser.library().unwrap();
    let mut names: Vec<String> = lib
        .remote_playlists(GIVER)
        .unwrap()
        .into_iter()
        .map(|n| n.name)
        .collect();
    names.sort();
    names
}

#[test]
fn cancel_keeps_a_received_playlist() {
    let mut h = themed("discard-cancel");
    let g = given(&mut h);
    ask_discard(&mut h);
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let cancel = texts(&frame_with(&mut h, Vec::new()))
        .into_iter()
        .find(|(t, r)| t == "Cancel" && whole.contains(r.center()))
        .map(|(_, r)| r)
        .expect("the Cancel button");
    click(&mut h, cancel.center(), egui::PointerButton::Primary);
    h.frame();
    assert!(
        drawn(&mut h, "Stop receiving “vari bpm”?").is_none(),
        "the question is gone"
    );
    assert_eq!(names(&mut h), ["Other", "vari bpm"]);
    assert!(drawn(&mut h, "vari bpm").is_some());
    let tracks = h.app.browser.library().unwrap().tracks().unwrap();
    assert!(
        [g.one, g.two, g.own]
            .iter()
            .all(|id| tracks.iter().any(|t| t.id == *id))
    );
}

#[test]
fn discard_takes_the_playlist_and_only_what_it_brought() {
    let mut h = themed("discard-confirm");
    let g = given(&mut h);
    let path_of = |h: &mut Harness, id| {
        let path = h.app.browser.library_track(id).unwrap().path;
        std::path::PathBuf::from(fades_library::drives::file_part(&path))
    };
    let trash = crate::trash::Own::new(h.dir.join(".trash"));
    h.app
        .browser
        .set_trash(crate::trash::Trash::Own(trash.clone()));
    let (one_file, own_file) = (path_of(&mut h, g.one), path_of(&mut h, g.own));
    ask_discard(&mut h);
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let button = texts(&frame_with(&mut h, Vec::new()))
        .into_iter()
        .filter(|(t, r)| t == "Delete" && whole.contains(r.center()))
        .map(|(_, r)| r)
        .max_by(|a, b| a.center().y.total_cmp(&b.center().y))
        .expect("the Delete button");
    click(&mut h, button.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(names(&mut h), ["Other"], "it is no longer received");
    h.until("the received track leaves the library", |app| {
        app.browser.library_track(g.one).is_none()
    });
    assert!(!one_file.exists(), "its received audio left its place");
    assert_eq!(trash.list().items.len(), 1, "and is in the trash");
    assert!(drawn(&mut h, "vari bpm").is_none());
    assert!(
        drawn(&mut h, "Salim's Laptop").is_some(),
        "the heading stays"
    );
    let tracks = h.app.browser.library().unwrap().tracks().unwrap();
    let here = |id: i64| tracks.iter().any(|t| t.id == id);
    assert!(!here(g.one), "only that playlist held it");
    assert!(here(g.two), "another received playlist still holds it");
    assert!(
        here(g.own) && own_file.exists(),
        "the User's own track stays"
    );

    // The next pull refresh, as after a sync round, does not bring it back.
    h.app.browser.refresh_remote();
    h.frame();
    assert_eq!(names(&mut h), ["Other"]);
    assert!(drawn(&mut h, "vari bpm").is_none());
}

#[test]
fn a_received_playlist_kept_becomes_the_users_own() {
    let mut h = themed("discard-keep");
    let g = given(&mut h);
    pick(&mut h, "Stop receiving, keep as my playlist");
    assert_eq!(names(&mut h), ["Other"], "it is no longer received");
    let lib = h.app.browser.library().unwrap();
    let list = lib
        .nodes()
        .unwrap()
        .into_iter()
        .find(|n| n.name == "vari bpm")
        .expect("a playlist of the User's own")
        .id;
    assert_eq!(lib.node_tracks(list).unwrap(), [g.one, g.two, g.own]);
    let tracks = lib.tracks().unwrap();
    assert!(
        [g.one, g.two, g.own]
            .iter()
            .all(|id| tracks.iter().any(|t| t.id == *id)),
        "no track is deleted"
    );
}

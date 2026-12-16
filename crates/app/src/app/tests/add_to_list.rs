//! Adding tracks to a playlist through the whole app: the right-click
//! panel's one button opens the picker, and every way of adding (the
//! picker, a drop on a playlist, a deck dropped on one) asks first when the
//! playlist holds some of the tracks already.

use eframe::egui::{self, Pos2, Rect};
use fades_library::NodeKind;

use super::Harness;
use super::cues::{click, frame_with, texts};
use crate::browser::BrowserAction;

/// Two tracks in the collection, the playlists "Warm Up" in the folder
/// "Sets" and "Peak" in the folder "Gigs" (the picker shows them with their
/// folder, the tree without): the tracks and the two playlists.
fn setup(name: &str) -> (Harness, [i64; 2], i64, i64) {
    let mut h = Harness::new(name);
    let ids = h.tracks(&["Alpha Song", "Bravo Song"]);
    let lib = h.app.browser.library().expect("library");
    let sets = lib
        .create_node(None, NodeKind::Folder, "Sets", None)
        .expect("folder");
    let warm = lib
        .create_node(Some(sets), NodeKind::Playlist, "Warm Up", None)
        .expect("playlist");
    let gigs = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .expect("folder");
    let peak = lib
        .create_node(Some(gigs), NodeKind::Playlist, "Peak", None)
        .expect("playlist");
    h.app.browser.refresh();
    h.frame();
    (h, [ids[0], ids[1]], warm, peak)
}

fn tracks_of(h: &mut Harness, list: i64) -> Vec<i64> {
    let lib = h.app.browser.library().expect("library");
    lib.node_tracks(list).expect("tracks")
}

/// Every text on screen now, after a frame to settle.
fn screen(h: &mut Harness) -> Vec<(String, Rect)> {
    h.frame();
    texts(&frame_with(h, Vec::new()))
}

/// The one place `text` is drawn.
fn place(h: &mut Harness, text: &str) -> Pos2 {
    let all = screen(h);
    let found: Vec<Rect> = all
        .iter()
        .filter(|(t, _)| t == text)
        .map(|&(_, r)| r)
        .collect();
    assert_eq!(found.len(), 1, "{text:?} once on screen: {found:?}");
    found[0].center()
}

fn shows(h: &mut Harness, text: &str) -> bool {
    screen(h).iter().any(|(t, _)| t == text)
}

/// A click on the one `text` on screen.
fn click_text(h: &mut Harness, text: &str) {
    let at = place(h, text);
    click(h, at, egui::PointerButton::Primary);
    h.frame();
}

/// Right-clicks the row of `title`, then "Add to playlist…".
fn open_picker(h: &mut Harness, title: &str) {
    let row = place(h, title);
    click(h, row, egui::PointerButton::Secondary);
    click_text(h, "Add to playlist…");
}

#[test]
fn the_panel_has_one_button_and_the_picker_adds_to_the_list_picked() {
    let (mut h, [alpha, _], warm, peak) = setup("add-picker");
    let row = place(&mut h, "Alpha Song");
    // The tree shows the playlists' names already: only what the panel adds
    // counts.
    let before = screen(&mut h);
    click(&mut h, row, egui::PointerButton::Secondary);
    let panel = screen(&mut h);
    let count = |text: &str| {
        let on = |shown: &[(String, Rect)]| shown.iter().filter(|(t, _)| t == text).count();
        on(&panel).saturating_sub(on(&before))
    };
    assert_eq!(count("Add to playlist…"), 1, "one button");
    assert_eq!(count("Sets / Warm Up"), 0, "no column of playlists");
    assert_eq!(count("Peak"), 0);

    click_text(&mut h, "Add to playlist…");
    assert!(h.app.browser.playlist_picker_open());
    assert!(shows(&mut h, "Sets / Warm Up"));
    click_text(&mut h, "Gigs / Peak");
    assert!(!h.app.browser.playlist_picker_open(), "a pick closes it");
    assert_eq!(tracks_of(&mut h, peak), [alpha], "no question: it was new");
    assert_eq!(tracks_of(&mut h, warm), Vec::<i64>::new());
}

#[test]
fn esc_closes_the_picker_and_adds_nothing() {
    let (mut h, _, warm, peak) = setup("add-picker-esc");
    open_picker(&mut h, "Alpha Song");
    assert!(h.app.browser.playlist_picker_open());
    h.press_key(egui::Key::Escape);
    h.frame();
    assert!(!h.app.browser.playlist_picker_open());
    assert_eq!(tracks_of(&mut h, warm), Vec::<i64>::new());
    assert_eq!(tracks_of(&mut h, peak), Vec::<i64>::new());
}

#[test]
fn a_pick_holding_the_track_asks_and_cancel_adds_nothing() {
    let (mut h, [alpha, _], warm, _) = setup("add-picker-twice");
    open_picker(&mut h, "Alpha Song");
    click_text(&mut h, "Sets / Warm Up");
    assert_eq!(tracks_of(&mut h, warm), [alpha]);

    open_picker(&mut h, "Alpha Song");
    click_text(&mut h, "Sets / Warm Up");
    assert!(shows(&mut h, "1 track is already in “Sets / Warm Up”."));
    assert!(!shows(&mut h, "Skip those"), "nothing new to keep");
    h.press_key(egui::Key::Enter);
    h.frame();
    assert!(shows(&mut h, "Add anyway"), "Enter adds no duplicate");
    assert_eq!(tracks_of(&mut h, warm), [alpha]);
    click_text(&mut h, "Cancel");
    assert!(!shows(&mut h, "Add anyway"), "the question is gone");
    assert_eq!(tracks_of(&mut h, warm), [alpha], "nothing added");
}

#[test]
fn a_drop_holding_some_tracks_asks_and_each_answer_does_what_it_says() {
    let (mut h, [alpha, bravo], warm, _) = setup("add-drop-ask");
    h.app.browser.add_tracks_to_playlist(warm, &[alpha]);
    assert_eq!(tracks_of(&mut h, warm), [alpha], "new: added at once");

    // Enter: Skip those, only the new track.
    h.app.browser.add_tracks_to_playlist(warm, &[alpha, bravo]);
    assert_eq!(tracks_of(&mut h, warm), [alpha], "waits for the answer");
    assert!(shows(
        &mut h,
        "1 of 2 tracks is already in “Sets / Warm Up”."
    ));
    assert!(shows(&mut h, "Skip those"));
    h.press_key(egui::Key::Enter);
    h.frame();
    assert!(!shows(&mut h, "Add anyway"), "Enter answered");
    assert_eq!(tracks_of(&mut h, warm), [alpha, bravo]);

    // Add anyway: every track again.
    h.app.browser.add_tracks_to_playlist(warm, &[alpha, bravo]);
    assert!(shows(&mut h, "2 tracks are already in “Sets / Warm Up”."));
    click_text(&mut h, "Add anyway");
    assert_eq!(tracks_of(&mut h, warm), [alpha, bravo, alpha, bravo]);

    // Cancel: nothing.
    h.app.browser.add_tracks_to_playlist(warm, &[bravo]);
    click_text(&mut h, "Cancel");
    assert_eq!(tracks_of(&mut h, warm), [alpha, bravo, alpha, bravo]);
}

#[test]
fn a_deck_dropped_on_a_playlist_holding_its_track_asks_too() {
    let (mut h, [alpha, _], warm, peak) = setup("add-deck-drop");
    h.app.load_from_library(0, alpha);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(alpha));
    let drop = |playlist| BrowserAction::AddDeckToPlaylist { deck: 0, playlist };

    h.app.handle_browser_actions(vec![drop(peak)]);
    assert_eq!(tracks_of(&mut h, peak), [alpha], "new: added at once");
    assert!(!shows(&mut h, "Add anyway"), "no question");

    h.app.handle_browser_actions(vec![drop(peak)]);
    assert!(shows(&mut h, "1 track is already in “Gigs / Peak”."));
    click_text(&mut h, "Add anyway");
    assert_eq!(tracks_of(&mut h, peak), [alpha, alpha]);
    assert_eq!(tracks_of(&mut h, warm), Vec::<i64>::new());
}

//! A guest drive ticked under Collection: its tracks join the Collection
//! list, read only, never imported, once (the collection's copy first).

use std::path::PathBuf;

use fades_library::Library;
use fades_library::external::ExternalTrack;

use super::track_menu::List;
use super::{Browser, BrowserColumn, Source};

fn browser(files: &[&str]) -> (Browser, Vec<i64>) {
    let mut b = Browser::with_library(Library::open_in_memory().map_err(|e| e.to_string()));
    let paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    let ids = b.add_files(&paths);
    assert_eq!(ids.len(), files.len());
    b.show(Source::Collection);
    (b, ids)
}

fn track(artist: &str, title: &str, path: &str) -> ExternalTrack {
    ExternalTrack {
        path: path.into(),
        artist: artist.into(),
        title: title.into(),
        duration_s: Some(200.0),
        ..ExternalTrack::default()
    }
}

/// The KEY drive with Zed's Omega and Ann's Delta.
fn with_key(b: &mut Browser) -> u64 {
    b.add_read_guest(
        "KEY",
        vec![
            track("Zed", "Omega", "/Volumes/KEY/Zed - Omega.mp3"),
            track("Ann", "Delta", "/Volumes/KEY/Ann - Delta.mp3"),
        ],
        None,
    )
}

fn tick(b: &mut Browser, on: bool) {
    let names = if on {
        vec!["KEY".to_owned()]
    } else {
        Vec::new()
    };
    b.set_guest_collections(&names);
}

fn titles(b: &Browser) -> Vec<String> {
    b.view
        .iter()
        .map(|&id| b.row(id).unwrap().title.clone())
        .collect()
}

fn library_rows(b: &Browser) -> usize {
    b.lib.as_ref().unwrap().tracks().unwrap().len()
}

#[test]
fn a_ticked_guests_tracks_join_the_collection_list_and_leave_it_unticked() {
    let (mut b, _) = browser(&["/m/Bob - Beta.mp3"]);
    with_key(&mut b);
    b.recompute();
    assert_eq!(titles(&b), ["Beta"], "a new guest starts unticked");
    assert!(!b.collection_guests()[0].3);
    tick(&mut b, true);
    assert_eq!(titles(&b), ["Beta", "Omega", "Delta"]);
    assert!(b.collection_guests()[0].3);
    tick(&mut b, false);
    assert_eq!(titles(&b), ["Beta"]);
}

#[test]
fn a_guest_row_in_the_collection_is_never_imported() {
    let (mut b, _) = browser(&["/m/Bob - Beta.mp3"]);
    with_key(&mut b);
    tick(&mut b, true);
    let guest_rows: Vec<i64> = b.view.iter().copied().filter(|&id| id < 0).collect();
    assert_eq!(guest_rows.len(), 2);
    for &id in &guest_rows {
        assert_eq!(b.resolve(id), None, "dragged or added to a playlist");
    }
    b.selection.select_all(b.view.len());
    assert_eq!(b.resolve_selection().len(), 1, "only the collection's");
    assert_eq!(library_rows(&b), 1, "nothing imported");
}

#[test]
fn a_guest_row_in_the_collection_loads_as_the_guests_and_is_read_only() {
    let (mut b, _) = browser(&["/m/Bob - Beta.mp3"]);
    let key = with_key(&mut b);
    tick(&mut b, true);
    let omega = b.search_shown("omega")[0];
    assert!(omega < 0);
    let load = b.guest_load(omega).expect("a guest's load");
    assert_eq!(load.track.title, "Omega");
    assert_eq!(load.play.guest, crate::guests::Whose::Drive(key));
    assert!(b.read_only(omega));
    assert_eq!(b.menu_on(omega).0.list, List::Guest, "the guest's entries");
    b.start_edit(omega, BrowserColumn::Title);
    assert!(b.inline.is_none(), "no inline edit");
    let row = b.view.iter().position(|&id| id == omega).unwrap();
    b.open_rating(row, eframe::egui::Pos2::ZERO);
    assert!(b.rating_popup.is_none(), "no rating");
    assert_eq!(b.shown_away(omega), None);
}

#[test]
fn search_and_sort_mix_the_collection_and_the_guest() {
    let (mut b, _) = browser(&["/m/Bob - Beta.mp3", "/m/Cid - Gamma.mp3"]);
    with_key(&mut b);
    tick(&mut b, true);
    b.sort = vec![(BrowserColumn::Title, true)];
    b.recompute();
    assert_eq!(titles(&b), ["Beta", "Delta", "Gamma", "Omega"]);
    b.search = "ta".into();
    b.recompute();
    assert_eq!(titles(&b), ["Beta", "Delta"]);
}

#[test]
fn analyze_and_export_of_the_collection_leave_the_guest_out() {
    let (mut b, ids) = browser(&["/m/Bob - Beta.mp3"]);
    with_key(&mut b);
    tick(&mut b, true);
    assert_eq!(b.view.len(), 3);
    assert_eq!(b.menu_tracks(None), ids);
    assert!(!b.collection_title().contains("KEY"), "names no guest");
}

#[test]
fn a_song_the_collection_has_shows_once_the_collections_copy() {
    let (mut b, _) = browser(&["/m/Zed - Omega.mp3", "/Volumes/KEY/Ann - Delta.mp3"]);
    with_key(&mut b);
    tick(&mut b, true);
    let shown = titles(&b);
    assert_eq!(shown, ["Omega", "Delta"], "both the collection's");
    assert!(b.view.iter().all(|&id| id >= 0));
}

/// The user's own key (an export of this computer's library): "Mine" was
/// exported from the collection's file, "Gift" is only on the key.
fn with_own_key(b: &mut Browser) -> u64 {
    b.add_read_guest(
        "KEY",
        vec![
            track("", "Mine", "/Volumes/KEY/Mine.mp3"),
            track("Gus", "Gift", "/Volumes/KEY/Gift.mp3"),
        ],
        Some(vec![Some("/m/Mine.mp3".into()), None]),
    )
}

#[test]
fn the_users_own_key_keeps_its_volume_name() {
    let (mut b, _) = browser(&["/m/Mine.mp3"]);
    let key = with_own_key(&mut b);
    assert_eq!(b.guest_list()[0].1, "KEY", "the guest row");
    assert_eq!(
        b.outside_name(super::external::Outside::Guest(key), &[]),
        Some("KEY".to_owned()),
        "the guest page's title"
    );
    assert_eq!(b.collection_guests()[0].1, "KEY", "the Collections row");
}

/// Listed under Collections because the User wants it: ticked, what the
/// collection holds shows once (the collection's copy), the rest joins.
#[test]
fn the_users_own_key_can_be_ticked_and_only_its_new_tracks_join() {
    let (mut b, ids) = browser(&["/m/Mine.mp3"]);
    with_own_key(&mut b);
    b.recompute();
    assert_eq!(b.view, ids, "unticked: the collection alone");
    assert!(!b.collection_guests()[0].3);
    tick(&mut b, true);
    assert!(b.collection_guests()[0].3);
    assert_eq!(titles(&b), ["Mine", "Gift"]);
    assert_eq!(b.view[0], ids[0], "the collection's copy of Mine");
    assert!(b.view[1] < 0, "Gift, read only from the key");
    assert_eq!(library_rows(&b), 1, "nothing imported");
}

#[test]
fn an_unplugged_guest_leaves_the_list_and_keeps_its_tick() {
    let (mut b, _) = browser(&["/m/Bob - Beta.mp3"]);
    let key = with_key(&mut b);
    tick(&mut b, true);
    assert_eq!(b.view.len(), 3);
    b.remove_guest(key);
    assert_eq!(titles(&b), ["Beta"]);
    assert!(b.collection_guests().is_empty(), "its row hides");
    with_key(&mut b);
    b.recompute();
    assert_eq!(titles(&b), ["Beta", "Omega", "Delta"], "back, ticked");
    assert!(b.collection_guests()[0].3);
}

#[test]
fn only_the_users_own_key_ticked_lists_its_tracks_the_librarys_copy_first() {
    let (mut b, ids) = browser(&["/m/Mine.mp3", "/m/Other.mp3"]);
    with_own_key(&mut b);
    // The library's only collection switched off: it shows no track.
    let none = crate::collections::Collections::default()
        .toggled(0)
        .expect("one collection");
    b.set_collections(none);
    assert!(b.view.is_empty(), "nothing ticked: an empty list");
    tick(&mut b, true);
    assert_eq!(titles(&b), ["Mine", "Gift"], "the key's tracks, not Other");
    assert_eq!(b.view[0], ids[0], "the library's copy of Mine");
    assert!(b.view[1] < 0, "Gift, read only from the key");
    tick(&mut b, false);
    assert!(b.view.is_empty(), "unticked: empty again");
}

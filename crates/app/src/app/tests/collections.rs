//! Collections through the whole app: the Collection entry's menu switches
//! them on and off and edits them, the settings keep them, and the lists
//! show only the active collections' tracks (playlists keep all of theirs).

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, Pos2, Rect};
use fades_library::NodeKind;

use super::cues::{click, frame_with, text_at, texts};
use super::layout::themed;
use super::{Harness, silent_wav};
use crate::collections::{CollectionAction, FIRST};

/// Two folders with a track each, and a track in neither: the first
/// collection holds Home's; `Gig` holds Gig's. Gig alone is on.
struct Setup {
    home: PathBuf,
    gig: PathBuf,
    /// Home's track, Gig's track, the loose track.
    tracks: [i64; 3],
}

fn setup(h: &mut Harness) -> Setup {
    let home = h.dir.join("Home");
    let gig = h.dir.join("Gig");
    let loose = h.dir.join("Loose");
    for dir in [&home, &gig, &loose] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let files = [
        silent_wav(&home, "Track Home"),
        silent_wav(&gig, "Track Gig"),
        silent_wav(&loose, "Track Loose"),
    ];
    let ids = h.app.browser.add_files(&files);
    h.app.set_music_folders(std::slice::from_ref(&home));
    h.app
        .apply_collection_action(CollectionAction::Create("Gig".into()));
    h.app
        .apply_collection_action(CollectionAction::AddFolder(1, gig.clone()));
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.until("the new folder's scan ends", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    Setup {
        home,
        gig,
        tracks: [ids[0], ids[1], ids[2]],
    }
}

fn members(h: &Harness) -> Option<HashSet<i64>> {
    h.app.browser.collection_members().cloned()
}

fn shown(h: &mut Harness) -> HashSet<i64> {
    h.app.browser.search_shown("").into_iter().collect()
}

fn active_names(h: &Harness) -> Vec<String> {
    let c = &h.app.settings.collections;
    c.active()
        .iter()
        .map(|&i| c.list()[i].name.clone())
        .collect()
}

#[test]
fn one_collection_shows_every_track_as_before() {
    let mut h = Harness::new("collections-one");
    let ids = h.tracks(&["A", "B"]);
    assert_eq!(active_names(&h), [FIRST]);
    assert_eq!(members(&h), None, "no filter");
    assert_eq!(shown(&mut h), ids.into_iter().collect());
}

#[test]
fn the_lists_show_the_tracks_of_every_collection_on() {
    let mut h = Harness::new("collections-toggle");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    assert_eq!(active_names(&h), ["Gig"]);
    assert_eq!(
        h.app.settings.collections.folders(),
        std::slice::from_ref(&s.gig)
    );
    assert_eq!(shown(&mut h), [gig].into(), "Gig: its folder only");

    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.frame();
    assert_eq!(active_names(&h), [FIRST, "Gig"]);
    assert_eq!(
        h.app.settings.collections.folders(),
        [s.home.clone(), s.gig.clone()],
        "both scanned, and saved for earlier versions"
    );
    assert_eq!(shown(&mut h), [home, gig, loose].into(), "the union");

    h.app.apply_collection_action(CollectionAction::Toggle(1));
    h.frame();
    assert_eq!(
        shown(&mut h),
        [home, loose].into(),
        "the first: its folder and the loose track"
    );
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    assert_eq!(
        active_names(&h),
        Vec::<String>::new(),
        "the last one goes too"
    );
}

#[test]
fn with_every_collection_off_no_track_shows_and_a_tick_brings_them_back() {
    let mut h = Harness::new("collections-none");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    h.app.apply_collection_action(CollectionAction::Toggle(1));
    h.frame();
    assert_eq!(active_names(&h), Vec::<String>::new(), "the last one goes");
    assert_eq!(members(&h), Some(HashSet::new()), "a filter of nothing");
    assert_eq!(shown(&mut h), HashSet::new());
    assert_eq!(h.app.browser.menu_tracks(None), Vec::<i64>::new());
    assert_eq!(h.app.settings.collections.folders(), Vec::<PathBuf>::new());
    assert_eq!(h.app.browser.collection_title(), "No collection");
    assert_eq!(h.app.settings.collections.target(), 0, "imports: the first");
    h.app.apply_collection_action(CollectionAction::Toggle(1));
    h.frame();
    assert_eq!(shown(&mut h), [gig].into(), "Gig is back");
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.app.apply_collection_action(CollectionAction::Toggle(1));
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.frame();
    assert_eq!(shown(&mut h), HashSet::new(), "none again");
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.frame();
    assert_eq!(shown(&mut h), [home, loose].into());
}

#[test]
fn a_folder_added_with_none_on_joins_the_first_collection_and_leaves_it_off() {
    let mut h = Harness::new("collections-none-add");
    setup(&mut h);
    h.app.apply_collection_action(CollectionAction::Toggle(1));
    let late = h.dir.join("Late");
    std::fs::create_dir_all(&late).unwrap();
    h.app.set_music_folders(std::slice::from_ref(&late));
    assert_eq!(active_names(&h), Vec::<String>::new(), "still none on");
    assert!(h.app.settings.collections.list()[0].folders.contains(&late));
}

#[test]
fn a_folder_added_in_folders_joins_the_collection_chosen() {
    let mut h = Harness::new("collections-add-folder");
    let s = setup(&mut h);
    let late = h.dir.join("Late");
    let early = h.dir.join("Early");
    for dir in [&late, &early] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let file = silent_wav(&late, "Track Late");
    h.app.browser.add_music_folders(vec![late.clone()]);
    let adding = h.app.browser.folders_adding().expect("the picker asks");
    assert_eq!(adding.to, 1, "the active collection is chosen first");
    h.app
        .browser
        .add_to_collection(1, std::slice::from_ref(&late));
    h.frame();
    let list = h.app.settings.collections.list();
    assert_eq!(list[1].folders, [s.gig.clone(), late.clone()]);
    assert_eq!(list[0].folders, std::slice::from_ref(&s.home));
    h.until("the folder is scanned", |app| {
        app.settings.folder_scans.contains_key(&late)
    });
    h.frame();
    let id = h
        .app
        .browser
        .library()
        .unwrap()
        .track_by_path(&file.to_string_lossy())
        .unwrap()
        .expect("its track joined")
        .id;
    assert!(members(&h).is_some_and(|m| m.contains(&id)), "in Gig");

    h.app
        .browser
        .add_to_collection(0, std::slice::from_ref(&early));
    h.frame();
    assert!(
        h.app.settings.collections.list()[0]
            .folders
            .contains(&early),
        "into a collection that is off"
    );
    assert!(!h.app.browser.shown_folders().contains(&early));
}

#[test]
fn with_one_collection_a_folder_added_joins_it_without_asking() {
    let mut h = Harness::new("collections-add-one");
    let dir = h.dir.join("Only");
    std::fs::create_dir_all(&dir).unwrap();
    h.app.browser.add_music_folders(vec![dir.clone()]);
    assert_eq!(h.app.browser.folders_adding(), None);
    h.frame();
    assert_eq!(h.app.settings.collections.folders(), [dir]);
}

#[test]
fn a_folder_moved_to_another_collection_takes_its_tracks() {
    let mut h = Harness::new("collections-move-folder");
    let s = setup(&mut h);
    let [_, gig, _] = s.tracks;
    assert_eq!(shown(&mut h), [gig].into());
    h.app.browser.move_folder(&s.gig, 0);
    h.frame();
    let list = h.app.settings.collections.list();
    assert_eq!(list[0].folders, [s.home.clone(), s.gig.clone()]);
    assert_eq!(list[1].folders, Vec::<PathBuf>::new());
    assert_eq!(shown(&mut h), HashSet::new(), "Gig holds nothing now");
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.app.apply_collection_action(CollectionAction::Toggle(1));
    h.frame();
    assert!(
        shown(&mut h).contains(&gig),
        "the track followed its folder"
    );

    let before = h.app.settings.collections.clone();
    h.app.browser.move_folder(&s.gig, 9);
    h.frame();
    assert_eq!(
        h.app.settings.collections, before,
        "never into no collection"
    );
}

#[test]
fn smartlists_match_in_the_active_collections_and_playlists_keep_all() {
    let mut h = Harness::new("collections-lists");
    let s = setup(&mut h);
    let lib = h.app.browser.library().unwrap();
    let playlist = lib
        .create_node(None, NodeKind::Playlist, "Every", None)
        .unwrap();
    lib.add_to_playlist(playlist, &s.tracks).unwrap();
    let smart = lib
        .create_node(None, NodeKind::Smartlist, "Unrated", Some("$RATING < 1"))
        .unwrap();
    h.app.browser.show_node(smart);
    let smart_shown: HashSet<i64> = h.app.browser.view_ids().iter().copied().collect();
    assert_eq!(smart_shown, [s.tracks[1]].into());
    h.app.browser.show_node(playlist);
    assert_eq!(h.app.browser.view_ids(), s.tracks, "the playlist whole");
}

#[test]
fn a_smartlist_can_filter_by_collection_even_when_it_is_switched_off() {
    let mut h = Harness::new("collections-smart-by-name");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    assert_eq!(active_names(&h), ["Gig"], "Collection is off");
    let lib = h.app.browser.library().unwrap();
    let mut make = |name: &str, query: &str| {
        lib.create_node(None, NodeKind::Smartlist, name, Some(query))
            .unwrap()
    };
    let first = make("First", r#"$COLLECTION == "Collection""#);
    let gigs = make("Gigs", r#"$COLLECTION == "gig""#);
    let not_gig = make("Not Gig", r#"$COLLECTION <> "Gig""#);
    let gone = make("Gone", r#"$COLLECTION == "Deleted""#);
    let not_gone = make("Not gone", r#"$COLLECTION <> "Deleted""#);
    let ids = |h: &mut Harness, list: i64| -> HashSet<i64> {
        h.app.browser.show_node(list);
        h.app.browser.view_ids().iter().copied().collect()
    };
    assert_eq!(
        ids(&mut h, first),
        [home, loose].into(),
        "the first collection's folders and the loose track, though it is off"
    );
    assert_eq!(ids(&mut h, gigs), [gig].into());
    assert_eq!(
        ids(&mut h, not_gig),
        HashSet::new(),
        "is not: the active collections' tracks that are not Gig's"
    );
    assert_eq!(ids(&mut h, gone), HashSet::new(), "a missing collection");
    assert_eq!(ids(&mut h, not_gone), [gig].into(), "is not a missing one");
}

#[test]
fn renaming_and_deleting_keep_every_track() {
    let mut h = Harness::new("collections-delete");
    let s = setup(&mut h);
    h.app
        .apply_collection_action(CollectionAction::Rename(1, FIRST.to_lowercase()));
    assert_eq!(active_names(&h), ["Gig"], "a name in use is refused");
    h.app
        .apply_collection_action(CollectionAction::Rename(1, "Club".into()));
    assert_eq!(active_names(&h), ["Club"]);

    h.app.apply_collection_action(CollectionAction::Delete(1));
    h.frame();
    assert_eq!(h.app.settings.collections.list().len(), 1);
    assert_eq!(active_names(&h), [FIRST], "the first is on");
    assert_eq!(members(&h), None, "alone again: every track");
    assert_eq!(shown(&mut h), s.tracks.into_iter().collect());
    assert!(
        h.app
            .browser
            .library()
            .unwrap()
            .track(s.tracks[1])
            .unwrap()
            .is_some(),
        "the deleted collection's track stays in the library"
    );
    h.app.apply_collection_action(CollectionAction::Delete(0));
    assert_eq!(h.app.settings.collections.list().len(), 1, "never the last");
}

#[test]
fn clearing_a_collection_removes_only_its_own_tracks() {
    let mut h = Harness::new("collections-clear");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.app.browser.clear_collection_of(1);
    h.until("Gig's track leaves the library", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    let lib = h.app.browser.library().unwrap();
    assert!(lib.track(gig).unwrap().is_none());
    assert!(lib.track(home).unwrap().is_some() && lib.track(loose).unwrap().is_some());
    assert!(s.gig.join("Track Gig.wav").exists(), "the file stays");
}

#[test]
fn the_name_dialog_says_why_a_name_is_refused() {
    let mut h = Harness::new("collections-name");
    h.app.browser.name_collection(None);
    let naming = h.app.browser.collection_naming().cloned().unwrap();
    h.app.browser.finish_naming(crate::browser::Naming {
        name: " collection ".into(),
        ..naming.clone()
    });
    let refused = h.app.browser.collection_naming().cloned().unwrap();
    assert_eq!(
        refused.error,
        Some(crate::collections::NameError::Taken.text())
    );
    h.app.browser.finish_naming(crate::browser::Naming {
        name: " Gig ".into(),
        ..naming
    });
    h.frame();
    assert_eq!(active_names(&h), [FIRST, "Gig"], "on beside the others");
}

/// The only text starting with `start` on screen.
fn only(shapes: &[egui::epaint::ClippedShape], h: &Harness, start: &str) -> Rect {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let found: Vec<Rect> = texts(shapes)
        .into_iter()
        .filter(|(t, r)| t.starts_with(start) && whole.contains(r.center()))
        .map(|(_, r)| r)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "{start}: {found:?} {:?}",
        texts(shapes)
            .iter()
            .map(|t| t.0.clone())
            .collect::<Vec<_>>()
    );
    found[0]
}

/// The text starting with `start` in the left pane, alone.
fn in_pane(shapes: &[egui::epaint::ClippedShape], h: &Harness, start: &str) -> Rect {
    let pane = Rect::from_min_max(
        Pos2::ZERO,
        Pos2::new(h.app.browser.kept_left_width(), h.screen.y),
    );
    let found: Vec<Rect> = texts(shapes)
        .into_iter()
        .filter(|(t, r)| t.starts_with(start) && pane.contains(r.center()))
        .map(|(_, r)| r)
        .collect();
    assert_eq!(found.len(), 1, "{start}: {found:?}");
    found[0]
}

/// The pane after a frame: Gig is on, the first collection is off.
fn pane(h: &mut Harness) -> Vec<egui::epaint::ClippedShape> {
    h.frame();
    frame_with(h, Vec::new())
}

/// The row of the collection `name` in the pane, checked ticked (`on`) or
/// not: an unticked row keeps its tick's room with the tick hidden.
fn row(h: &Harness, shapes: &[egui::epaint::ClippedShape], on: bool, name: &str) -> Rect {
    let text = format!("✓  {name}");
    let rect = only(shapes, h, &text);
    assert_eq!(tick_shown(shapes, &text), Some(on), "{name}'s tick");
    rect
}

/// Whether the tick of the row reading `text` shows (None: no such row).
pub(super) fn tick_shown(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<bool> {
    fn walk(shape: &egui::Shape, text: &str) -> Option<bool> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, text)),
            egui::Shape::Text(t) if t.galley.job.text == text => {
                let tick = t.galley.job.sections.first()?.format.color;
                Some(tick != egui::Color32::TRANSPARENT)
            }
            _ => None,
        }
    }
    shapes.iter().find_map(|s| walk(&s.shape, text))
}

/// One frame at `time` seconds with `events`, as a held press needs.
fn frame_at(
    h: &mut Harness,
    time: f64,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, h.screen)),
        time: Some(time),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    output.shapes
}

fn press(at: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Presses on `at` at `time`, holds until `held` seconds later, then lets go.
/// Returns what the frame after the release painted.
fn hold(h: &mut Harness, at: Pos2, time: f64, held: f64) -> Vec<egui::epaint::ClippedShape> {
    let primary = egui::PointerButton::Primary;
    frame_at(
        h,
        time,
        vec![egui::Event::PointerMoved(at), press(at, primary, true)],
    );
    frame_at(h, time + held, Vec::new());
    frame_at(h, time + held + 0.05, vec![press(at, primary, false)]);
    frame_at(h, time + held + 0.1, Vec::new())
}

/// Whether the manage menu of a local collection is painted.
fn manage_menu(shapes: &[egui::epaint::ClippedShape], h: &Harness) -> (bool, bool) {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let has = |t: &str| text_at(shapes, t, whole).len() == 1;
    (has("Rename…"), has("Delete collection…"))
}

#[test]
fn the_pane_lists_only_this_devices_collections_a_shared_one_marked() {
    let mut h = themed("collections-pane");
    setup(&mut h);
    let (_, _) = synced(&mut h);
    // Gig ticked in the pair with the iPad: marked as shared.
    let id = h.app.settings.collections.list()[1].id.clone();
    let sync = &mut h.app.settings.fades_sync;
    sync.devices.push(crate::sync_host::settings::SyncDevice {
        id: "PAD".to_owned(),
        ..Default::default()
    });
    *sync = sync.with_ticked(
        "PAD",
        &fades_syncdata::pair::collection_item(&id),
        true,
        "ME",
    );
    let gig = h
        .app
        .settings
        .collections
        .with_shares_marked(&[(id, vec!["PAD".to_owned()])].into());
    h.app.set_collections(gig.expect("shared"));
    let shapes = pane(&mut h);
    let first = row(&h, &shapes, false, FIRST);
    let gig = row(&h, &shapes, true, "Gig");
    let whole_pane = Rect::from_min_size(Pos2::ZERO, h.screen);
    assert!(
        text_at(&shapes, "Gig · shared", whole_pane).is_empty(),
        "an icon marks it, not a word"
    );
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    assert!(
        texts(&shapes).iter().all(|(t, _)| t != "COLLECTIONS"),
        "no separate header"
    );
    for gone in ["FROM OTHER DEVICES", "✓  MP3", "MP3"] {
        assert!(text_at(&shapes, gone, whole).is_empty(), "{gone}");
    }
    assert!(first.top() < gig.top());
}

#[test]
fn a_click_on_a_row_switches_the_collection_on_or_off() {
    let mut h = themed("collections-click");
    let s = setup(&mut h);
    synced(&mut h);
    let shapes = pane(&mut h);
    let first = row(&h, &shapes, false, FIRST);
    click(&mut h, first.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(active_names(&h), [FIRST, "Gig"]);
    assert_eq!(h.app.settings.collections.folders(), [s.home, s.gig]);
    let shapes = pane(&mut h);
    let first = row(&h, &shapes, true, FIRST);
    click(&mut h, first.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(active_names(&h), ["Gig"], "and off again");
}

#[test]
fn the_last_collection_on_can_be_switched_off_from_the_pane() {
    let mut h = themed("collections-last");
    setup(&mut h);
    let shapes = pane(&mut h);
    let gig = row(&h, &shapes, true, "Gig");
    click(&mut h, gig.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(active_names(&h), Vec::<String>::new());
    let shapes = pane(&mut h);
    row(&h, &shapes, false, "Gig");
}

#[test]
fn a_long_press_or_a_right_click_opens_the_manage_menu_and_toggles_nothing() {
    let mut h = themed("collections-long");
    setup(&mut h);
    let shapes = pane(&mut h);
    let first = row(&h, &shapes, false, FIRST);
    assert_eq!(manage_menu(&shapes, &h), (false, false));

    let shapes = hold(&mut h, first.center(), 100.0, 0.6);
    assert_eq!(
        manage_menu(&shapes, &h),
        (true, true),
        "after half a second"
    );
    assert_eq!(active_names(&h), ["Gig"], "the release is no click");
    let shapes = frame_with(&mut h, Vec::new());
    assert_eq!(manage_menu(&shapes, &h), (true, true), "and it stays open");

    let mut h = themed("collections-short");
    setup(&mut h);
    let shapes = pane(&mut h);
    let first = row(&h, &shapes, false, FIRST);
    let shapes = hold(&mut h, first.center(), 100.0, 0.2);
    assert_eq!(manage_menu(&shapes, &h), (false, false), "too short");
    assert_eq!(active_names(&h), [FIRST, "Gig"], "a click");

    let shapes = pane(&mut h);
    let gig = row(&h, &shapes, true, "Gig");
    click(&mut h, gig.center(), egui::PointerButton::Secondary);
    let shapes = frame_with(&mut h, Vec::new());
    assert_eq!(manage_menu(&shapes, &h), (true, true), "right click");
}

/// Whether the Collection row's manage menu is painted: its ticks, New
/// collection… and an Edit entry.
fn row_menu(shapes: &[egui::epaint::ClippedShape], h: &Harness) -> bool {
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    ["New collection…", "EDIT"]
        .iter()
        .all(|t| text_at(shapes, t, whole).len() == 1)
}

#[test]
fn a_long_press_or_a_right_click_on_the_collection_row_opens_the_manage_menu() {
    let mut h = themed("collections-row-menu");
    let s = setup(&mut h);
    let lib = h.app.browser.library().unwrap();
    let playlist = lib
        .create_node(None, NodeKind::Playlist, "Every", None)
        .unwrap();
    lib.add_to_playlist(playlist, &s.tracks).unwrap();
    h.app.browser.show_node(playlist);
    let shapes = pane(&mut h);
    let row = in_pane(&shapes, &h, "Collections");
    assert!(!row_menu(&shapes, &h));

    let shapes = hold(&mut h, row.center(), 100.0, 0.6);
    assert!(row_menu(&shapes, &h), "a long press");
    assert_eq!(
        h.app.browser.view_ids().len(),
        3,
        "the release selects nothing"
    );
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    for item in ["✓  Gig", "✓  Collection", "Gig"] {
        assert!(!text_at(&shapes, item, whole).is_empty(), "{item}");
    }

    let mut h = themed("collections-row-tap");
    let s = setup(&mut h);
    let lib = h.app.browser.library().unwrap();
    let playlist = lib
        .create_node(None, NodeKind::Playlist, "Every", None)
        .unwrap();
    lib.add_to_playlist(playlist, &s.tracks).unwrap();
    h.app.browser.show_node(playlist);
    let shapes = pane(&mut h);
    let row = in_pane(&shapes, &h, "Collections");
    click(&mut h, row.center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.browser.view_ids(), [s.tracks[1]], "a tap selects it");
    let shapes = frame_with(&mut h, Vec::new());
    assert!(!row_menu(&shapes, &h), "and opens no menu");

    click(&mut h, row.center(), egui::PointerButton::Secondary);
    let shapes = frame_with(&mut h, Vec::new());
    assert!(row_menu(&shapes, &h), "a right click");
}

#[test]
fn the_collection_row_menu_lists_no_other_devices_collection() {
    let mut h = themed("collections-row-synced");
    synced(&mut h);
    let shapes = pane(&mut h);
    let row = in_pane(&shapes, &h, "Collections");
    click(&mut h, row.center(), egui::PointerButton::Secondary);
    let shapes = frame_with(&mut h, Vec::new());
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    assert!(
        text_at(&shapes, "✓  MP3", whole).is_empty(),
        "pane and menu"
    );
    assert_eq!(
        text_at(&shapes, "FROM OTHER DEVICES", whole),
        Vec::<Rect>::new()
    );
}

#[test]
fn deleting_from_the_menu_asks_first_and_keeps_the_tracks() {
    let mut h = themed("collections-menu-delete");
    let s = setup(&mut h);
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let shapes = pane(&mut h);
    let gig = row(&h, &shapes, true, "Gig");
    click(&mut h, gig.center(), egui::PointerButton::Secondary);
    let shapes = frame_with(&mut h, Vec::new());
    let delete = text_at(&shapes, "Delete collection…", whole);
    click(&mut h, delete[0].center(), egui::PointerButton::Primary);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let said: Vec<String> = texts(&shapes).into_iter().map(|(t, _)| t).collect();
    assert!(
        said.iter()
            .any(|t| t.contains("delete the collection \"Gig\"")),
        "{said:?}"
    );
    assert_eq!(h.app.settings.collections.list().len(), 2, "not yet");
    let confirm = text_at(&shapes, "Delete", whole);
    click(&mut h, confirm[0].center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.settings.collections.list().len(), 1);
    let lib = h.app.browser.library().unwrap();
    assert!(s.tracks.iter().all(|&t| lib.track(t).unwrap().is_some()));
}

#[test]
fn analyze_export_and_reset_work_on_the_active_collections_tracks() {
    let mut h = Harness::new("collections-menu-tracks");
    let s = setup(&mut h);
    let [_, gig, _] = s.tracks;
    let lib = h.app.browser.library().unwrap();
    let playlist = lib
        .create_node(None, NodeKind::Playlist, "Every", None)
        .unwrap();
    lib.add_to_playlist(playlist, &s.tracks).unwrap();
    let smart = lib
        .create_node(None, NodeKind::Smartlist, "Unrated", Some("$RATING < 1"))
        .unwrap();
    h.app.browser.refresh();
    assert_eq!(h.app.browser.menu_tracks(None), [gig], "Collection: Gig's");
    assert_eq!(h.app.browser.menu_tracks(Some(smart)), [gig], "a smartlist");
    assert_eq!(
        h.app.browser.menu_tracks(Some(playlist)),
        s.tracks,
        "a playlist keeps all its own"
    );
}

/// Steady analysis for `tracks`: Next and Auto DJ can rank them.
fn analysed(h: &mut Harness, tracks: &[i64]) {
    let lib = h.app.browser.library().unwrap();
    for &id in tracks {
        lib.save_analysis(
            id,
            &fades_library::AnalysisUpdate {
                bpm: Some(120.0),
                grid_anchor_s: Some(0.0),
                musical_key: Some(1),
                key_text: Some("8A".into()),
                lufs: Some(-8.0),
                ..fades_library::AnalysisUpdate::default()
            },
        )
        .unwrap();
    }
    h.app.browser.refresh();
}

#[test]
fn next_and_auto_dj_pick_only_from_the_active_collections() {
    let mut h = Harness::new("collections-next");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    analysed(&mut h, &s.tracks);
    let ranked: HashSet<i64> = h
        .app
        .browser
        .ranking_after(home, Some(120.0))
        .into_iter()
        .collect();
    assert_eq!(
        ranked,
        [gig].into(),
        "the deck's track may come from anywhere"
    );

    h.app.browser.open_matching();
    h.frame();
    let next: HashSet<i64> = h.app.browser.view_ids().iter().copied().collect();
    assert_eq!(next, [gig].into(), "Next lists Gig's only");

    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.frame();
    let ranked: HashSet<i64> = h
        .app
        .browser
        .ranking_after(home, Some(120.0))
        .into_iter()
        .collect();
    assert_eq!(ranked, [gig, loose].into(), "both on: the union");
}

#[test]
fn clearing_keeps_a_track_loaded_on_a_deck() {
    let mut h = Harness::new("collections-clear-loaded");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    h.app.browser.set_loaded(vec![gig]);
    h.app.browser.clear_collection_of(1);
    h.until("the clearing ends", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    let lib = h.app.browser.library().unwrap();
    for id in [home, gig, loose] {
        assert!(lib.track(id).unwrap().is_some(), "track {id} stays");
    }
    assert!(crate::toast::showing(crate::toast::Kind::Warning, |t| {
        t.contains("loaded on a deck stay")
    }));
}

#[test]
fn the_first_collection_clears_its_loose_tracks_never_another_s() {
    let mut h = Harness::new("collections-clear-first");
    let s = setup(&mut h);
    let [home, gig, loose] = s.tracks;
    // Gig also holds Home's folder: Home's track is in both.
    h.app
        .apply_collection_action(CollectionAction::AddFolder(1, s.home.clone()));
    h.until("the scan ends", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.app.browser.clear_collection_of(0);
    h.until("the clearing ends", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    let lib = h.app.browser.library().unwrap();
    assert!(
        lib.track(loose).unwrap().is_none(),
        "in no folder: the first's"
    );
    assert!(lib.track(home).unwrap().is_some(), "Gig holds it too");
    assert!(lib.track(gig).unwrap().is_some());
}

#[test]
fn the_confirmations_name_the_collection() {
    let mut h = themed("collections-asks");
    setup(&mut h);
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    h.app.browser.ask_delete_collection(1);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let said: Vec<String> = texts(&shapes).into_iter().map(|(t, _)| t).collect();
    assert!(
        said.iter()
            .any(|t| t.contains("delete the collection \"Gig\"")
                && t.contains("no file and no track is deleted")),
        "{said:?}"
    );
    h.app.browser.ask_clear_collection(1);
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let said: Vec<String> = texts(&shapes).into_iter().map(|(t, _)| t).collect();
    assert!(
        said.iter()
            .any(|t| t.contains("tracks of the collection \"Gig\"")
                && t.contains("Tracks another collection holds stay")),
        "{said:?}"
    );
    assert_eq!(text_at(&shapes, "Clear", whole).len(), 1, "the red Clear");
}

#[test]
fn one_collection_clears_the_whole_library_only_with_the_decks_empty() {
    let mut h = Harness::new("collections-clear-one");
    let ids = h.tracks(&["A", "B"]);
    h.app.browser.set_loaded(vec![ids[0]]);
    h.app.browser.ask_clear_collection(0);
    assert!(crate::toast::showing(crate::toast::Kind::Warning, |t| {
        t == "Unload the decks before clearing the collection."
    }));
    h.app.browser.set_loaded(Vec::new());
    h.app.browser.clear_collection_of(0);
    h.until("the clearing ends", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    assert!(shown(&mut h).is_empty(), "alone, it holds every track");
}

#[test]
fn folders_come_into_use_only_with_their_collection_on() {
    let mut h = Harness::new("collections-folders");
    let s = setup(&mut h);
    assert_eq!(h.app.browser.shown_folders(), std::slice::from_ref(&s.gig));
    let late = h.dir.join("Late");
    std::fs::create_dir_all(&late).unwrap();
    silent_wav(&late, "Track Late");
    h.app
        .apply_collection_action(CollectionAction::AddFolder(0, late.clone()));
    h.until("no scan", |app| app.browser.running_tasks().is_empty());
    h.frame();
    assert_eq!(
        h.app.browser.shown_folders(),
        std::slice::from_ref(&s.gig),
        "a collection off: its folders stay out of FOLDERS"
    );
    assert_eq!(h.app.browser.search_shown("Track Late"), Vec::<i64>::new());
    assert!(
        h.app
            .browser
            .library()
            .unwrap()
            .tracks()
            .unwrap()
            .iter()
            .all(|t| !t.path.contains("Track Late")),
        "nor scanned"
    );

    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.until("the folders that came into use are scanned", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    assert_eq!(
        h.app.browser.shown_folders(),
        [s.home.clone(), late.clone(), s.gig.clone()]
    );
    assert_eq!(h.app.browser.search_shown("Track Late").len(), 1);

    h.app
        .apply_collection_action(CollectionAction::RemoveFolder(0, late.clone()));
    h.frame();
    assert_eq!(h.app.browser.shown_folders(), [s.home, s.gig]);
}

#[test]
fn the_active_collections_are_restored_at_start() {
    let (settings, rejected) = crate::Settings::from_json(
        r#"{"collections": {"list": [{"name": "Collection", "folders": ["/Music"]},
            {"name": "Gig", "folders": ["/Volumes/USB/Gig"]}], "active": 1}}"#,
    );
    assert_eq!(rejected, Vec::<String>::new());
    let (engine, _renderer) = fades_engine::Engine::offline(44_100);
    let mut app = crate::App::build(
        settings,
        Ok(engine),
        crate::kits::KitLibrary::none(),
        crate::browser::Browser::in_memory(),
        false,
    );
    assert_eq!(
        app.browser.shown_folders(),
        [PathBuf::from("/Volumes/USB/Gig")]
    );
    let dir = std::env::temp_dir().join(format!(
        "fades-app-collections-start-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let ids = app.browser.add_files(&[silent_wav(&dir, "Track Start")]);
    assert_eq!(
        app.browser.collection_members().cloned(),
        Some(HashSet::new()),
        "Gig alone: the loose track is the first collection's"
    );
    assert_eq!(app.browser.search_shown(""), Vec::<i64>::new());
    assert_eq!(ids.len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Three tracks the Mac sent as its collection "MP3", and one of this
/// device in no folder.
fn synced(h: &mut Harness) -> ([i64; 3], i64) {
    let dir = h.dir.join("Arrived");
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = ["One", "Two", "Three", "Own"]
        .iter()
        .map(|t| silent_wav(&dir, t))
        .collect();
    let ids = h.app.browser.add_files(&files);
    let sent = [ids[0], ids[1], ids[2]];
    h.app
        .browser
        .set_synced_collections([("MP3".to_owned(), sent.into())].into());
    h.frame();
    (sent, ids[3])
}

#[test]
fn a_synced_collection_lists_exactly_its_tracks_and_the_first_does_not_claim_them() {
    let mut h = Harness::new("collections-synced");
    let (sent, own) = synced(&mut h);
    assert_eq!(
        shown(&mut h),
        [sent[0], sent[1], sent[2], own].into(),
        "on beside the first"
    );
    h.app
        .apply_collection_action(CollectionAction::Create("Gig".into()));
    h.app.apply_collection_action(CollectionAction::Toggle(0));
    h.frame();
    assert_eq!(
        shown(&mut h),
        sent.into_iter().collect(),
        "MP3 alone, three tracks"
    );
}

#[test]
fn the_first_collection_can_go_when_a_synced_one_stays_and_no_track_goes() {
    let mut h = Harness::new("collections-synced-delete");
    let (sent, own) = synced(&mut h);
    h.app.apply_collection_action(CollectionAction::Delete(0));
    h.frame();
    assert_eq!(h.app.settings.collections.list(), []);
    assert_eq!(
        shown(&mut h),
        sent.into_iter().collect(),
        "the synced one shows its three"
    );
    assert_eq!(h.app.browser.view_ids().len(), 3);
    assert!(
        h.app
            .browser
            .library()
            .unwrap()
            .tracks()
            .unwrap()
            .iter()
            .any(|r| r.id == own)
    );
    h.app.apply_collection_action(CollectionAction::Delete(0));
    assert!(
        h.app.settings.collections.list().is_empty(),
        "nothing else to delete"
    );
}

#[test]
fn a_synced_collection_of_a_device_that_is_not_listed_is_not_shown() {
    let mut h = Harness::new("collections-synced-unlisted");
    let own = h.app.sync.borrow().device_id().expect("id");
    let other = fades_bep::DeviceId::from_bytes([7; 32]).to_string();
    let uid = "uid-stale";
    {
        let conn = h.app.browser.library().unwrap().sync_connection();
        fades_syncdata::db::install(conn).unwrap();
        conn.execute(
            "INSERT INTO tracks (path, uid, title) VALUES ('fades-sync:uid-stale', ?1, 'Elsewhere')",
            [uid],
        )
        .unwrap();
        let dir = fades_syncdata::shard::device_dir(&other);
        conn.execute(
            "INSERT INTO sync_collections (source, name, uid) VALUES (?1, 'Collection', ?2)",
            [dir.as_str(), uid],
        )
        .unwrap();
    }
    h.app.browser.refresh();
    assert!(
        h.app.browser.synced_collection_names().is_empty(),
        "the device is not in the list"
    );
    h.app.settings.fades_sync = h
        .app
        .settings
        .fades_sync
        .with_device(&other, own)
        .expect("added");
    h.frame();
    assert_eq!(h.app.browser.synced_collection_names(), ["Collection"]);
}

/// A smart list made for a folder of one device: the same tracks are filed
/// under other names here, and the list still finds them.
#[test]
fn a_file_path_list_shows_the_tracks_a_listed_device_has_in_that_folder() {
    let mut h = Harness::new("collections-places");
    let own = h.app.sync.borrow().device_id().expect("id");
    let other = fades_bep::DeviceId::from_bytes([7; 32]).to_string();
    let lib = h.app.browser.library().unwrap();
    let query = r#"$FILEPATH % "Ingrid""#;
    let list = lib
        .create_node(None, NodeKind::Smartlist, "Ingrid", Some(query))
        .unwrap();
    let conn = lib.sync_connection();
    fades_syncdata::db::install(conn).unwrap();
    conn.execute(
        "INSERT INTO tracks (path, uid, title) VALUES ('/pad/Rill/26 Molar.mp3', 'u1', 'Molar')",
        [],
    )
    .unwrap();
    let id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO sync_places (source, uid, place) VALUES (?1, 'u1', '(ingrid)/Molar.mp3')",
        [fades_syncdata::shard::device_dir(&other)],
    )
    .unwrap();
    h.app.browser.refresh();
    assert_eq!(h.app.browser.menu_tracks(Some(list)), Vec::<i64>::new());
    let sync = &h.app.settings.fades_sync;
    h.app.settings.fades_sync = sync.with_device(&other, own).expect("added");
    h.frame();
    assert_eq!(h.app.browser.menu_tracks(Some(list)), [id]);
}

/// The Collection node's row: its label, the arrow before it and the +
/// at the end of the pane (centres).
fn node_spots(h: &Harness, shapes: &[egui::epaint::ClippedShape]) -> (Pos2, Pos2, Pos2) {
    let label = in_pane(shapes, h, "Collections");
    let gap = crate::widgets::tree_arrow_centre_gap(h.ctx.global_style().spacing.indent);
    let arrow = Pos2::new(label.left() - gap, label.center().y);
    let plus = Pos2::new(h.app.browser.kept_left_width() - 14.0, label.center().y);
    (label.center(), arrow, plus)
}

/// Rows with an arrow (the Collection node, PLAYLISTS) and rows without one
/// (Loops, History) start their text at the same x.
#[test]
fn rows_with_and_without_an_arrow_start_their_text_alike() {
    let mut h = themed("collections-aligned");
    setup(&mut h);
    h.app.browser.fill_empty_items();
    let shapes = pane(&mut h);
    let node = in_pane(&shapes, &h, "Collections").left();
    let leaf = in_pane(&shapes, &h, "Loops").left();
    let history = in_pane(&shapes, &h, "History").left();
    let playlists = in_pane(&shapes, &h, "PLAYLISTS").left();
    assert!((node - leaf).abs() < 0.5, "node {node} loops {leaf}");
    assert!(
        (history - leaf).abs() < 0.5,
        "history {history} loops {leaf}"
    );
    assert!(
        (playlists - leaf).abs() < 0.5,
        "playlists {playlists} loops {leaf}"
    );
}

#[test]
fn the_collection_node_is_one_row_with_an_arrow_the_label_and_a_plus() {
    let mut h = themed("collections-node");
    setup(&mut h);
    h.app.browser.show_history(1);
    assert!(!h.app.browser.shows_collection());
    let shapes = pane(&mut h);
    let (label, arrow, plus) = node_spots(&h, &shapes);
    row(&h, &shapes, false, FIRST);

    click(&mut h, arrow, egui::PointerButton::Primary);
    let shapes = pane(&mut h);
    assert!(
        text_at(&shapes, "✓  Gig", Rect::from_min_size(Pos2::ZERO, h.screen)).is_empty(),
        "the arrow closes the list"
    );
    assert!(!h.app.browser.shows_collection(), "the arrow shows nothing");

    click(&mut h, label, egui::PointerButton::Primary);
    let shapes = pane(&mut h);
    assert!(h.app.browser.shows_collection());
    assert!(
        text_at(&shapes, "✓  Gig", Rect::from_min_size(Pos2::ZERO, h.screen)).is_empty(),
        "the label does not open the list"
    );

    click(&mut h, arrow, egui::PointerButton::Primary);
    let shapes = pane(&mut h);
    row(&h, &shapes, true, "Gig");

    assert!(h.app.browser.collection_naming().is_none());
    click(&mut h, plus, egui::PointerButton::Primary);
    h.frame();
    assert!(
        h.app.browser.collection_naming().is_some(),
        "the + asks for a name"
    );
    assert!(h.app.browser.shows_collection(), "the + keeps the source");
}

#[test]
fn clear_collection_from_its_question_removes_only_on_clear() {
    let mut h = themed("collections-clear-answer");
    let s = setup(&mut h);
    let [home, gig, _] = s.tracks;
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    for (answer, stays) in [("Cancel", true), ("Clear", false)] {
        h.app.browser.ask_clear_collection(1);
        h.frame();
        let shapes = frame_with(&mut h, Vec::new());
        let at = text_at(&shapes, answer, whole);
        click(&mut h, at[0].center(), egui::PointerButton::Primary);
        h.frame();
        h.until("the work ends", |app| {
            app.browser.running_tasks().is_empty()
        });
        h.frame();
        let lib = h.app.browser.library().unwrap();
        assert_eq!(lib.track(gig).unwrap().is_some(), stays, "{answer}");
        assert!(lib.track(home).unwrap().is_some(), "{answer}");
    }
    assert!(s.gig.join("Track Gig.wav").exists(), "the file stays");
}

#[test]
fn renaming_in_the_name_dialog_starts_from_the_name_and_may_keep_it() {
    let mut h = themed("collections-rename-dialog");
    setup(&mut h);
    h.app.browser.name_collection(Some(1));
    let naming = h.app.browser.collection_naming().cloned().unwrap();
    assert_eq!((naming.renaming, naming.name.as_str()), (Some(1), "Gig"));
    // The dialog's own button keeps the name and closes it.
    h.frame();
    let shapes = frame_with(&mut h, Vec::new());
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let rename = text_at(&shapes, "Rename", whole);
    click(&mut h, rename[0].center(), egui::PointerButton::Primary);
    h.frame();
    assert_eq!(h.app.browser.collection_naming(), None);
    assert_eq!(h.app.settings.collections.list()[1].name, "Gig");
    // Its own name in other capitals is not "taken".
    h.app.browser.finish_naming(crate::browser::Naming {
        name: "GIG".into(),
        ..naming.clone()
    });
    h.frame();
    assert_eq!(h.app.settings.collections.list()[1].name, "GIG");
    // Another collection's name is, and nothing changes.
    h.app.browser.finish_naming(crate::browser::Naming {
        name: FIRST.into(),
        ..naming
    });
    h.frame();
    assert!(
        h.app
            .browser
            .collection_naming()
            .is_some_and(|n| n.error.is_some())
    );
    assert_eq!(h.app.settings.collections.list()[1].name, "GIG");
}

use std::path::Path;

use super::files::{is_inside_other_app_data, subfolders};
use super::table::Pending;
use super::walk::{Fold, Group, Page, Stop};
use super::*;

fn browser(files: &[&str]) -> Browser {
    let mut b = Browser::with_library(Library::open_in_memory().map_err(|e| e.to_string()));
    if !files.is_empty() {
        let paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        assert_eq!(b.add_files(&paths).len(), files.len());
    }
    b
}

fn titles(b: &Browser) -> Vec<String> {
    b.view
        .iter()
        .map(|&id| b.row(id).unwrap().title.clone())
        .collect()
}

/// The lists the tree encoder stops at, without the group headers.
fn sources(b: &Browser) -> Vec<Source> {
    b.stops()
        .into_iter()
        .filter_map(|s| match s {
            Stop::Source(source) => Some(source),
            Stop::Group(_) | Stop::Next | Stop::Page(_) => None,
        })
        .collect()
}

#[test]
fn tree_encoder_stops_at_the_current_session_before_anything_played() {
    let mut b = browser(&["/m/A.mp3"]);
    assert!(
        !b.stops().contains(&Stop::Group(Group::Archive)),
        "no History while no session was ever played"
    );
    let now = fades_library::clock::LocalTime::now();
    b.library().unwrap().start_history_session(now).unwrap();
    b.refresh();
    assert!(
        !b.stops().contains(&Stop::Group(Group::History)),
        "inside History's fold, closed at first"
    );
    b.folds.insert(Fold::Group(Group::Archive), true);
    assert!(b.stops().contains(&Stop::Group(Group::History)));
    b.show(Source::Loops);
    b.move_source(1);
    assert_eq!(b.tree_cursor, Some(Group::Archive), "History's fold");
    b.move_source(1);
    assert_eq!(
        b.tree_cursor,
        Some(Group::History),
        "the current session in it"
    );
    b.toggle_tree_open();
    assert!(b.toggled.is_none(), "History does not open or close");
}

#[test]
fn tree_encoder_steps_through_the_tree_from_top_to_bottom() {
    let mut b = browser(&["/m/A.mp3"]);
    let lib = b.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Sets", None)
        .unwrap();
    let inner = lib
        .create_node(Some(folder), NodeKind::Playlist, "Inner", None)
        .unwrap();
    let top = lib
        .create_node(None, NodeKind::Playlist, "Top", None)
        .unwrap();
    b.refresh();
    b.fill_empty_items();
    b.folders = vec![PathBuf::from("/m")];
    b.current_history = Some(7);
    assert_eq!(
        b.stops(),
        [
            Stop::Next,
            Stop::Source(Source::Collection),
            Stop::Group(Group::Caption("collections")),
            Stop::Group(Group::SampleSets),
            Stop::Source(Source::Recordings),
            Stop::Page(Page::Sets),
            Stop::Source(Source::Loops),
            // History, folded: the current session is inside it.
            Stop::Group(Group::Archive),
            Stop::Group(Group::Caption("playlists")),
            Stop::Group(Group::Playlists(folder)),
            Stop::Source(Source::Node(inner)),
            Stop::Source(Source::Node(top)),
            Stop::Group(Group::Caption("folders")),
            Stop::Source(Source::Folder(PathBuf::from("/m"))),
            Stop::Page(Page::Tagging),
            Stop::Page(Page::Duplicates),
            Stop::Page(Page::Editor),
        ]
    );
    b.move_source(1);
    assert_eq!(
        b.tree_cursor,
        Some(Group::Caption("collections")),
        "the Collections category sits right below the Collection row"
    );
    b.move_source(1);
    assert_eq!(
        b.tree_cursor,
        Some(Group::SampleSets),
        "on the group header"
    );
    assert_eq!(b.source, Source::Collection, "the list shown stays");
    b.move_source(7);
    assert_eq!(b.source, Source::Node(inner));
    assert_eq!(b.tree_cursor, None);
    b.move_source(3);
    assert_eq!(
        b.source,
        Source::Folder(PathBuf::from("/m")),
        "the folders come before the pages"
    );
    b.move_source(9);
    assert!(b.editor_page.open, "clamped on the last page, the editor");
    b.move_source(-1);
    assert!(b.dupes.page && !b.editor_page.open, "one page at a time");
    b.move_source(-1);
    assert!(b.retag.page && !b.dupes.page);
    b.move_source(-1);
    assert!(!b.retag.page, "a source closes the page");
    b.move_source(-13);
    assert!(b.suggestions.open, "the top stop is the Next row");
    b.move_source(1);
    assert!(!b.suggestions.open);
    assert_eq!(b.source, Source::Collection);
}

#[test]
fn encoder_push_opens_and_closes_the_group_it_is_on() {
    let mut b = browser(&[]);
    let lib = b.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Sets", None)
        .unwrap();
    let inner = lib
        .create_node(Some(folder), NodeKind::Playlist, "Inner", None)
        .unwrap();
    let after = lib
        .create_node(None, NodeKind::Playlist, "After", None)
        .unwrap();
    b.refresh();
    b.set_hidden_nodes(&[
        TreeNode::SampleSets,
        TreeNode::Recordings,
        TreeNode::Sets,
        TreeNode::Loops,
        TreeNode::History,
    ]);
    assert!(
        sources(&b).contains(&Source::Node(inner)),
        "folders start open"
    );
    b.move_source(3);
    assert_eq!(b.tree_cursor, Some(Group::Playlists(folder)));
    b.toggle_tree_open();
    assert_eq!(sources(&b), [Source::Collection, Source::Node(after)]);
    assert_eq!(b.toggled, Some(Fold::Group(Group::Playlists(folder))));
    b.move_source(1);
    assert_eq!(
        b.source,
        Source::Node(after),
        "the closed folder is skipped"
    );
    b.move_source(-1);
    b.toggle_tree_open();
    b.move_source(1);
    assert_eq!(b.source, Source::Node(inner), "open again");
    b.toggle_tree_open();
    assert_eq!(
        sources(&b).len(),
        3,
        "a playlist neither opens nor closes anything"
    );
}

#[test]
fn encoder_push_opens_a_folder_so_the_tree_reaches_its_subfolders() {
    let root = std::env::temp_dir().join(format!("fades-tree-open-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    std::fs::create_dir_all(root.join("House/Deep")).unwrap();
    std::fs::create_dir_all(root.join("Techno")).unwrap();
    let mut b = browser(&[]);
    b.folders = vec![root.clone()];
    let folders = |b: &Browser| -> Vec<PathBuf> {
        sources(b)
            .into_iter()
            .filter_map(|s| match s {
                Source::Folder(dir) => Some(dir),
                _ => None,
            })
            .collect()
    };
    assert_eq!(folders(&b), std::slice::from_ref(&root), "closed at first");
    b.show(Source::Folder(root.clone()));
    b.toggle_tree_open();
    assert_eq!(
        folders(&b),
        [root.clone(), root.join("House"), root.join("Techno")]
    );
    b.move_source(1);
    b.toggle_tree_open();
    assert_eq!(folders(&b)[2], root.join("House/Deep"));
    b.move_source(2);
    assert_eq!(b.source, Source::Folder(root.join("Techno")));
    b.toggle_tree_open();
    assert_eq!(
        folders(&b).len(),
        4,
        "a folder without subfolders stays as it is"
    );
    b.move_source(-3);
    b.toggle_tree_open();
    assert_eq!(
        folders(&b),
        std::slice::from_ref(&root),
        "closing hides every level"
    );
    drop(std::fs::remove_dir_all(&root));
}

#[test]
fn hidden_nodes_leave_the_tree_and_the_encoder() {
    let mut b = browser(&["/m/A.mp3"]);
    b.fill_empty_items();
    b.show(Source::Loops);
    b.set_hidden_nodes(&[TreeNode::Loops, TreeNode::Music]);
    assert_eq!(b.source, Source::Collection, "the hidden list gives way");
    assert!(!b.shown(TreeNode::Loops) && b.shown(TreeNode::Recordings));
    assert!(b.favorite("$LOOPS").is_none(), "nor from a favourite slot");
    assert!(b.favorite("$RECORDER").is_some());
    assert_eq!(sources(&b), [Source::Collection, Source::Recordings]);
    b.show(Source::Recordings);
    b.set_hidden_nodes(&[TreeNode::Music]);
    assert_eq!(b.source, Source::Recordings, "a shown one stays");
    assert_eq!(TreeNode::of(&Source::Set(3)), Some(TreeNode::SampleSets));
    assert_eq!(
        TreeNode::of(&Source::External(Outside::Program(0), Vec::new())),
        Some(TreeNode::DjSoftware)
    );
    assert_eq!(TreeNode::of(&Source::Collection), None);
    assert_eq!(TreeNode::of(&Source::Node(1)), None);
}

#[test]
fn hiding_archive_leaves_the_current_history() {
    let mut b = browser(&["/m/A.mp3"]);
    b.current_history = Some(2);
    b.show(Source::History(2));
    b.set_hidden_nodes(&[TreeNode::Archive]);
    assert_eq!(b.source, Source::History(2), "the current session stays");
    b.set_hidden_nodes(&[]);
    b.show(Source::History(1));
    b.set_hidden_nodes(&[TreeNode::Archive]);
    assert_eq!(b.source, Source::Collection, "an archived one gives way");
}

#[test]
fn preparation_list_toggles_the_selected_track() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3"]);
    b.move_selection(1);
    let track = b.selected().unwrap();
    b.toggle_preparation();
    let prep = b
        .nodes
        .iter()
        .find(|n| n.name == PREPARATION)
        .map(|n| n.id)
        .expect("created on first use");
    assert_eq!(b.library().unwrap().node_tracks(prep).unwrap(), [track]);
    b.toggle_preparation();
    assert_eq!(
        b.library().unwrap().node_tracks(prep).unwrap(),
        Vec::<i64>::new()
    );
    b.show_preparation();
    assert_eq!(b.source, Source::Node(prep));
}

#[test]
fn adds_files_once_and_lists_them() {
    let mut b = browser(&["/m/Bob - Beta.mp3", "/m/Ann - Alpha.flac"]);
    assert_eq!(titles(&b), ["Beta", "Alpha"]);
    assert_eq!(b.row(b.view[0]).unwrap().artist, "Bob");
    let again = b.add_files(&[PathBuf::from("/m/Bob - Beta.mp3")]);
    assert_eq!(again, [b.view[0]], "same path, same id");
    assert_eq!(b.view.len(), 2);
}

#[test]
fn search_and_sort_shape_the_view() {
    let mut b = browser(&[
        "/m/Bob - Beta.mp3",
        "/m/Ann - Alpha.mp3",
        "/m/Cid - Gamma.mp3",
    ]);
    b.sort = vec![(BrowserColumn::Title, true)];
    b.recompute();
    assert_eq!(titles(&b), ["Alpha", "Beta", "Gamma"]);
    b.sort = vec![(BrowserColumn::Artist, false)];
    b.recompute();
    assert_eq!(titles(&b), ["Gamma", "Beta", "Alpha"]);
    b.search = "a".into();
    b.recompute();
    assert_eq!(b.view.len(), 3);
    b.search = "bob beta".into();
    b.recompute();
    assert_eq!(titles(&b), ["Beta"]);
}

#[test]
fn home_and_end_jump_to_the_ends() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3", "/m/C.mp3"]);
    b.move_selection(i32::MAX);
    assert_eq!(b.selected(), Some(b.view[2]), "End with nothing selected");
    b.move_selection(i32::MIN);
    assert_eq!(b.selected(), Some(b.view[0]));
    b.move_selection(i32::MAX);
    assert_eq!(b.selected(), Some(b.view[2]));
}

#[test]
fn selection_moves_and_clamps() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3", "/m/C.mp3"]);
    assert_eq!(b.selected(), None);
    b.move_selection(1);
    assert_eq!(b.selected(), Some(b.view[0]), "first move selects the top");
    b.move_selection(5);
    assert_eq!(b.selected(), Some(b.view[2]), "clamped at the bottom");
    b.move_selection(-1);
    assert_eq!(b.selected(), Some(b.view[1]), "negative moves up");
    b.move_selection(-9);
    assert_eq!(b.selected(), Some(b.view[0]));
}

fn music_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-browser-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(dir.join("Sets")).unwrap();
    std::fs::create_dir_all(dir.join(".cache")).unwrap();
    for f in [
        "Bob - Beta.mp3",
        "alpha.flac",
        "notes.txt",
        ".hidden.mp3",
        "Sets/x.wav",
    ] {
        std::fs::write(dir.join(f), b"").unwrap();
    }
    dir
}

#[test]
fn folders_list_audio_files_before_their_scan_lands() {
    let dir = music_dir("list");
    let mut b = browser(&[]);
    assert!(b.add_folder(dir.clone()).is_some());
    assert!(b.add_folder(dir.clone()).is_none(), "listed once");
    assert_eq!(titles(&b), ["alpha", "Beta"]);
    assert!(b.view.iter().all(|&id| id < 0), "not in the library yet");
    assert_eq!(b.rows.len(), 0);
    assert_eq!(b.row(b.view[1]).unwrap().artist, "Bob");
    assert_eq!(subfolders(&dir), [dir.join("Sets")]);
    b.search = "bob".into();
    b.recompute();
    assert_eq!(titles(&b), ["Beta"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn adding_a_folder_scans_it_at_once() {
    let dir = music_dir("added");
    let mut b = browser(&[]);
    assert!(b.add_folder(dir.clone()).is_some());
    assert!(b.scan.import.is_some(), "the scan starts with the add");
    for _ in 0..500 {
        b.continue_folder_import();
        if b.scan.import.is_none() && !b.rows.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(b.rows.len(), 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn music_folders_import_their_new_files() {
    let dir = music_dir("startup");
    let mut b = browser(&[]);
    b.folders = vec![dir.clone()];
    b.import_music_folders();
    for _ in 0..500 {
        b.continue_folder_import();
        if b.scan.import.is_none() && !b.rows.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(b.rows.len(), 3);
    b.import_music_folders();
    for _ in 0..200 {
        b.continue_folder_import();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(b.rows.len(), 3, "known files are not added again");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_imported_file_is_analysed_before_the_view_refreshes() {
    let mut b = browser(&[]);
    b.ctx = Some(egui::Context::default());
    b.analyze_imports = true;
    let lib = b.library().unwrap();
    let ids = [
        lib.add_file(Path::new("/m/a.mp3")).unwrap(),
        lib.add_file(Path::new("/m/b.mp3")).unwrap(),
    ];
    assert!(b.row(ids[0]).is_none(), "the view has not refreshed yet");
    b.analyse_imported(&ids);
    assert_eq!(b.analysis.total, 2);
}

#[test]
fn an_analysis_cut_short_goes_on_at_the_next_start() {
    let restart = |b: &mut Browser| {
        b.analysis = AnalysisQueue::default();
        b.analysis.hold.set(true);
        b.analysis_resumed = false;
        b.collect_analysis();
        b.analysis.total
    };
    let mut b = browser(&[]);
    b.ctx = Some(egui::Context::default());
    b.analysis.hold.set(true);
    let lib = b.library().unwrap();
    let ids = ["a", "b", "c"].map(|n| lib.add_file(Path::new(&format!("/m/{n}.mp3"))).unwrap());
    b.reanalyse_replaced(&ids);
    b.analysis.deliver(crate::analysis_queue::Done {
        track: ids[0],
        parts: Parts::default(),
        result: Err("cannot be read".to_owned()),
        overview: Vec::new(),
        sound: None,
        measures: Vec::new(),
        automatic: None,
    });
    b.collect_analysis();
    assert_eq!(restart(&mut b), 2, "not the one that is done");
    b.stop_analysis();
    assert_eq!(restart(&mut b), 0, "stopped: for good");
}

#[test]
fn loading_a_folder_file_imports_it() {
    let dir = music_dir("import");
    let mut b = browser(&[]);
    b.add_folder(dir.clone());
    let external = b.view[1];
    b.selection.select(1);
    let id = b.resolve(external).unwrap();
    assert!(id > 0);
    assert_eq!(b.selected(), Some(id), "selection follows the import");
    assert_eq!(b.rows.len(), 1);
    assert!(b.view.contains(&id), "the folder now shows the library row");
    assert_eq!(b.resolve(id), Some(id));
    b.set_folders(Vec::new());
    assert_eq!(
        b.source,
        Source::Collection,
        "removing the folder leaves it"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn history_lists_the_session_in_play_order() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3"]);
    let (a, bb) = (b.view[0], b.view[1]);
    let now = fades_library::clock::LocalTime::now();
    let lib = b.library().unwrap();
    let old = lib.start_history_session(now).unwrap();
    lib.add_history_entry(old, a, 0, now).unwrap();
    let session = lib.start_history_session(now).unwrap();
    lib.add_history_entry(session, bb, 1, now).unwrap();
    lib.add_history_entry(session, a, 0, now).unwrap();
    b.history_changed(session);
    assert_eq!(b.histories.len(), 2);
    b.show(Source::History(session));
    assert_eq!(b.view, [bb, a]);
    b.selection.select(0);
    b.apply(Pending::RemoveFromHistory(session));
    assert_eq!(b.view, [a], "deleting from the history keeps the track");
    assert_eq!(b.rows.len(), 2);
    b.library().unwrap().delete_history_session(old).unwrap();
    b.show(Source::History(old));
    b.refresh();
    assert_eq!(b.source, Source::Collection, "a deleted archive is left");
}

#[test]
fn playlist_edits_follow_the_rows_shown() {
    let mut b = browser(&["/m/Cid - C.mp3", "/m/Ann - A.mp3", "/m/Bob - B.mp3"]);
    let ids = b.view.clone();
    let lib = b.library().unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    lib.add_to_playlist(list, &ids).unwrap();
    b.refresh();
    b.show(Source::Node(list));
    b.sort = vec![(BrowserColumn::Title, true)];
    b.recompute();
    assert_eq!(titles(&b), ["A", "B", "C"]);
    b.selection.select(0);
    b.apply(Pending::RemoveFrom(list));
    assert_eq!(titles(&b), ["B", "C"]);
    b.apply(Pending::Consolidate(list));
    b.sort.clear();
    b.recompute();
    assert_eq!(titles(&b), ["B", "C"], "consolidated in the order shown");
    b.apply(Pending::MoveEntries(list, vec![1], 0));
    assert_eq!(titles(&b), ["C", "B"]);
    b.apply(Pending::Click(0, false, false));
    b.apply(Pending::Click(1, true, false));
    assert_eq!(b.selected_rows().len(), 2);
    b.apply(Pending::Rate(204));
    assert!(b.view.iter().all(|&id| b.row(id).unwrap().rating == 204));
}

#[test]
fn a_picked_rating_rates_the_tracks_it_names_alone() {
    let mut b = browser(&["/m/Ann - A.mp3", "/m/Bob - B.mp3", "/m/Cid - C.mp3"]);
    let ids = b.view.clone();
    b.apply(Pending::Click(0, false, false));
    b.apply(Pending::Click(2, true, false));
    assert_eq!(b.selected_rows().len(), 3);
    b.apply(Pending::RateTrack(vec![ids[1]], 153));
    let ratings: Vec<u8> = ids.iter().map(|&id| b.row(id).unwrap().rating).collect();
    assert_eq!(
        ratings,
        [0, 153, 0],
        "the rest of the selection is left alone"
    );
    assert_eq!(b.selected_rows().len(), 3);
    b.apply(Pending::RateTrack(vec![ids[1]], 0));
    assert_eq!(b.row(ids[1]).unwrap().rating, 0);
    let stored = b.library().unwrap().track(ids[1]).unwrap().unwrap();
    assert_eq!(stored.rating, 0, "written to the library");
}

#[test]
fn jumping_to_a_track_shows_and_selects_it() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3", "/m/C.mp3"]);
    let target = b.view[2];
    let list = b
        .library()
        .unwrap()
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    b.refresh();
    b.show(Source::Node(list));
    b.search = "zzz".into();
    b.jump_to_track(target);
    assert_eq!(b.source, Source::Collection);
    assert_eq!(b.selected(), Some(target));
}

#[test]
fn each_list_remembers_its_sorting() {
    let mut b = browser(&["/m/Bob - B.mp3", "/m/Ann - A.mp3"]);
    let list = b
        .library()
        .unwrap()
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    b.refresh();
    b.sort = vec![(BrowserColumn::Title, false)];
    b.remember_sorting();
    b.show(Source::Node(list));
    assert_eq!(b.sort, [], "the playlist has no sorting yet");
    b.show(Source::Collection);
    assert_eq!(b.sort, [(BrowserColumn::Title, false)]);
    assert_eq!(titles(&b), ["B", "A"]);
    assert_eq!(BrowserColumn::from_attribute(20), Some(BrowserColumn::Key));
}

#[test]
fn missing_library_is_harmless() {
    let mut b = Browser::with_library(Err("gone".into()));
    b.move_selection(1);
    assert_eq!(b.selected(), None);
    assert_eq!(b.add_files(&[PathBuf::from("/m/A.mp3")]), Vec::<i64>::new());
}

#[test]
fn protects_other_app_folder() {
    assert!(is_inside_other_app_data(Path::new(&format!(
        "/Users/x/{}/App 1.0/collection.nml",
        fades_formats::interop::DATA_DIR
    ))));
    assert!(!is_inside_other_app_data(Path::new("/tmp/collection.nml")));
}

#[test]
fn recordings_join_their_hidden_list_and_not_the_tree() {
    let mut b = browser(&["/m/A.mp3"]);
    b.add_recordings(&[PathBuf::from("/rec/Recording_2026-10-20_21h00m00s.wav")]);
    assert!(b.nodes.is_empty(), "the list is not a tree node");
    b.show(Source::Recordings);
    assert_eq!(titles(&b), ["Recording_2026-10-20_21h00m00s"]);
    assert_eq!(b.rows.len(), 2, "and the collection has it");
}

#[test]
fn saved_loops_join_the_loops_node_with_a_locked_beatgrid() {
    let mut b = browser(&["/m/A.mp3"]);
    let capture = b
        .add_sample(&PathBuf::from("/s/Kick 2026.wav"), 120.0, 2.0, None)
        .unwrap();
    let saved = b
        .add_sample(
            &PathBuf::from("/s/Loop Recorder.wav"),
            125.0,
            7.68,
            Some(0.0),
        )
        .unwrap();
    assert!(b.nodes.is_empty(), "the list is not a tree node");
    b.show(Source::Loops);
    assert_eq!(titles(&b), ["Kick 2026", "Loop Recorder"]);
    let row = b.library_track(saved).unwrap();
    assert_eq!((row.bpm, row.grid_anchor_s), (Some(125.0), Some(0.0)));
    assert!(row.locked, "analysis keeps the recorded tempo");
    let row = b.library_track(capture).unwrap();
    assert_eq!((row.grid_anchor_s, row.locked), (None, false));
    b.move_selection(1);
    b.apply(Pending::RemoveFrom(b.loops.unwrap()));
    assert_eq!(b.loop_tracks().len(), 1);
    assert_eq!(b.rows.len(), 3, "the collection keeps both");
}

#[test]
fn a_folder_becomes_a_playlist_of_its_own_files() {
    let dir = std::env::temp_dir().join(format!("fades-folder-list-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Sub")).unwrap();
    for f in ["A.mp3", "B.wav", "notes.txt", "Sub/C.mp3"] {
        std::fs::write(dir.join(f), b"").unwrap();
    }
    let mut b = browser(&[]);
    b.import_folder_as_playlist(&dir, "Gig").unwrap();
    assert!(matches!(b.source, Source::Node(_)), "the new list is shown");
    let mut shown = titles(&b);
    shown.sort();
    assert_eq!(shown, ["A", "B"], "audio files, not the subfolder's");
    assert!(b.import_folder_as_playlist(&dir, "_bad").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_dragged_node_moves_and_its_favorite_follows() {
    let mut b = browser(&[]);
    let lib = b.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Peak", None)
        .unwrap();
    b.refresh();
    b.favorites[5] = "$PLAYLIST/tPeak".to_owned();
    b.move_node(list, Some(folder));
    assert_eq!(b.favorites[5], "$PLAYLIST/tGigs/tPeak");
    b.move_node(folder, Some(folder));
    assert!(b.nodes.iter().any(|n| n.id == folder && n.parent.is_none()));
    b.move_node(list, None);
    assert_eq!(b.favorites[5], "$PLAYLIST/tPeak");
}

#[test]
fn load_next_steps_the_selection() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3", "/m/C.mp3"]);
    assert_eq!(b.step_selection(-1), None, "nothing before no selection");
    let first = b.step_selection(1).unwrap();
    assert_eq!(b.selected(), Some(first));
    let second = b.step_selection(1).unwrap();
    assert_ne!(first, second);
    assert_eq!(b.step_selection(-1), Some(first));
    b.step_selection(1);
    b.step_selection(1);
    assert_eq!(b.step_selection(1), None, "past the end");
    assert_eq!(b.selection.cursor(), Some(2), "the selection stays");
}

#[test]
fn saved_cues_reach_the_preview_column() {
    let mut b = browser(&["/m/A.mp3"]);
    let id = b.rows[0].id;
    let lib = b.library().unwrap();
    lib.save_analysis(
        id,
        &fades_library::AnalysisUpdate {
            duration_s: Some(100.0),
            ..fades_library::AnalysisUpdate::default()
        },
    )
    .unwrap();
    b.refresh();
    assert!(b.cue_marks(id).is_empty());
    let cue = fades_library::CuePoint {
        kind: fades_library::CuePoint::CUE,
        name: String::new(),
        start_s: 50.0,
        len_s: 0.0,
        hotcue: Some(0),
        display_order: 0,
        repeats: -1,
        color: None,
    };
    b.library().unwrap().save_cues(id, &[cue]).unwrap();
    assert!(b.cue_marks(id).is_empty(), "read once, until told");
    b.refresh_track(id);
    let marks = b.cue_marks(id);
    assert_eq!((marks.len(), marks[0].at), (1, 0.5));
}

#[test]
fn relocate_takes_the_only_free_match_and_offers_several() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3"]);
    let a = b
        .rows
        .iter()
        .find(|r| r.path.ends_with("A.mp3"))
        .unwrap()
        .id;
    let taken = PathBuf::from("/m/B.mp3");
    let (n, o) = (PathBuf::from("/n/A.mp3"), PathBuf::from("/o/A.mp3"));
    b.relocate_found(a, vec![taken.clone(), n.clone(), o.clone()]);
    assert_eq!(
        b.relocating,
        Some((a, vec![n.clone(), o])),
        "files in the library are left out"
    );
    b.relocating = None;
    b.relocate_found(a, vec![taken, n]);
    assert_eq!(b.relocating, None);
    assert_eq!(b.row(a).unwrap().path, "/n/A.mp3");
}

#[test]
fn list_edits_write_one_track_and_check_what_was_typed() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3"]);
    let (a, other) = (b.view[0], b.view[1]);
    b.selection.select(0);
    assert!(b.edit_selected());
    let mut edit = b.inline.clone().unwrap();
    assert_eq!((edit.id, edit.column), (a, BrowserColumn::Title));
    assert_eq!(edit.text, b.row(a).unwrap().title, "starts with the cell");
    edit.text = "New".into();
    b.commit_edit(&edit);
    assert_eq!(b.row(a).unwrap().title, "New");
    assert_ne!(b.row(other).unwrap().title, "New", "only that track");
    edit.text.clear();
    b.commit_edit(&edit);
    assert_eq!(b.row(a).unwrap().title, "New");
    assert!(b.message.take().is_some());
    b.inline = None;
    b.start_edit(a, BrowserColumn::Plays);
    let mut edit = b.inline.clone().unwrap();
    edit.text = "4".into();
    b.commit_edit(&edit);
    assert_eq!(b.row(a).unwrap().playcount, 4);
    edit.text = "-1".into();
    b.commit_edit(&edit);
    assert_eq!(b.row(a).unwrap().playcount, 4);
    b.inline = None;
    b.start_edit(a, BrowserColumn::Time);
    assert!(b.inline.is_none());
    b.selection.select_all(2);
    assert!(!b.edit_selected());
    b.selection.select(0);
    b.inplace_edit = false;
    assert!(!b.edit_selected());
    b.start_edit(a, BrowserColumn::Title);
    assert!(b.inline.is_none());
}

#[test]
fn a_sample_set_lists_its_tracks_and_is_deleted_after_asking() {
    use fades_formats::nml::{Location, SampleSet, SetCell};
    let mut b = browser(&["/m/A.wav", "/m/B.wav"]);
    let (a, bb) = (b.view[0], b.view[1]);
    let mut set = SampleSet {
        title: "Drums".to_owned(),
        ..SampleSet::default()
    };
    let at = |file: &str| Location {
        dir: "/:m/:".to_owned(),
        file: file.to_owned(),
        volume: String::new(),
        volume_id: None,
    };
    set.slots[0].cells = vec![SetCell::new(0, at("A.wav")), SetCell::new(1, at("B.wav"))];
    set.slots[1].cells = vec![SetCell::new(0, at("A.wav"))];
    let mut tracks = vec![None; 64];
    tracks[0] = Some(a);
    tracks[1] = Some(bb);
    tracks[16] = Some(a);
    let id = b.save_library_set(None, &set, &tracks).unwrap();
    assert_eq!(super::tree::set_label(&b.sets[0].set), "Drums (2)");
    b.show(Source::Set(id));
    assert_eq!(b.view, [a, bb], "each track once");
    assert_eq!(b.shown_set(), Some(id));
    b.answer(dialogs::BrowserAsk::DeleteSets(vec![id]));
    assert_eq!(b.sets, []);
    assert_eq!(b.source, Source::Collection, "the deleted set closes");
}

fn plain_wav(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("fades-browser-{name}-{}.wav", std::process::id()));
    let (rate, data) = (44_100u32, 44_100u32 * 4);
    let mut wav = Vec::new();
    for part in [
        &b"RIFF"[..],
        &(36 + data).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
    ] {
        wav.extend_from_slice(part);
    }
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    wav.resize(wav.len() + data as usize, 0);
    std::fs::write(&path, wav).unwrap();
    path
}

fn finish_rescan(b: &mut Browser) -> String {
    let start = std::time::Instant::now();
    while !b.rescan.is_idle() || b.rescan.total > 0 {
        b.collect_rescan();
        assert!(start.elapsed().as_secs() < 10, "rescan timed out");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    b.activity.entries().last().unwrap().text.clone()
}

#[test]
fn full_rescan_reads_every_file_and_quick_scan_only_the_modified() {
    let file = plain_wav("rescan");
    let mut b = browser(&[]);
    b.set_context(&egui::Context::default());
    let id = b.add_files(std::slice::from_ref(&file))[0];
    b.rescan(&[id], false);
    assert_eq!(
        finish_rescan(&mut b),
        "Rescan done: 1 read, 0 unchanged, 0 failed"
    );
    b.rescan(&[id], true);
    assert_eq!(
        finish_rescan(&mut b),
        "Rescan done: 0 read, 1 unchanged, 0 failed"
    );
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(later)
        .unwrap();
    b.rescan(&[id], true);
    assert_eq!(
        finish_rescan(&mut b),
        "Rescan done: 1 read, 0 unchanged, 0 failed"
    );
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn analyze_and_scan_ask_before_they_start() {
    let file = plain_wav("ask");
    let mut b = browser(&[]);
    b.set_context(&egui::Context::default());
    let id = b.add_files(std::slice::from_ref(&file))[0];
    b.ask_rescan(vec![id], true);
    assert!(b.ask.is_some(), "the scan asks first");
    assert!(
        b.rescan.is_idle() && b.rescan.total == 0,
        "nothing queued yet"
    );
    b.ask = None;
    b.answer(dialogs::BrowserAsk::Rescan(vec![id], true));
    assert_eq!(b.rescan.total, 1, "Yes queues it");
    b.ask_analyse(&[id]);
    assert!(b.ask.is_some(), "the analysis asks first");
    b.ask = None;
    let before = b.analysis.total;
    let result = b.with_lib(|lib| lib.save_analysis(id, &fades_library::AnalysisUpdate::default()));
    assert!(result.is_ok());
    b.refresh();
    b.answer(dialogs::BrowserAsk::Analyse(
        vec![id],
        analysis_scope::Scope::Outdated,
    ));
    assert_eq!(b.analysis.total, before, "an up to date track is skipped");
    b.answer(dialogs::BrowserAsk::Analyse(
        vec![id],
        analysis_scope::Scope::Missing,
    ));
    assert_eq!(b.analysis.total, before, "an analysed track is not missing");
    b.answer(dialogs::BrowserAsk::Analyse(
        vec![id],
        analysis_scope::Scope::All,
    ));
    assert_eq!(b.analysis.total, before + 1, "All redoes it");
    b.ask_analyse(&[]);
    b.ask_rescan(vec![-1], false);
    assert!(b.ask.is_none());
    finish_rescan(&mut b);
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn deleting_tracks_runs_in_steps_and_then_refreshes() {
    let files: Vec<String> = (0..120).map(|i| format!("/m/{i}.mp3")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut b = browser(&files);
    let ids: Vec<i64> = b.view.clone();
    b.delete_tracks(&ids[..100], false);
    assert_eq!(b.deletion.as_ref().map(|d| d.total), Some(100));
    assert_eq!(
        b.view.len(),
        120,
        "nothing is deleted before the queue runs"
    );
    while b.deletion.is_some() {
        b.collect_deletion();
    }
    assert_eq!(b.view.len(), 20);
    assert_eq!(b.running_tasks(), Vec::<&str>::new());
}

#[test]
fn a_folder_favorite_lists_the_tracks_of_its_lists_once() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3"]);
    let (a, c) = (b.view[0], b.view[1]);
    let lib = b.library().unwrap();
    let folder = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .unwrap();
    let one = lib
        .create_node(Some(folder), NodeKind::Playlist, "One", None)
        .unwrap();
    let two = lib
        .create_node(Some(folder), NodeKind::Playlist, "Two", None)
        .unwrap();
    lib.add_to_playlist(one, &[a]).unwrap();
    lib.add_to_playlist(two, &[a, c]).unwrap();
    b.refresh();
    let slot = b.favorite_slot(&Source::Node(folder)).unwrap();
    assert_eq!(slot, "$PLAYLIST/tGigs");
    b.show_favorite(&slot);
    assert_eq!(b.source, Source::Node(folder));
    assert_eq!(b.view.len(), 2);
    let collection = b.favorite_slot(&Source::Collection).unwrap();
    assert_eq!(b.favorite_label(&collection), "Collections");
    b.show_favorite(&collection);
    assert_eq!(b.source, Source::Collection);
}

#[test]
fn a_kept_search_shows_the_collection_searched() {
    let mut b = browser(&["/m/Alpha.mp3", "/m/Beta.mp3"]);
    b.favorites[4] = crate::favorites::search_slot("alpha");
    assert_eq!(b.favorite_label(&b.favorites[4].clone()), "🔍 alpha");
    b.show_favorite_slot(4);
    assert_eq!(b.source, Source::Collection);
    assert_eq!(titles(&b), vec!["Alpha".to_owned()]);
    assert!(b.favorite_shown(&b.favorites[4].clone()));
    assert!(
        !b.favorite_shown("$COLLECTION"),
        "the whole collection is not what shows"
    );
}

#[test]
fn next_can_be_kept_as_a_favorite_and_opens_the_suggestions() {
    let mut b = browser(&["/m/Alpha.mp3"]);
    b.favorites[6] = crate::favorites::NEXT_SLOT.to_owned();
    assert_eq!(b.favorite_label("$NEXT"), "✨ Next");
    assert!(!b.favorite_shown("$NEXT"));
    b.show_favorite_slot(6);
    assert!(b.suggestions.open, "the suggestions open");
    assert!(b.favorite_shown("$NEXT"));
    b.show_favorite_slot(6);
    assert!(b.suggestions.open, "a second click keeps them open");
    b.show(Source::Collection);
    assert!(!b.favorite_shown("$NEXT"), "another list closes them");
}

#[test]
fn picking_a_list_leaves_an_addon_page() {
    let mut b = browser(&[]);
    b.addon_page = Some(crate::addon::PageKey {
        addon: "probe".into(),
        page: "one".into(),
    });
    b.show(Source::Collection);
    assert_eq!(b.addon_page, None, "the track list comes back");
    assert_eq!(b.addon_place(), None);
}

#[test]
fn addon_entries_come_last_in_the_left_pane_after_their_icon() {
    struct Pages;
    impl crate::addon::Addon for Pages {
        fn name(&self) -> String {
            "probe".into()
        }
        fn pages(&self) -> Vec<crate::addon::Page> {
            vec![crate::addon::Page {
                id: "one".into(),
                title: "Probe page".into(),
                icon: Some(crate::addon::Icon::Drive),
                ..Default::default()
            }]
        }
    }
    crate::addon::register(vec![Box::new(Pages)]);
    let mut b = browser(&[]);
    let mut output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| b.tree(ui));
    output.textures_delta.clear();
    crate::addon::unregister_all();
    let texts: Vec<(String, egui::Pos2)> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
            _ => None,
        })
        .collect();
    let at = |name: &str| {
        texts
            .iter()
            .find(|(t, _)| t.contains(name))
            .map_or_else(|| panic!("no {name} in {texts:?}"), |&(_, pos)| pos)
    };
    let page = at("Probe page");
    let playlists = at("PLAYLISTS");
    assert!(playlists.y < page.y, "{texts:?}");
    let editor = at("Track Editor");
    assert!(page.y < editor.y, "the Track Editor comes last: {texts:?}");
    assert!(
        texts
            .iter()
            .all(|(t, pos)| t == "Probe page" || t == "Track Editor" || pos.y < page.y),
        "the page's entry is last but for the Track Editor: {texts:?}"
    );
    assert!(
        (page.x - at("Tagging").x).abs() < 0.5,
        "the icon stands before the title, as before every row's"
    );
}

#[test]
fn an_addon_picture_turns_blue_while_its_job_runs() {
    struct Pages(bool);
    impl crate::addon::Addon for Pages {
        fn name(&self) -> String {
            "probe".into()
        }
        fn pages(&self) -> Vec<crate::addon::Page> {
            vec![crate::addon::Page {
                id: "one".into(),
                title: "Probe page".into(),
                icon: Some(crate::addon::Icon::Drive),
                picture: crate::addon::Picture::new(2, vec![255; 4]),
                running: self.0,
                busy: self.0,
                ..Default::default()
            }]
        }
    }
    let ink = |running: bool| {
        crate::addon::register(vec![Box::new(Pages(running))]);
        let mut b = browser(&[]);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| b.tree(ui));
        output.textures_delta.clear();
        crate::addon::unregister_all();
        let tinted: Vec<egui::Color32> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    m.vertices.first().map(|v| v.color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(tinted.len(), 1, "the picture, in place of the icon");
        let theme = crate::theme::get(&ctx);
        let dots = output
            .shapes
            .iter()
            .filter(|s| {
                matches!(&s.shape, egui::Shape::Circle(c)
                    if c.fill == theme.accent_ink && c.radius >= 4.0)
            })
            .count();
        assert_eq!(dots, usize::from(running), "a dot one can see");
        (tinted[0], theme)
    };
    let (idle, theme) = ink(false);
    assert_ne!(idle, theme.accent_ink);
    let (running, theme) = ink(true);
    assert_eq!(running, theme.accent_ink);
}

#[test]
fn next_opens_once_and_stays_open() {
    let mut b = browser(&[]);
    b.open_matching();
    assert!(b.matching());
    b.open_matching();
    assert!(b.matching(), "opening again keeps it open");
    b.toggle_matching();
    assert!(!b.matching());
}

#[test]
fn the_next_entry_can_be_dragged_to_a_favorite() {
    let mut b = browser(&[]);
    let ctx = egui::Context::default();
    b.set_context(&ctx);
    let frame = |b: &mut Browser, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            events,
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            b.tree(ui);
            b.favorites_bar(ui, crate::favorites::SLOTS);
        });
        output.textures_delta.clear();
        output
    };
    let output = frame(&mut b, Vec::new());
    let slot = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "·" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("an empty favorite is drawn");
    let at = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text().contains("Next") => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("the Next entry is drawn");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut b, vec![egui::Event::PointerMoved(at)]);
    frame(&mut b, vec![button(true)]);
    for step in 1..=3 {
        let to = at + egui::vec2(12.0 * step as f32, 0.0);
        frame(&mut b, vec![egui::Event::PointerMoved(to)]);
    }
    assert!(
        egui::DragAndDrop::has_payload_of_type::<NextDrag>(&ctx),
        "dragging Next carries it"
    );
    frame(&mut b, vec![egui::Event::PointerMoved(slot)]);
    let release = egui::Event::PointerButton {
        pos: slot,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut b, vec![release]);
    frame(&mut b, Vec::new());
    assert!(
        b.favorites.iter().any(|f| f == crate::favorites::NEXT_SLOT),
        "dropped on a favorite, Next stays there: {:?}",
        b.favorites
    );
}

#[test]
fn the_x_in_the_search_field_clears_the_search_and_restores_the_list() {
    let mut b = browser(&["/m/A.mp3", "/m/B.mp3"]);
    let ctx = egui::Context::default();
    b.set_context(&ctx);
    let frame = |b: &mut Browser, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| b.search_box(ui));
        output.textures_delta.clear();
        output
    };
    let x_at = |output: &egui::FullOutput| {
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "✕" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
    };
    assert!(
        x_at(&frame(&mut b, Vec::new())).is_none(),
        "no x while empty"
    );
    b.search = "a".into();
    b.recompute();
    assert_eq!(b.view.len(), 1);
    let at = x_at(&frame(&mut b, Vec::new())).expect("the x shows while there is text");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut b, vec![egui::Event::PointerMoved(at)]);
    frame(&mut b, vec![button(true)]);
    frame(&mut b, vec![button(false)]);
    assert!(b.search.is_empty(), "a click on the x empties the search");
    assert_eq!(b.view.len(), 2, "and the full list is back");
    assert!(
        x_at(&frame(&mut b, Vec::new())).is_none(),
        "the x goes away"
    );
}

#[test]
fn an_ipads_favorites_bar_has_the_fold_first_and_in_next_cards_in_the_last_place() {
    let mut b = browser(&[]);
    let ctx = egui::Context::default();
    b.set_context(&ctx);
    b.set_ipad_bar(true);
    let texts = |b: &mut Browser, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            events,
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| b.favorites_bar(ui, 8));
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.visual_bounding_rect().center(),
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    b.favorites.iter_mut().for_each(String::clear);
    // Away from Next there are no matching cards: the place is a favorite's.
    if b.matching() {
        b.toggle_matching();
    }
    let elsewhere = texts(&mut b, Vec::new());
    assert!(elsewhere.iter().all(|(t, _)| t != "Cards"));
    assert_eq!(elsewhere.iter().filter(|(t, _)| t == "·").count(), 8);
    b.open_matching();
    let shown = texts(&mut b, Vec::new());
    assert_eq!(shown.iter().filter(|(t, _)| t == "·").count(), 7);
    let find = |label: &str| shown.iter().find(|(t, _)| t == label).map(|(_, c)| *c);
    let (fold, cards) = (find("<").expect("the fold"), find("Cards").expect("Cards"));
    assert!(
        shown
            .iter()
            .filter(|(t, c)| t == "·" && c.x < fold.x)
            .count()
            == 0,
        "the fold stands before the first favorite"
    );
    assert!(cards.x > fold.x);
    let press = |pressed| egui::Event::PointerButton {
        pos: cards,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    texts(&mut b, vec![egui::Event::PointerMoved(cards)]);
    texts(&mut b, vec![press(true)]);
    texts(&mut b, vec![press(false)]);
    assert!(b.take_cards_click());
    assert!(!b.take_cards_click());
}

#[test]
fn the_tree_encoder_opens_a_folded_sources_pane_and_it_folds_again() {
    let mut b = browser(&[]);
    b.set_phone(true);
    b.touch.sources_hidden = true;
    b.peek_sources();
    assert!(!b.touch.sources_hidden, "opened for the encoder");
    assert!(b.touch.peek_until.is_some());
    b.touch.peek_until = Some(std::time::Instant::now());
    b.touch.last_source = None;
    b.fold_sources_when_chosen();
    assert!(
        !b.touch.sources_hidden,
        "a source chosen by the encoder keeps it open"
    );
    b.toggle_sources();
    assert!(b.touch.peek_until.is_none(), "a tap takes over");
}

#[test]
fn the_sources_pane_is_kept_as_the_user_left_it() {
    let mut b = browser(&[]);
    b.set_phone(true);
    b.set_sources_hidden(true);
    b.fold_sources_when_chosen();
    assert!(b.sources_hidden(), "the first frame keeps the saved state");
    assert!(b.kept_sources_hidden());
    b.peek_sources();
    assert!(
        !b.sources_hidden() && b.kept_sources_hidden(),
        "a peek is not kept"
    );
}

#[test]
fn a_finger_dragging_sideways_in_the_list_scrolls_its_columns() {
    let mut b = browser(&[]);
    b.set_phone(true);
    b.touch.across.rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
    b.touch.across.most = 500.0;
    b.touch.across.offset = 100.0;
    let ctx = egui::Context::default();
    let frame = |events: Vec<egui::Event>| egui::RawInput {
        events,
        ..egui::RawInput::default()
    };
    let at = |x: f32| egui::pos2(x, 100.0);
    let press = egui::Event::PointerButton {
        pos: at(300.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    let mut first = ctx.run_ui(
        frame(vec![egui::Event::PointerMoved(at(300.0)), press]),
        |_| {},
    );
    first.textures_delta.clear();
    let mut second = ctx.run_ui(frame(vec![egui::Event::PointerMoved(at(250.0))]), |ui| {
        b.touch_scroll_across(ui.ctx());
    });
    second.textures_delta.clear();
    assert!(
        b.touch.across.offset > 100.0,
        "dragged left: the columns move right"
    );
    // A drag that starts on the header is the header's: it resizes or moves a column.
    b.touch.across.offset = 100.0;
    let header = |x: f32| egui::pos2(x, 10.0);
    let mut third = ctx.run_ui(
        frame(vec![
            egui::Event::PointerButton {
                pos: header(250.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerMoved(header(250.0)),
            egui::Event::PointerButton {
                pos: header(250.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]),
        |_| {},
    );
    third.textures_delta.clear();
    let mut fourth = ctx.run_ui(
        frame(vec![egui::Event::PointerMoved(header(200.0))]),
        |ui| {
            b.touch_scroll_across(ui.ctx());
        },
    );
    fourth.textures_delta.clear();
    assert!(
        (b.touch.across.offset - 100.0).abs() < f32::EPSILON,
        "the header is left alone"
    );
}

#[test]
fn only_one_entry_of_the_pane_is_lit_and_a_source_row_closes_next() {
    use super::lit::Lit;
    let mut b = browser(&["/m/A.mp3"]);
    b.show(Source::Recordings);
    assert_eq!(b.lit_source(), Some(&Source::Recordings));
    b.toggle_matching();
    assert_eq!(b.lit(), Lit::Next);
    assert_eq!(b.lit_source(), None, "with Next open no source row is lit");
    b.show(Source::Loops);
    assert_eq!(b.lit(), Lit::Source, "a source row closes Next");
    assert_eq!(b.lit_source(), Some(&Source::Loops));
    b.retag.page = true;
    assert_eq!(b.lit(), Lit::Tagging);
    assert_eq!(b.lit_source(), None, "a page lights its own entry only");
}

#[test]
fn the_archive_groups_thirty_sessions_by_month_and_year_newest_open() {
    use super::archive_groups::Key;
    use fades_library::clock::LocalTime;
    let mut b = browser(&["/m/A.mp3"]);
    let year = LocalTime::now().year;
    let at = |year, month, day| LocalTime {
        year,
        month,
        day,
        seconds: 3600,
    };
    let lib = b.library().unwrap();
    // 14 in December (split into weeks), 10 in November, 6 in March a year ago.
    let mut ids = Vec::new();
    for (y, m, count) in [(year - 1, 3, 6), (year, 11, 10), (year, 12, 14)] {
        for d in 1..=count {
            ids.push(lib.start_history_session(at(y, m, d)).unwrap());
        }
    }
    let current = lib.start_history_session(at(year, 12, 28)).unwrap();
    b.history_changed(current);
    let tree = b.archive_branches();
    let keys: Vec<Key> = tree.iter().map(|g| g.key).collect();
    assert_eq!(
        keys,
        [
            Key::Month(year, 12),
            Key::Month(year, 11),
            Key::Year(year - 1)
        ]
    );
    assert!(tree[0].groups.len() >= 2, "a month of 14 splits into weeks");
    assert_eq!(tree[0].count(), 14);
    assert_eq!(tree[1].items.len(), 10);
    assert_eq!(tree[2].count(), 6);
    let newest = tree[0].groups[0].items[0];
    assert_eq!(newest, ids[ids.len() - 1], "newest first");
    // Closed archive: nothing below it; opened: the newest group is open and the
    // older ones are closed.
    assert!(
        !b.stops()
            .contains(&Stop::Group(Group::ArchiveBranch(keys[0])))
    );
    b.folds.insert(Fold::Group(Group::Archive), true);
    let stops = b.stops();
    assert!(stops.contains(&Stop::Group(Group::ArchiveBranch(keys[1]))));
    assert!(
        stops.contains(&Stop::Source(Source::History(newest))),
        "the newest group is open"
    );
    assert!(
        !stops.contains(&Stop::Source(Source::History(tree[1].items[0]))),
        "an older one is closed"
    );
    b.show(Source::History(tree[1].items[0]));
    assert_eq!(b.source, Source::History(tree[1].items[0]));
}

#[test]
fn a_load_without_a_deck_takes_a_stopped_one_then_one_that_is_not_heard() {
    let on = |decks: &[usize]| std::array::from_fn(|d| decks.contains(&d));
    assert_eq!(free_deck(4, on(&[0]), on(&[])), 1, "stopped before silent");
    assert_eq!(
        free_deck(2, on(&[0, 1]), on(&[0])),
        1,
        "B has its fader down"
    );
    assert_eq!(free_deck(2, on(&[0, 1]), on(&[0, 1])), 0, "refused there");
}

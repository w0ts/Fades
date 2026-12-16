use super::*;
use crate::addon::library::CuePoint;

/// Every track of `lib`: the membership of collections that hold them all.
fn everything(lib: &Library) -> HashSet<i64> {
    lib.tracks().expect("tracks").iter().map(|r| r.id).collect()
}

fn library(dir: &Path) -> (Library, Vec<i64>) {
    let mut lib = Library::open_in_memory().expect("library");
    let ids = ["a.mp3", "b.mp3", "c.mp3"]
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::write(&path, b"x").expect("write");
            lib.add_file(&path).expect("add")
        })
        .collect();
    (lib, ids)
}

#[test]
fn playlists_are_listed_in_tree_order_and_collected_once() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut lib, ids) = library(dir.path());
    let gigs = lib
        .create_node(None, NodeKind::Folder, "Gigs", None)
        .expect("folder");
    let set = lib
        .create_node(Some(gigs), NodeKind::Playlist, "Set", None)
        .expect("list");
    let warm = lib
        .create_node(None, NodeKind::Playlist, "Warm up", None)
        .expect("list");
    lib.create_node(None, NodeKind::Playlist, "Empty", None)
        .expect("list");
    lib.add_to_playlist(set, &[ids[1], ids[0]]).expect("add");
    lib.add_to_playlist(warm, &[ids[0], ids[2]]).expect("add");
    lib.save_cues(
        ids[0],
        &[CuePoint {
            kind: CuePoint::CUE,
            name: String::new(),
            start_s: 1.5,
            len_s: 0.0,
            hotcue: Some(0),
            display_order: 0,
            repeats: -1,
            color: None,
        }],
    )
    .expect("cues");
    let lists = list_playlists(&lib).expect("lists");
    let labels: Vec<String> = lists.iter().map(|l| l.label(None)).collect();
    assert_eq!(labels, ["Gigs / Set   (2 tracks)", "Warm up   (2 tracks)"]);
    let only_a: HashSet<i64> = [ids[0]].into();
    assert_eq!(lists[1].label(Some(&only_a)), "Warm up   (1 tracks)");
    assert_eq!(lists[0].key.folders, ["Gigs"]);
    let got = collect(&lib, &lists, &everything(&lib)).expect("collect");
    assert_eq!(got.tracks.len(), 3, "a track in two lists is exported once");
    assert_eq!(got.playlists[0].1, [0, 1]);
    assert_eq!(got.playlists[1].1, [1, 2]);
    assert_eq!(got.tracks[1].cues.len(), 1);
    let all = collect(&lib, &[], &everything(&lib)).expect("all");
    assert_eq!((all.tracks.len(), all.playlists.len()), (3, 0));
}

#[test]
fn remembered_choices_read_field_by_field() {
    assert_eq!(Remembered::read_carrying("nope", ""), Remembered::default());
    let r = Remembered {
        playlists: vec!["Gigs / Set".into()],
        collections: Some(vec!["id-mp3".into()]),
        destination: "/Volumes/STICK".into(),
        dates: crate::usb_export::dates::DateLists {
            released_months: 6,
            ..crate::usb_export::dates::DateLists::default()
        },
        engine: false,
    };
    assert_eq!(Remembered::read_carrying(&r.write(), ""), r);
    assert_eq!(
        Remembered::read_carrying(r#"{"playlists": [1, "x"]}"#, "").playlists,
        ["x"]
    );
}

#[test]
fn usb_the_engine_library_is_on_unless_turned_off() {
    assert!(Remembered::default().engine);
    assert!(Remembered::read_carrying(r#"{"destination": "/Volumes/X"}"#, "").engine);
    assert!(Remembered::read_carrying(r#"{"engine": "no"}"#, "").engine);
    assert!(!Remembered::read_carrying(r#"{"engine": false}"#, "").engine);
}

#[test]
fn the_apps_earlier_date_choices_carry_over_until_the_page_has_its_own() {
    let app =
        r#"{"deck_count": 4, "date_lists": {"imported_months": 12, "imported_prefix": "in-"}}"#;
    let carried = Remembered::read_carrying(r#"{"destination": "/Volumes/X"}"#, app);
    assert_eq!(carried.destination, "/Volumes/X");
    assert_eq!(carried.dates.imported_months, 12);
    assert_eq!(carried.dates.imported_prefix, "in-");
    assert_eq!(carried.dates.released_prefix, "released-");
    let own = Remembered::read_carrying(
        &carried.write(),
        r#"{"date_lists": {"imported_months": 3}}"#,
    );
    assert_eq!(own.dates.imported_months, 12, "the page's own choices win");
    assert_eq!(
        Remembered::read_carrying("", "not json").dates,
        crate::usb_export::dates::DateLists::default()
    );
}

#[test]
fn the_export_adds_date_playlists_of_the_tracks_going_out() {
    let dir = tempfile::tempdir().expect("dir");
    let (lib, _) = library(dir.path());
    let all = collect(&lib, &[], &everything(&lib)).expect("all");
    assert_eq!(all.dates.len(), all.tracks.len());
    assert!(
        all.dates.iter().all(|d| d.imported.is_some()),
        "tracks added today"
    );
    let with = all.with_date_playlists(&crate::usb_export::dates::DateLists::default());
    assert_eq!(with.playlists.len(), 1, "one window: this quarter");
    assert_eq!(with.playlists[0].0.folders, ["Dates", "Imported"]);
    assert_eq!(with.playlists[0].1.len(), 3);
    let off = crate::usb_export::dates::DateLists {
        imported_months: 0,
        ..crate::usb_export::dates::DateLists::default()
    };
    let none = collect(&lib, &[], &everything(&lib))
        .expect("all")
        .with_date_playlists(&off);
    assert_eq!(none.playlists, Vec::new());
}

#[test]
fn usb_collect_keeps_only_the_ticked_collections_tracks() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut lib, ids) = library(dir.path());
    let set = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .expect("list");
    let warm = lib
        .create_node(None, NodeKind::Playlist, "Warm up", None)
        .expect("list");
    lib.add_to_playlist(set, &[ids[0], ids[1], ids[2]])
        .expect("add");
    lib.add_to_playlist(warm, &[ids[1]]).expect("add");
    let lists = list_playlists(&lib).expect("lists");
    let members: HashSet<i64> = [ids[0], ids[2]].into();
    let got = collect(&lib, &lists, &members).expect("collect");
    assert_eq!(got.tracks.len(), 2, "the track outside them stays home");
    assert_eq!(
        got.playlists.len(),
        1,
        "a playlist left empty is not written"
    );
    assert_eq!(got.playlists[0].0.name, "Set");
    assert_eq!(got.playlists[0].1, [0, 1]);
    assert_eq!(got.skipped, 0, "left out by choice, not skipped");
    let all = collect(&lib, &[], &members).expect("all");
    assert_eq!((all.tracks.len(), all.playlists.len()), (2, 0));
    assert!(all.tracks.iter().all(|t| !t.path.ends_with("b.mp3")));
    let dated = all.with_date_playlists(&crate::usb_export::dates::DateLists::default());
    assert_eq!(dated.playlists[0].1.len(), 2, "the date playlists follow");
    let nothing = collect(&lib, &lists, &HashSet::new()).expect("none");
    assert_eq!((nothing.tracks.len(), nothing.playlists.len()), (0, 0));
}

fn info(id: &str, name: &str, active: bool) -> CollectionInfo {
    CollectionInfo {
        id: id.into(),
        name: name.into(),
        active,
    }
}

#[test]
fn usb_collections_follow_the_library_until_a_choice_is_kept() {
    let known = [
        info("a", "Collection", false),
        info("b", "MP3", true),
        info("c", "Tracks", true),
    ];
    assert_eq!(picked_collections(None, &known), ["b", "c"]);
    let kept = ["c".to_owned(), "gone".to_owned(), "a".to_owned()];
    assert_eq!(
        picked_collections(Some(&kept), &known),
        ["a", "c"],
        "an id no longer known is dropped; the app's order"
    );
    assert_eq!(picked_collections(Some(&[]), &known), Vec::<String>::new());
}

#[test]
fn usb_remembered_collections_round_trip_and_older_documents_have_none() {
    let older = r#"{"playlists": ["Set"], "destination": "/Volumes/X"}"#;
    let read = Remembered::read_carrying(older, "");
    assert_eq!(read.collections, None, "nothing chosen yet");
    assert_eq!(read.playlists, ["Set"]);
    assert_eq!(Remembered::read_carrying(&read.write(), ""), read);
    let none = Remembered {
        collections: Some(Vec::new()),
        ..read
    };
    assert_eq!(
        Remembered::read_carrying(&none.write(), "").collections,
        Some(Vec::new())
    );
    assert_eq!(
        Remembered::read_carrying(r#"{"collections": [2, "b"]}"#, "").collections,
        Some(vec!["b".to_owned()])
    );
    assert_eq!(
        Remembered::read_carrying(r#"{"collections": "b"}"#, "").collections,
        None
    );
}

#[test]
fn usb_summary_names_the_collections() {
    assert_eq!(
        from_collections(&["MP3".into(), "Tracks".into()]),
        "From the collections MP3, Tracks."
    );
    assert_eq!(
        from_collections(&["MP3".into()]),
        "From the collection MP3."
    );
}

/// The app as the export page sees it: its library, and nothing else.
struct LibraryHost(Library);

impl crate::addon::Host for LibraryHost {
    fn library(&mut self) -> Option<&mut Library> {
        Some(&mut self.0)
    }
    fn selected_track(&self) -> Option<i64> {
        None
    }
    fn loaded_tracks(&self) -> Vec<i64> {
        Vec::new()
    }
    fn track_changed(&mut self, _: i64) {}
    fn audio_replaced(&mut self, _: &[i64]) {}
    fn library_changed(&mut self) {}
    fn notify(&mut self, _: &str) {}
    fn preview(&mut self, _: crate::addon::engine::DeckCommand) {}
    fn preview_state(&mut self) -> crate::addon::engine::DeckState {
        crate::addon::engine::DeckState::default()
    }
    fn row_height(&self) -> f32 {
        24.0
    }
    fn search(&self) -> &'static str {
        ""
    }
    fn check_for_updates(&mut self) {}
    fn collections(&self) -> Vec<CollectionInfo> {
        Vec::new()
    }
    fn collection_members(&self, _: &[String]) -> HashSet<i64> {
        HashSet::new()
    }
}

#[test]
fn usb_export_writes_what_next_ranks_on_beside_the_tracks() {
    use crate::addon::Host as _;
    use crate::addon::library::drive_analysis;
    use fades_usb::track::device_track_from;

    let dir = tempfile::tempdir().expect("dir");
    let (mut lib, ids) = library(dir.path());
    lib.save_measures(ids[0], "signal", &[("melodic", 0.4)])
        .expect("measures");
    let collected = collect(&lib, &[], &everything(&lib)).expect("collect");
    assert_eq!(collected.ids, ids, "alongside the tracks");
    let mut host = LibraryHost(lib);
    let analyses = collected.analyses(&host.drive_analysis(&collected.ids));
    assert_eq!(analyses.len(), 3);

    // The tracks as the export placed them on the key.
    let key = tempfile::tempdir().expect("key");
    std::fs::create_dir_all(key.path().join("Contents")).expect("contents");
    let tracks: Vec<_> = collected
        .tracks
        .iter()
        .map(|t| {
            let mut d = device_track_from(t, 0.0);
            let name = d
                .source
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            std::fs::write(key.path().join("Contents").join(&name), b"x").expect("copy");
            d.device_path = format!("/Contents/{name}");
            d
        })
        .collect();
    assert_eq!(
        fades_usb::drive_file::write(key.path(), &tracks, &analyses),
        Ok(3)
    );
    let read = drive_analysis::read_trusted(key.path())
        .expect("read")
        .expect("written");
    let a = read
        .entries
        .iter()
        .find(|e| e.path == "Contents/a.mp3")
        .expect("a.mp3 on the key");
    let melodic = a.analysis.measures.iter().find(|(n, _)| n == "melodic");
    assert!(
        melodic.is_some_and(|(_, v)| (v - 0.4).abs() < 1e-6),
        "kept as a 32-bit number: {melodic:?}"
    );
}

/// Opt-in, on a copy of a real library: exports one playlist into a folder,
/// as the page does, Engine library included, to open it in other software.
/// `FADES_USB_LIBRARY` (a copy of the library file), `FADES_USB_PLAYLIST`
/// (its display name), `FADES_USB_TO` (an empty folder), `FADES_USB_SEED`
/// (the folder holding the export seed).
#[test]
#[ignore = "real data: FADES_USB_LIBRARY, FADES_USB_PLAYLIST, FADES_USB_TO, FADES_USB_SEED"]
fn export_a_real_playlist_to_a_folder() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} not set"));
    let lib = Library::open(Path::new(&var("FADES_USB_LIBRARY"))).expect("library");
    let wanted = var("FADES_USB_PLAYLIST");
    let lists = list_playlists(&lib).expect("playlists");
    let names: Vec<String> = lists.iter().map(|l| l.display.clone()).collect();
    let chosen: Vec<ListEntry> = lists.into_iter().filter(|l| l.display == wanted).collect();
    assert!(!chosen.is_empty(), "no playlist called {wanted}: {names:?}");
    let collected = collect(&lib, &chosen, &everything(&lib)).expect("collect");
    let tracks = collected
        .tracks
        .iter()
        .map(|t| fades_usb::track::device_track_from(t, 0.0))
        .collect();
    let seed = fades_usb::seed_file::find_seed(Path::new(&var("FADES_USB_SEED"))).expect("seed");
    let job = fades_usb::job::Job {
        tracks,
        dest: PathBuf::from(var("FADES_USB_TO")),
        seed,
        playlists: collected.playlists,
        options: fades_usb::export::Options {
            merge: true,
            refresh_existing: true,
            reanalyse: false,
            today: "2026-12-15".to_owned(),
        },
        sweep_orphans: false,
        cache: None,
        offset_ms: 0.0,
        pace: None,
        drive_analysis: fades_usb::drive_file::Analyses::default(),
        engine: true,
    };
    let status = std::sync::Mutex::new(fades_usb::job::Status::default());
    let outcome = fades_usb::job::run(job, &status, &std::sync::atomic::AtomicBool::new(false));
    eprintln!("{outcome:#?}");
}

#[test]
fn the_choices_are_kept_in_a_file_and_a_missing_one_is_the_default() {
    let dir = tempfile::tempdir().expect("dir");
    assert_eq!(Remembered::load(dir.path()), Remembered::default());
    let choices = Remembered {
        playlists: vec!["Gigs / Set".into()],
        destination: "/Volumes/STICK".into(),
        engine: false,
        ..Remembered::default()
    };
    choices.save(dir.path());
    assert_eq!(Remembered::load(dir.path()), choices);
    assert!(
        !dir.path().join("usb-export-choices.json.tmp").exists(),
        "renamed into place"
    );
}

//! Guest drives in the whole app. A "drive" is a folder inside the test's
//! own temporary folder (`Mounts::under`); unplugging it is a rename. Real
//! drives are never looked at.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fades_library::external::{ExternalLibrary, ExternalTrack};

use super::{Harness, silent_wav};
use crate::addon::{self, Addon, GuestRead, GuestReader};
use crate::browser::BrowserAction;
use crate::drive_watch::{DriveKind, Mounts};
use crate::guests::Whose;
use crate::guests::loader::Update;
use crate::stem_jobs::Finished;
use fades_library::outside::guest::GuestKind;

/// The drives' folder and one drive in it.
struct Drive {
    root: PathBuf,
    away: PathBuf,
}

impl Drive {
    fn new(h: &mut Harness, name: &str) -> Self {
        let base = h.dir.join("Drives");
        let root = base.join(name);
        std::fs::create_dir_all(&root).unwrap();
        h.app.browser.set_mounts(Mounts::under(&base));
        Self {
            away: h.dir.join(format!("Unplugged {name}")),
            root,
        }
    }

    fn unplug(&self, h: &mut Harness) {
        std::fs::rename(&self.root, &self.away).unwrap();
        h.look_at_drives();
    }
}

impl Harness {
    /// Looks at the drives and waits until every guest is read.
    fn guests_read(&mut self) -> Vec<(u64, String, usize)> {
        self.look_at_drives();
        self.until("the guests are read", |app| app.browser.guests_read());
        self.frame();
        self.app.browser.guest_list()
    }

    fn library_rows(&mut self) -> usize {
        self.app.browser.library().unwrap().tracks().unwrap().len()
    }
}

#[test]
fn a_guest_plays_without_joining_the_collection_and_leaves_nothing() {
    let mut h = Harness::new("guest-plays");
    h.app
        .browser
        .set_guest_stems(Some(h.dir.join("Guest stems")));
    let key = Drive::new(&mut h, "KEY");
    silent_wav(&key.root, "Guest - Opener");
    std::fs::create_dir_all(key.root.join("Sets")).unwrap();
    silent_wav(&key.root.join("Sets"), "Closer");
    let guests = h.guests_read();
    assert_eq!(guests.len(), 1);
    let (id, name, count) = guests[0].clone();
    assert_eq!((name.as_str(), count), ("KEY", 2));

    h.app.browser.show_guest(id);
    let rows = h.app.browser.search_shown("opener");
    assert_eq!(rows.len(), 1, "searchable");
    let row = rows[0];
    assert!(row < 0);
    assert_eq!(h.app.browser.resolve(row), None, "never imported");

    h.app.load_from_library(0, row);
    h.until("deck A plays the guest's track", |app| {
        app.decks[0].guest().is_some() && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has it", |s| s.decks[0].loaded);
    let guest = h.app.decks[0].guest().unwrap().clone();
    assert_eq!(
        (guest.play.artist.as_str(), guest.play.title.as_str()),
        ("Guest", "Opener")
    );
    assert_eq!(h.app.decks[0].track_id(), None);
    assert_eq!(h.library_rows(), 0, "no library row");
    assert!(h.app.browser.running_tasks().is_empty(), "nothing analysed");

    // Played: the history notes it, the collection still has no row.
    h.app.settings.played_state_delay = 0.0;
    let mut state = fades_engine::EngineState::default();
    state.decks[0].playing = true;
    state.mixer.channels[0].fader = 1.0;
    h.app.track_played_state(&state);
    let lib = h.app.browser.library().unwrap();
    let session = lib.history_sessions().unwrap()[0].id;
    let entries = lib.history_entries(session).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].track_id, None);
    let played = entries[0].guest.clone().unwrap();
    assert_eq!(
        (played.title.as_str(), played.source.as_str()),
        ("Opener", "KEY")
    );
    assert_eq!(h.library_rows(), 0, "no library row");

    h.app.duplicate_deck(1, 0);
    h.until("deck B copies it", |app| {
        app.decks[1].guest().is_some() && !app.decks[1].is_busy()
    });
    assert_eq!(
        h.app.decks[1].guest().map(|g| g.play.title.as_str()),
        Some("Opener")
    );

    let path = PathBuf::from(&h.app.browser.guest_load(row).unwrap().track.path);
    let stems = h.app.browser.guest_stem_file(id, &path).unwrap();
    assert!(stems.starts_with(h.dir.join("Guest stems")));
    std::fs::create_dir_all(stems.parent().unwrap()).unwrap();
    std::fs::write(&stems, b"separated").unwrap();
    let (job, file, target) = h.app.guest_stem_place(1).unwrap();
    assert!(job < 0, "never a collection track");
    assert_eq!((file, target), (path, stems.clone()));

    key.unplug(&mut h);
    assert_eq!(h.app.browser.guest_list(), []);
    assert!(h.app.browser.shows_collection(), "back to the collection");
    assert!(h.app.decks[0].guest().is_some(), "the deck keeps it");
    assert!(!stems.parent().unwrap().exists(), "its stems went with it");
    assert_eq!(h.library_rows(), 0);

    // The history shows it, read only.
    h.app.browser.show_history(session);
    let rows = h.app.browser.search_shown("");
    assert_eq!(rows.len(), 1);
    assert!(rows[0] < 0);
    assert_eq!(h.app.browser.resolve(rows[0]), None, "not loadable");
    assert_eq!(h.library_rows(), 0);
}

#[test]
fn stems_saved_after_their_guest_left_go_too() {
    let mut h = Harness::new("guest-late-stems");
    h.app
        .browser
        .set_guest_stems(Some(h.dir.join("Guest stems")));
    let key = Drive::new(&mut h, "KEY");
    let file = silent_wav(&key.root, "Track");
    let (id, _, _) = h.guests_read()[0].clone();
    let saved = h.app.browser.guest_stem_file(id, &file).unwrap();
    let save = |h: &mut Harness| {
        std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
        std::fs::write(&saved, b"separated").unwrap();
        h.app.browser.stem_jobs().finished(Finished::Separated {
            track: crate::guests::stems::job_track(&file),
            result: Ok(saved.clone()),
            refresh: false,
        });
        h.app.browser.collect_stems();
    };
    save(&mut h);
    assert!(saved.is_file(), "kept while the guest is here");
    key.unplug(&mut h);
    assert!(!saved.exists(), "gone with the guest");
    save(&mut h);
    assert!(
        !saved.parent().unwrap().exists(),
        "a separation that ends after the guest left leaves nothing"
    );
}

#[test]
fn the_users_own_drives_and_those_switched_off_open_no_guest() {
    let mut h = Harness::new("guest-own");
    let music = Drive::new(&mut h, "MUSIC");
    let folder = music.root.join("Music");
    std::fs::create_dir_all(&folder).unwrap();
    h.app.set_music_folders(std::slice::from_ref(&folder));
    h.app.browser.set_folders(vec![folder]);
    let key = Drive::new(&mut h, "KEY");
    silent_wav(&key.root, "Track");
    let names = |h: &mut Harness| -> Vec<String> {
        h.guests_read()
            .into_iter()
            .map(|(_, name, _)| name)
            .collect()
    };
    assert_eq!(
        names(&mut h),
        ["KEY"],
        "the music folders' drive is the user's"
    );

    h.app
        .handle_browser_actions(vec![BrowserAction::GuestDrive {
            name: "KEY".into(),
            guest: false,
        }]);
    assert_eq!(h.app.settings.not_guest_drives, ["KEY"]);
    assert_eq!(names(&mut h), Vec::<String>::new());
    h.app
        .handle_browser_actions(vec![BrowserAction::GuestDrive {
            name: "KEY".into(),
            guest: true,
        }]);
    assert_eq!(names(&mut h), ["KEY"]);
}

#[test]
fn only_external_drives_and_those_of_a_kind_not_known_open_as_guests() {
    let mut h = Harness::new("guest-kinds");
    let base = h.dir.join("Drives");
    for name in ["KEY", "Partition", "Image", "Share", "Other"] {
        let drive = Drive::new(&mut h, name);
        silent_wav(&drive.root, "Track");
    }
    let kind_of = |root: &Path| match root.file_name().and_then(|n| n.to_str()) {
        Some("KEY") => DriveKind::External,
        Some("Partition") => DriveKind::Internal,
        Some("Image") => DriveKind::DiskImage,
        Some("Share") => DriveKind::NotADisk,
        _ => DriveKind::Unknown,
    };
    h.app
        .browser
        .set_mounts(Mounts::under(&base).of_kinds(kind_of));
    let mut names: Vec<String> = h
        .guests_read()
        .into_iter()
        .map(|(_, name, _)| name)
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["KEY", "Other"],
        "a partition of the computer's disk, a disk image and a share are no guests"
    );
}

/// An add-on that reads drives holding `OWN`: the user's own key, whose
/// first track is the collection's `path`.
struct OwnKey {
    path: String,
}

impl GuestReader for OwnKey {
    fn name(&self) -> String {
        "Own key".into()
    }

    fn detect(&self, root: &Path) -> bool {
        root.join("OWN").is_file()
    }

    fn read(&self, root: &Path) -> Result<GuestRead, String> {
        let track = |title: &str| ExternalTrack {
            path: root
                .join(format!("{title}.wav"))
                .to_string_lossy()
                .into_owned(),
            title: title.into(),
            ..ExternalTrack::default()
        };
        Ok(GuestRead {
            library: ExternalLibrary {
                tracks: vec![track("Mine"), track("Unknown")],
                playlists: Vec::new(),
            },
            own: Some(vec![Some(self.path.clone()), None]),
        })
    }
}

struct WithReader {
    path: String,
}

impl Addon for WithReader {
    fn name(&self) -> String {
        "reader".into()
    }

    fn guest_readers(&self) -> Vec<Arc<dyn GuestReader>> {
        vec![Arc::new(OwnKey {
            path: self.path.clone(),
        })]
    }
}

#[test]
fn an_add_on_reader_goes_first_and_the_users_own_rows_are_the_collections() {
    let mut h = Harness::new("guest-reader");
    let mine = h.tracks(&["Mine"])[0];
    let path = h.app.browser.library_track(mine).unwrap().path;
    addon::register(vec![Box::new(WithReader { path })]);
    h.app.start_addons();
    let key = Drive::new(&mut h, "KEY");
    std::fs::write(key.root.join("OWN"), b"").unwrap();
    silent_wav(&key.root, "Raw audio");
    std::fs::write(key.root.join("collection.nml"), COLLECTION).unwrap();
    let guests = h.guests_read();
    addon::unregister_all();
    assert_eq!(guests.len(), 1);
    let (id, label, count) = guests[0].clone();
    assert_eq!(
        (label.as_str(), count),
        ("KEY", 2),
        "the reader, not the files"
    );
    h.app.browser.show_guest(id);
    let rows = h.app.browser.search_shown("");
    assert!(rows.contains(&mine), "the collection's own track");
    assert_eq!(rows.iter().filter(|&&r| r < 0).count(), 1);
}

/// A guest's collection file: one track on the drive, one not.
const COLLECTION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><HEAD COMPANY="" PROGRAM=""></HEAD>
<COLLECTION ENTRIES="2">
<ENTRY TITLE="Found" ARTIST="Guest">
<LOCATION DIR="/:Users/:dj/:Music/:" FILE="Found.wav" VOLUME="HD" VOLUMEID="1"></LOCATION>
<TEMPO BPM="120.000000" BPM_QUALITY="100.000000"></TEMPO>
<MUSICAL_KEY VALUE="21"></MUSICAL_KEY>
<CUE_V2 NAME="Grid" DISPL_ORDER="0" TYPE="4" START="0.0" LEN="0" REPEATS="-1" HOTCUE="-1"><GRID BPM="120.000000"></GRID></CUE_V2>
<CUE_V2 NAME="In" DISPL_ORDER="0" TYPE="0" START="500.0" LEN="0" REPEATS="-1" HOTCUE="1"></CUE_V2>
</ENTRY>
<ENTRY TITLE="Missing" ARTIST="Guest">
<LOCATION DIR="/:Elsewhere/:" FILE="Missing.wav" VOLUME="HD" VOLUMEID="1"></LOCATION>
</ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="0"></SUBNODES></NODE></PLAYLISTS>
</NML>"#;

/// A guest's collection file with one playlist.
const WITH_PLAYLIST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><HEAD COMPANY="" PROGRAM=""></HEAD>
<COLLECTION ENTRIES="1">
<ENTRY TITLE="Found" ARTIST="Guest">
<LOCATION DIR="/:Users/:dj/:Music/:" FILE="Found.wav" VOLUME="HD" VOLUMEID="1"></LOCATION>
</ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1">
<NODE TYPE="PLAYLIST" NAME="Friday"><PLAYLIST ENTRIES="1" TYPE="LIST" UUID="a">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:Users/:dj/:Music/:Found.wav"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>"#;

#[test]
fn a_guest_drive_folds_its_playlists_and_keeps_it_by_its_name() {
    let mut h = Harness::new("guest-fold");
    let key = Drive::new(&mut h, "KEY");
    std::fs::write(key.root.join("collection.nml"), WITH_PLAYLIST).unwrap();
    let (id, _, _) = h.guests_read()[0].clone();
    assert!(h.app.browser.guest_open(id), "open at first");
    assert_eq!(
        h.app.browser.guest_stops(id),
        1,
        "the encoder walks its playlist"
    );

    h.app.browser.show_guest(id);
    h.app.browser.toggle_tree_open();
    h.frame();
    assert!(!h.app.browser.guest_open(id), "the push folds it");
    assert_eq!(h.app.browser.guest_stops(id), 0, "nothing hidden walked");

    key.unplug(&mut h);
    std::fs::rename(&key.away, &key.root).unwrap();
    let (again, _, _) = h.guests_read()[0].clone();
    assert_ne!(again, id, "a new guest");
    assert!(
        !h.app.browser.guest_open(again),
        "still folded: kept by name"
    );

    h.app.browser.show_guest(again);
    h.app.browser.toggle_tree_open();
    h.frame();
    assert!(h.app.browser.guest_open(again), "and opens again");
    assert_eq!(h.app.browser.guest_stops(again), 1);
}

#[test]
fn a_collection_file_guest_shows_its_tracks_and_greys_those_not_on_the_drive() {
    let mut h = Harness::new("guest-nml");
    let key = Drive::new(&mut h, "KEY");
    let music = key.root.join("Music");
    std::fs::create_dir_all(&music).unwrap();
    silent_wav(&music, "Found");
    silent_wav(&key.root, "Loose file");
    std::fs::write(key.root.join("collection.nml"), COLLECTION).unwrap();
    let guests = h.guests_read();
    let (id, name, count) = guests[0].clone();
    assert_eq!((name.as_str(), count), ("KEY", 2), "the file's tracks only");
    h.app.browser.show_guest(id);
    let found = h.app.browser.search_shown("found")[0];
    let missing = h.app.browser.search_shown("missing")[0];
    assert_eq!(h.app.browser.shown_away(found), None);
    assert_eq!(
        h.app.browser.shown_away(missing).as_deref(),
        Some("Not on this key")
    );
    assert!(
        h.app.browser.guest_load(missing).is_none(),
        "nothing to load"
    );
    let load = h.app.browser.guest_load(found).unwrap();
    assert_eq!(Path::new(&load.track.path), music.join("Found.wav"));
    assert_eq!(load.track.cues[1].hotcue, Some(1));
    assert_eq!(load.play.play.key, "1m", "the key's name");
    h.app.load_from_library(0, found);
    h.until("deck A plays it", |app| {
        app.decks[0].guest().is_some() && !app.decks[0].is_busy()
    });
    assert_eq!(h.library_rows(), 0);
}

/// An analysis file: a beat grid at 120 BPM from 0 s and a hot cue A at
/// `cue_ms`.
fn analysis_file(cue_ms: u32) -> Vec<u8> {
    let section = |tag: &[u8; 4], fields: &[u8], body: &[u8]| {
        let mut out = tag.to_vec();
        out.extend(24u32.to_be_bytes());
        out.extend(u32::try_from(24 + body.len()).unwrap().to_be_bytes());
        out.extend(fields);
        out.resize(24, 0);
        out.extend(body);
        out
    };
    let mut beats = Vec::new();
    for (i, ms) in [0u32, 500, 1000, 1500].iter().enumerate() {
        beats.extend(u16::try_from(i + 1).unwrap().to_be_bytes());
        beats.extend(12_000u16.to_be_bytes());
        beats.extend(ms.to_be_bytes());
    }
    let mut cue = b"PCPT".to_vec();
    cue.extend(28u32.to_be_bytes());
    cue.extend(56u32.to_be_bytes());
    cue.extend(1u32.to_be_bytes());
    cue.resize(28, 0);
    cue.push(1);
    cue.resize(32, 0);
    cue.extend(cue_ms.to_be_bytes());
    cue.extend(u32::MAX.to_be_bytes());
    cue.resize(56, 0);
    let sections = [
        section(b"PQTZ", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4], &beats),
        section(b"PCOB", &[0, 0, 0, 1, 0, 0, 0, 1], &cue),
    ]
    .concat();
    let mut out = b"PMAI".to_vec();
    out.extend(28u32.to_be_bytes());
    out.extend(u32::try_from(28 + sections.len()).unwrap().to_be_bytes());
    out.resize(28, 0);
    out.extend(sections);
    out
}

/// A one-library drive at `root`: two tracks, each with its analysis file.
fn one_library_drive(root: &Path) {
    std::fs::create_dir_all(root.join("Contents")).unwrap();
    for (name, cue_ms) in [("Early", 1000), ("Late", 1500)] {
        silent_wav(&root.join("Contents"), name);
        let dir = root.join(format!("PIONEER/USBANLZ/{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ANLZ0000.DAT"), analysis_file(cue_ms)).unwrap();
    }
    let db = root.join("PIONEER/rekordbox/exportLibrary.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    rusqlite::Connection::open(db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE content (content_id INTEGER PRIMARY KEY, title TEXT, path TEXT,
                analysisDataFilePath TEXT);
             INSERT INTO content VALUES
                (1, 'Early', '/Contents/Early.wav', '/PIONEER/USBANLZ/Early/ANLZ0000.DAT'),
                (2, 'Late', '/Contents/Late.wav', '/PIONEER/USBANLZ/Late/ANLZ0000.DAT');",
        )
        .unwrap();
}

#[test]
fn a_one_library_guest_shows_its_rows_first_and_its_cues_follow() {
    let mut h = Harness::new("guest-onelibrary");
    let key = Drive::new(&mut h, "KEY");
    one_library_drive(&key.root);

    // The thread: the rows without cues, then the cues and grids.
    let mut updates = Vec::new();
    crate::guests::loader::read(&key.root, &[], false, &mut |u| {
        updates.push(u);
        true
    });
    let [Update::Kind(kind), Update::Rows(rows), Update::Marks(marks)] = updates.as_slice() else {
        panic!("rows, then marks: {updates:?}");
    };
    assert_eq!(*kind, GuestKind::OneLibrary);
    assert_eq!(rows.library.tracks.len(), 2);
    assert!(rows.library.tracks.iter().all(|t| t.cues.is_empty()));
    assert_eq!(marks.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1]);

    let (id, name, count) = h.guests_read()[0].clone();
    assert_eq!((name.as_str(), count), ("KEY", 2));
    h.app.browser.show_guest(id);
    let late = h.app.browser.search_shown("late")[0];
    let load = h.app.browser.guest_load(late).unwrap();
    assert_eq!(load.track.cues[0].start_s, 1.5, "the cues came");
    assert_eq!(load.track.grid.as_ref().map(|g| g.bpm), Some(120.0));

    // Loaded before its cues came: they are read as it loads.
    h.app.browser.forget_guest_marks(id);
    let early = h.app.browser.search_shown("early")[0];
    let load = h.app.browser.guest_load(early).unwrap();
    assert_eq!(load.track.cues[0].start_s, 1.0);
    assert_eq!(load.track.grid.as_ref().map(|g| g.bpm), Some(120.0));
    h.app.load_from_library(0, early);
    h.until("deck A plays it", |app| {
        app.decks[0].guest().is_some() && !app.decks[0].is_busy()
    });
    assert_eq!(h.library_rows(), 0);
}

#[test]
fn the_guests_come_below_the_playlists_and_folders() {
    let mut h = Harness::new("guest-below");
    let key = Drive::new(&mut h, "KEY");
    std::fs::write(key.root.join("collection.nml"), WITH_PLAYLIST).unwrap();
    let (id, _, _) = h.guests_read()[0].clone();
    let shapes = super::cues::frame_with(&mut h, Vec::new());
    let whole = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, h.screen);
    let top = |text: &str| {
        let found = super::cues::text_at(&shapes, text, whole);
        assert_eq!(found.len(), 1, "{text}");
        found[0].top()
    };
    let guests = top("GUESTS");
    assert!(top("PLAYLISTS") < guests, "the playlists first");
    if let [folders] = super::cues::text_at(&shapes, "FOLDERS", whole)[..] {
        assert!(folders.top() < guests, "the folders first");
    }
    assert!(
        h.app.browser.guest_walked_last(id),
        "the encoder reaches the guest last, before the pages at the foot"
    );
}

#[test]
fn a_ticked_guest_joins_the_collection_list_read_only_and_keeps_its_tick_unplugged() {
    let mut h = Harness::new("guest-collection");
    let own = h.tracks(&["Own - Song"]);
    let key = Drive::new(&mut h, "KEY");
    silent_wav(&key.root, "Guest - Opener");
    let (id, _, _) = h.guests_read()[0].clone();
    h.app.browser.show_collection();
    let rows = |h: &mut Harness| h.app.browser.search_shown("");
    assert_eq!(rows(&mut h), own, "a new guest starts unticked");
    let pane = super::cues::frame_with(&mut h, Vec::new());
    assert_eq!(
        super::collections::tick_shown(&pane, "✓  KEY"),
        Some(false),
        "its row under Collection"
    );

    h.app
        .handle_browser_actions(vec![BrowserAction::GuestCollection {
            name: "KEY".into(),
            on: true,
        }]);
    assert_eq!(h.app.settings.guest_collections, ["KEY"]);
    let shown = rows(&mut h);
    assert_eq!(shown.len(), 2);
    let opener = shown[1];
    assert!(opener < 0);
    let pane = super::cues::frame_with(&mut h, Vec::new());
    assert_eq!(super::collections::tick_shown(&pane, "✓  KEY"), Some(true));

    assert_eq!(h.app.browser.resolve(opener), None, "never imported");
    h.app.load_from_library(0, opener);
    h.until("deck A plays the guest's track", |app| {
        app.decks[0]
            .guest()
            .is_some_and(|g| g.guest == Whose::Drive(id))
            && !app.decks[0].is_busy()
    });
    assert_eq!(h.library_rows(), 1, "no library row");

    key.unplug(&mut h);
    assert_eq!(rows(&mut h), own, "gone with its drive");
    assert_eq!(h.app.settings.guest_collections, ["KEY"], "the tick stays");
    std::fs::rename(&key.away, &key.root).unwrap();
    h.guests_read();
    assert_eq!(rows(&mut h).len(), 2, "back, ticked");
}

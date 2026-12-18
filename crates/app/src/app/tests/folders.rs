//! Music folders and drives that come and go. A "drive" is a folder inside
//! the test's own temporary folder (`Mounts::under`); unplugging it is a
//! rename. Real drives are never looked at.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Pos2, Rect};
use fades_control::Action;
use fades_library::drives::Availability;

use super::cues::{click, frame_with, text_at, texts};
use super::layout::themed;
use super::{Harness, silent_wav};
use crate::drive_watch::Mounts;
use crate::music_folders::FolderState;

struct Drive {
    /// Where the drive is mounted.
    root: PathBuf,
    /// Where it goes while unplugged.
    away: PathBuf,
    /// The music folder on it.
    folder: PathBuf,
}

impl Drive {
    fn new(h: &mut Harness) -> Self {
        let base = h.dir.join("Drives");
        let root = base.join("USB");
        let folder = root.join("Music");
        std::fs::create_dir_all(&folder).unwrap();
        h.app.browser.set_mounts(Mounts::under(&base));
        Self {
            away: h.dir.join("Unplugged"),
            root,
            folder,
        }
    }

    fn unplug(&self, h: &mut Harness) {
        move_drive(h, &self.root, &self.away);
        h.look_at_drives();
    }

    fn plug_in(&self, h: &mut Harness) {
        move_drive(h, &self.away, &self.root);
        h.look_at_drives();
    }
}

/// Moves the stand-in drive. Windows refuses while a file in it is open (the
/// app reads a newly added track in the background for a moment); a real
/// drive cannot refuse to be pulled, so the move waits, frames going on.
fn move_drive(h: &mut Harness, from: &Path, to: &Path) {
    let start = std::time::Instant::now();
    while let Err(e) = std::fs::rename(from, to) {
        assert!(
            e.kind() == std::io::ErrorKind::PermissionDenied && start.elapsed() < super::WAIT,
            "the drive moves from {}: {e}",
            from.display()
        );
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

impl Harness {
    pub(super) fn look_at_drives(&mut self) {
        self.app.browser.probe_drives_now();
        self.frame();
    }

    fn folder_state(&self, folder: &Path) -> FolderState {
        self.app.browser.folder_state(folder)
    }

    fn in_collection(&mut self, file: &Path) -> Option<i64> {
        let lib = self.app.browser.library()?;
        let found = lib.track_by_path(&file.to_string_lossy()).ok()??;
        Some(found.id)
    }
}

#[test]
fn a_drive_away_keeps_its_tracks_and_a_drive_back_is_scanned_once() {
    let mut h = Harness::new("drive-away");
    let drive = Drive::new(&mut h);
    let first = silent_wav(&drive.folder, "First");
    h.app.set_music_folders(std::slice::from_ref(&drive.folder));
    h.app.browser.set_folders(vec![drive.folder.clone()]);
    let id = h.app.browser.add_files(std::slice::from_ref(&first))[0];
    h.app.browser.library().unwrap().set_rating(id, 4).unwrap();
    h.look_at_drives();
    assert_eq!(h.folder_state(&drive.folder), FolderState::Present);

    drive.unplug(&mut h);
    assert_eq!(h.app.browser.track_away(id).as_deref(), Some("USB"));
    assert_eq!(
        h.folder_state(&drive.folder),
        FolderState::DriveAway("USB".into())
    );
    h.app.load_from_library(0, id);
    h.frame();
    assert_eq!(h.app.decks[0].track_id(), None, "not loadable");
    let mounts = Mounts::under(&h.dir.join("Drives"));
    let report = h
        .app
        .browser
        .library()
        .unwrap()
        .consistency_report_with(&mut |p| mounts.availability_now(p))
        .unwrap();
    assert_eq!(
        (report.missing.len(), report.away.as_slice()),
        (0, [id].as_slice())
    );
    assert_eq!(
        mounts.availability_now(&first.to_string_lossy()),
        Availability::DriveAway("USB".into())
    );

    // The scan leaves the folder as it is, and says it did not scan it.
    h.app.browser.import_folders(vec![drive.folder.clone()]);
    h.until("the scan ends", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    assert!(!h.app.settings.folder_scans.contains_key(&drive.folder));
    let kept = h.app.browser.library().unwrap().track(id).unwrap().unwrap();
    assert_eq!(kept.rating, 4, "the track keeps its data");

    // A track put on the drive while it was away joins once it is back.
    let second = silent_wav(&drive.away.join("Music"), "Second");
    let second = drive.folder.join(second.file_name().unwrap());
    drive.plug_in(&mut h);
    assert_eq!(h.app.browser.track_away(id), None, "available at once");
    h.until("the folder is scanned", |app| {
        app.settings.folder_scans.contains_key(&drive.folder)
    });
    assert!(h.in_collection(&second).is_some());
    h.app.load_from_library(0, id);
    h.until("deck A loads it", |app| app.decks[0].track_id() == Some(id));
}

/// A file an add-on puts in a music folder while the app runs is a track of
/// the library at once, with its import date, not only at the next start.
#[test]
fn a_file_an_addon_puts_in_a_music_folder_joins_the_library() {
    let mut h = Harness::new("addon-file");
    let folder = h.dir.join("Music");
    let inside = folder.join("2026-12");
    std::fs::create_dir_all(&inside).unwrap();
    h.app.set_music_folders(std::slice::from_ref(&folder));
    h.frame();
    let file = silent_wav(&inside, "Fetched");
    crate::addon::Host::library_changed(&mut *h.app);
    h.until("the folders are read", |app| {
        app.settings.folder_scans.contains_key(&folder)
    });
    let id = h.in_collection(&file).expect("a track of the library");
    let track = h.app.browser.library().unwrap().track(id).unwrap().unwrap();
    assert!(!track.import_date.is_empty(), "with its import date");
}

/// While files are being moved nothing looks for new ones.
#[test]
fn an_addons_change_waits_for_a_move_of_the_files() {
    let mut h = Harness::new("addon-file-moving");
    let folder = h.dir.join("Music");
    std::fs::create_dir_all(&folder).unwrap();
    h.app.set_music_folders(std::slice::from_ref(&folder));
    h.frame();
    h.app.music_folder.import_waits = true;
    silent_wav(&folder, "Fetched");
    crate::addon::Host::library_changed(&mut *h.app);
    assert_eq!(h.app.browser.running_tasks(), [] as [&str; 0]);
}

#[test]
fn a_playing_deck_keeps_playing_when_its_drive_goes() {
    let mut h = Harness::new("drive-playing");
    let drive = Drive::new(&mut h);
    let file = silent_wav(&drive.folder, "Playing");
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    h.look_at_drives();
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    drive.unplug(&mut h);
    h.press(Action::PlayPause { deck: 0 });
    h.until_engine("it plays from memory", |s| {
        s.decks[0].playing && s.decks[0].position_s > 0.05
    });
    assert_eq!(h.app.decks[0].track_id(), Some(id));
}

#[test]
fn the_folders_section_adds_scans_and_removes_folders() {
    let mut h = Harness::new("folder-list");
    let drive = Drive::new(&mut h);
    let file = silent_wav(&drive.folder, "Track");
    h.look_at_drives();
    h.app.browser.add_music_folders(vec![drive.folder.clone()]);
    h.frame();
    assert_eq!(
        h.app.settings.collections.folders(),
        std::slice::from_ref(&drive.folder)
    );
    h.until("the new folder is scanned", |app| {
        app.settings.folder_scans.contains_key(&drive.folder)
    });
    let id = h.in_collection(&file).expect("its track joined");
    h.frame();
    let now = crate::music_folders::now();
    let summary = h.app.browser.folder_summary(&drive.folder, now);
    for part in ["Connected", "1 track", "Scanned Just now"] {
        assert!(summary.contains(part), "{part} in {summary}");
    }
    // Its analysis reads the file, and a folder with a file open cannot be
    // renamed on Windows: unplugging comes once it is done.
    h.until("its track is analysed", |app| {
        app.browser.running_tasks().is_empty()
    });
    drive.unplug(&mut h);
    let summary = h.app.browser.folder_summary(&drive.folder, now);
    assert!(summary.contains("Drive not connected: USB"), "{summary}");
    drive.plug_in(&mut h);

    h.app.browser.remove_music_folder(&drive.folder, false);
    h.frame();
    assert_eq!(h.app.settings.collections.folders(), Vec::<PathBuf>::new());
    assert!(
        h.app.settings.folder_scans.is_empty(),
        "its scan time goes too"
    );
    assert!(h.in_collection(&file).is_some(), "kept when asked");

    h.app.set_music_folders(std::slice::from_ref(&drive.folder));
    h.app.browser.remove_music_folder(&drive.folder, true);
    h.frame();
    h.until("its tracks leave the collection", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    assert_eq!(h.in_collection(&file), None);
    assert!(
        h.app
            .browser
            .library()
            .unwrap()
            .track(id)
            .unwrap()
            .is_none()
    );
}

/// Clicks the answer `label` of the question on screen.
fn answer(h: &mut Harness, label: &str) {
    h.frame();
    let shapes = frame_with(h, Vec::new());
    let whole = Rect::from_min_size(Pos2::ZERO, h.screen);
    let at = text_at(&shapes, label, whole);
    assert_eq!(at.len(), 1, "one {label} on screen");
    click(h, at[0].center(), egui::PointerButton::Primary);
    h.frame();
}

fn asked(h: &mut Harness) -> Vec<String> {
    h.frame();
    texts(&frame_with(h, Vec::new()))
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

/// A scanned music folder with one track.
fn music_folder(h: &mut Harness) -> (PathBuf, PathBuf) {
    let folder = h.dir.join("Sam Music");
    std::fs::create_dir_all(&folder).unwrap();
    let file = silent_wav(&folder, "Track");
    h.app.browser.add_music_folders(vec![folder.clone()]);
    h.frame();
    h.until("the folder is scanned", |app| {
        app.settings.folder_scans.contains_key(&folder)
    });
    h.frame();
    (folder, file)
}

#[test]
fn removing_a_folder_asks_and_does_what_the_answer_says() {
    let mut h = themed("folder-remove-ask");
    let (folder, file) = music_folder(&mut h);

    h.app.browser.ask_remove_folder(&folder);
    let said = asked(&mut h);
    assert!(
        said.iter().any(|t| t.contains("Tracks in it: 1")),
        "{said:?}"
    );
    // Escape is the question's Cancel.
    h.press_key(egui::Key::Escape);
    h.frame();
    assert_eq!(
        h.app.settings.collections.folders(),
        std::slice::from_ref(&folder)
    );
    assert!(h.in_collection(&file).is_some());

    h.app.browser.ask_remove_folder(&folder);
    answer(&mut h, "Keep Its Tracks");
    assert_eq!(h.app.settings.collections.folders(), Vec::<PathBuf>::new());
    assert!(h.in_collection(&file).is_some(), "the track stays");

    h.app.set_music_folders(std::slice::from_ref(&folder));
    h.app.browser.ask_remove_folder(&folder);
    answer(&mut h, "Remove Its Tracks Too");
    h.until("its tracks leave", |app| {
        app.browser.running_tasks().is_empty()
    });
    h.frame();
    assert_eq!(h.in_collection(&file), None);
    assert!(file.exists(), "never the file");
}

#[test]
fn a_folder_without_tracks_offers_no_track_removal() {
    let mut h = themed("folder-remove-empty");
    let folder = h.dir.join("Empty");
    std::fs::create_dir_all(&folder).unwrap();
    h.app.set_music_folders(std::slice::from_ref(&folder));
    h.app.browser.ask_remove_folder(&folder);
    let said = asked(&mut h);
    assert!(said.iter().any(|t| t == "Keep Its Tracks"), "{said:?}");
    assert!(!said.iter().any(|t| t == "Remove Its Tracks Too"));
}

#[test]
fn the_collection_picker_adds_only_folders_and_only_on_add() {
    let mut h = themed("folder-picker");
    let file = silent_wav(&h.dir, "NotAFolder");
    let nowhere = h.dir.join("Nowhere");
    h.app
        .apply_collection_action(crate::collections::CollectionAction::Create("Club".into()));
    h.app.browser.add_music_folders(vec![file, nowhere]);
    assert_eq!(h.app.browser.folders_adding(), None, "nothing to ask about");

    let folder = h.dir.join("Late");
    std::fs::create_dir_all(&folder).unwrap();
    h.app.browser.add_music_folders(vec![folder.clone()]);
    answer(&mut h, "Cancel");
    assert_eq!(h.app.browser.folders_adding(), None);
    assert_eq!(
        h.app.settings.collections.all_folders(),
        Vec::<PathBuf>::new()
    );

    h.app.browser.add_music_folders(vec![folder.clone()]);
    let to = h.app.browser.folders_adding().expect("the picker").to;
    answer(&mut h, "Add");
    assert_eq!(h.app.browser.folders_adding(), None);
    assert_eq!(h.app.settings.collections.list()[to].folders, [folder]);
}

//! Music folders and drives that come and go. A "drive" is a folder inside
//! the test's own temporary folder (`Mounts::under`); unplugging it is a
//! rename. Real drives are never looked at.

use std::path::{Path, PathBuf};

use fades_control::Action;
use fades_library::drives::Availability;

use super::{Harness, silent_wav};
use crate::drive_watch::Mounts;
use crate::music_folders::{FolderAction, FolderState};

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
        std::fs::rename(&self.root, &self.away).unwrap();
        h.look_at_drives();
    }

    fn plug_in(&self, h: &mut Harness) {
        std::fs::rename(&self.away, &self.root).unwrap();
        h.look_at_drives();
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
    h.app.set_music_folders(vec![drive.folder.clone()]);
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
fn the_folder_list_adds_scans_and_removes_folders() {
    let mut h = Harness::new("folder-list");
    let drive = Drive::new(&mut h);
    let file = silent_wav(&drive.folder, "Track");
    h.look_at_drives();
    h.app.prefs.folders.actions = vec![FolderAction::Add(drive.folder.clone())];
    h.app.apply_folder_actions();
    assert_eq!(
        h.app.settings.music_folders,
        std::slice::from_ref(&drive.folder)
    );
    h.until("the new folder is scanned", |app| {
        app.settings.folder_scans.contains_key(&drive.folder)
    });
    let id = h.in_collection(&file).expect("its track joined");
    h.frame();
    h.app.show_folder_rows();
    let row = &h.app.prefs.folders.rows[0];
    assert_eq!(
        (row.tracks, &row.state, row.scanned.is_some()),
        (1, &FolderState::Present, true)
    );

    h.app.prefs.folders.actions = vec![FolderAction::Remove {
        folder: drive.folder.clone(),
        tracks: false,
    }];
    h.app.apply_folder_actions();
    assert_eq!(h.app.settings.music_folders, Vec::<PathBuf>::new());
    assert!(
        h.app.settings.folder_scans.is_empty(),
        "its scan time goes too"
    );
    h.frame();
    assert!(h.in_collection(&file).is_some(), "kept by default");

    h.app.set_music_folders(vec![drive.folder.clone()]);
    h.app.browser.set_folders(vec![drive.folder.clone()]);
    h.app.prefs.folders.actions = vec![FolderAction::Remove {
        folder: drive.folder.clone(),
        tracks: true,
    }];
    h.app.apply_folder_actions();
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

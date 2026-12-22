//! The Backup section in the whole app: "Back up now" and the daily backup at
//! the start, and a restore with its dry run, on the offline app with a
//! synthetic library file and a data folder of its own. Nothing of the
//! user's is read or written.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fades_library::Library;
use fades_library::backup::{Archive, BackupBuilder, Day, Meta, list, split_label};

use super::Harness;
use crate::browser::Browser;
use crate::prefs::Settings;
use crate::prefs::backup::{Config, Dialog, Request, State};

const SECRET: &str = "SECRET-TOKEN-4711";

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/nml/small.nml")
}

/// An app whose library file holds the test collection, with a data folder
/// that has settings, a kit and secrets.
fn app_with_data(name: &str, delay: Duration) -> (Harness, Config) {
    let mut h = Harness::new(name);
    let db = h.dir.join("library.db");
    h.app.browser = Browser::in_file(&db);
    h.app
        .browser
        .library()
        .unwrap()
        .import_nml(fixture())
        .unwrap();
    let data = h.dir.join("data");
    std::fs::create_dir_all(data.join("Kits/one")).unwrap();
    let settings = Settings {
        tempo_range: 16.0,
        buffer_frames: Some(1024),
        ..Settings::default()
    };
    std::fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    std::fs::write(data.join("mappings.json"), b"{\"mappings\":[]}").unwrap();
    std::fs::write(data.join("Kits/one/kit.json"), b"{}").unwrap();
    std::fs::write(data.join("secrets.json"), SECRET).unwrap();
    std::fs::write(data.join("secrets.key"), SECRET).unwrap();
    std::fs::write(data.join("wifi-sync.json"), SECRET).unwrap();
    let config = Config {
        store_file: data.join("backup.json"),
        data_dir: data,
        work_dir: h.dir.join("data/backup-work"),
        library_backup_dir: h.dir.join("Backup"),
        sync_backup_dir: h.dir.join("sync-backups"),
        default_folder: h.dir.join("Documents/Fades Backup"),
        library: None,
        auto_delay: delay,
        keeps: true,
        safety_dir: h.dir.join("fades-sync/backups"),
    };
    h.app.prefs.backup = State::for_test(config.clone());
    (h, config)
}

/// Runs frames until `done` is true.
fn until(h: &mut Harness, what: &str, done: impl Fn(&mut Harness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: {what}"
        );
        h.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn zips(folder: &Path) -> Vec<PathBuf> {
    list(folder, true)
        .backups
        .into_iter()
        .map(|b| b.path)
        .collect()
}

/// `path` is in this test run's own home, never in the person's folders.
fn in_the_test_home(what: &str, path: &Path) {
    let home = crate::dirs::test_home();
    assert!(
        path.starts_with(home),
        "{what} is {}, outside the test home {}",
        path.display(),
        home.display()
    );
    let Some(real) = std::env::home_dir() else {
        return;
    };
    assert_ne!(home, real, "the test home is the person's own");
    for own in [
        "Documents",
        "Library",
        "Music",
        "AppData/Roaming",
        ".local/share",
    ] {
        assert!(
            !path.starts_with(real.join(own)),
            "{what} is {}, in the person's {own}",
            path.display()
        );
    }
}

#[test]
fn the_offline_app_finds_its_folders_in_the_test_home_only() {
    let (app, _renderer) = crate::App::offline();
    let backup = &app.prefs.backup.config;
    let paths = [
        ("the backup folder", backup.default_folder.clone()),
        ("the backup page's file", backup.store_file.clone()),
        ("the data backed up", backup.data_dir.clone()),
        ("the backup work folder", backup.work_dir.clone()),
        ("the old library copies", backup.library_backup_dir.clone()),
        ("the sync backups", backup.sync_backup_dir.clone()),
        ("the sync safety copies", backup.safety_dir.clone()),
        ("the data folder", crate::dirs::data()),
        ("the music folder", crate::dirs::music()),
        ("the settings", crate::prefs::settings_path()),
        ("the library", crate::browser::library_path()),
        ("the mappings", crate::controls::mappings_path()),
        ("the session files", crate::session_files::root()),
        ("the imports", crate::storage::imports_dir()),
        ("the recordings", app.settings.recordings_dir.clone()),
        ("the samples", app.settings.samples_dir.clone()),
        ("the sample sets", app.settings.sets_dir.clone()),
        ("the stems", app.settings.stems_dir.clone()),
    ];
    for (what, path) in &paths {
        in_the_test_home(what, path);
    }
}

#[test]
fn back_up_now_writes_one_verified_zip_without_secrets() {
    let (mut h, config) = app_with_data("backup-now", Duration::from_secs(3600));
    let folder = config.default_folder.clone();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(&mut h, "the zip", |_| zips(&folder).len() == 1);
    until(&mut h, "its record", |h| {
        h.app.prefs.backup.stored().last.is_some()
    });
    let zip = zips(&folder).remove(0);
    let name = zip.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("Fades Backup ")
            && Path::new(&name).extension().is_some_and(|e| e == "zip"),
        "{name}"
    );
    let archive = Archive::open(&zip).unwrap();
    for wanted in [
        "library.sqlite",
        "data/settings.json",
        "data/mappings.json",
        "data/Kits/one/kit.json",
    ] {
        assert!(archive.entry(wanted).is_some(), "{wanted}");
    }
    assert_eq!(archive.manifest.counts["tracks"], 3);
    // No secret, no cache, no working file, and no `.part` left behind.
    for entry in &archive.manifest.files {
        let bytes = archive.read(&entry.path).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(SECRET),
            "{} holds a secret",
            entry.path
        );
        assert!(!entry.path.contains("secret") && !entry.path.contains("wifi-sync"));
        assert!(!entry.path.contains("backup-work") && !entry.path.contains("stem-cache"));
    }
    assert!(
        std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".part"))
    );
    assert!(
        !config
            .work_dir
            .join(format!("library-{}.sqlite", std::process::id()))
            .exists()
    );
    // The page learns of it: the list and the last result.
    until(&mut h, "the list", |h| {
        h.app.prefs.backup.backups.len() == 1
    });
    let last = h.app.prefs.backup.stored().last.clone().unwrap();
    assert!(last.ok && last.bytes > 0);
    // A second one the same day replaces the day's file, never adds one.
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(&mut h, "the second run", |h| {
        h.app.prefs.backup.request.is_none() && !h.app.prefs.backup.busy()
    });
    std::thread::sleep(Duration::from_millis(300));
    h.frame();
    assert_eq!(zips(&folder).len(), 1);
}

#[test]
fn the_daily_backup_runs_once_at_the_start_and_only_when_it_is_on() {
    let (mut h, config) = app_with_data("backup-daily", Duration::ZERO);
    let folder = config.default_folder.clone();
    until(&mut h, "the daily zip", |_| zips(&folder).len() == 1);
    let zip = zips(&folder).remove(0);
    let before = std::fs::metadata(&zip).unwrap().modified().unwrap();
    for _ in 0..30 {
        h.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(std::fs::metadata(&zip).unwrap().modified().unwrap(), before);
    // Switched off: nothing is made.
    let (mut off, config) = app_with_data("backup-off", Duration::ZERO);
    off.app.prefs.backup.stored().daily = false;
    for _ in 0..30 {
        off.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(zips(&config.default_folder), Vec::<PathBuf>::new());
}

#[test]
fn a_failure_shows_once_on_the_page_and_the_next_try_is_not_blocked() {
    let (mut h, config) = app_with_data("backup-fail", Duration::from_secs(3600));
    // A folder that cannot be made: a file stands where it should be.
    std::fs::create_dir_all(config.default_folder.parent().unwrap()).unwrap();
    std::fs::write(&config.default_folder, "a file").unwrap();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(&mut h, "the notice", |h| {
        h.app.prefs.backup.notice.is_some()
    });
    let notice = h.app.prefs.backup.notice.clone().unwrap();
    assert!(notice.contains("cannot be written"), "{notice}");
    assert!(!h.app.prefs.backup.stored().last.clone().unwrap().ok);
    std::fs::remove_file(&config.default_folder).unwrap();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(&mut h, "the zip", |_| {
        zips(&config.default_folder).len() == 1
    });
    until(&mut h, "no notice", |h| h.app.prefs.backup.notice.is_none());
}

#[test]
fn restore_shows_a_dry_run_then_keeps_copies_and_swaps_the_library() {
    let (mut h, config) = app_with_data("backup-restore", Duration::from_secs(3600));
    let folder = config.default_folder.clone();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(&mut h, "the zip", |_| zips(&folder).len() == 1);
    until(&mut h, "its record", |h| {
        h.app.prefs.backup.stored().last.is_some()
    });
    let zip = zips(&folder).remove(0);
    // The library changes after the backup, and so do the settings.
    h.app.browser.library().unwrap().clear_collection().unwrap();
    assert_eq!(
        h.app.browser.library().unwrap().tracks().unwrap(),
        Vec::new()
    );
    h.app.settings.tempo_range = 8.0;
    h.app.settings.buffer_frames = Some(128);
    let live_file = h.dir.join("library.db");
    // The dry run changes nothing.
    h.app.prefs.backup.request = Some(Request::Prepare(zip));
    until(&mut h, "the dry run", |h| {
        matches!(
            h.app.prefs.backup.dialog,
            Some(Dialog::Ready { .. } | Dialog::Failed(_))
        )
    });
    let Some(Dialog::Ready { prepared, .. }) = h.app.prefs.backup.dialog.clone() else {
        panic!("{:?}", h.app.prefs.backup.dialog);
    };
    assert_eq!(prepared.plan.backup.tracks, 3);
    assert_eq!(prepared.plan.here.tracks, 0);
    assert_eq!(prepared.plan.added, 3);
    assert!(prepared.has_settings && prepared.has_mappings);
    assert_eq!(prepared.kits_new, ["one"]);
    assert_eq!(
        h.app.browser.library().unwrap().tracks().unwrap(),
        Vec::new()
    );
    assert_eq!(zips(&folder).len(), 1, "nothing is copied before Restore");
    assert!(live_file.exists() && prepared.target.exists() && prepared.target != live_file);
    // Cancel throws the waiting file away.
    h.app.prefs.backup.request = Some(Request::Cancel);
    h.frame();
    assert!(!prepared.target.exists());
    assert!(h.app.prefs.backup.dialog.is_none());
    // Restore: copies first, then the swap, then the settings.
    h.app.prefs.backup.request = Some(Request::Prepare(zips(&folder).remove(0)));
    until(&mut h, "the dry run again", |h| {
        matches!(h.app.prefs.backup.dialog, Some(Dialog::Ready { .. }))
    });
    h.app.prefs.backup.request = Some(Request::Apply { with_device: false });
    until(&mut h, "the restore", |h| {
        matches!(
            h.app.prefs.backup.dialog,
            Some(Dialog::Done(_) | Dialog::Failed(_))
        )
    });
    let Some(Dialog::Done(text)) = h.app.prefs.backup.dialog.clone() else {
        panic!("{:?}", h.app.prefs.backup.dialog);
    };
    assert!(text.contains("3 tracks"), "{text}");
    assert_eq!(h.app.browser.library().unwrap().tracks().unwrap().len(), 3);
    assert_eq!(
        Library::open(&live_file).unwrap().tracks().unwrap().len(),
        3
    );
    // What was here before is a backup beside the others (the library was
    // empty then), and no uncompressed copy is left; the settings were kept
    // in the sync backups too.
    let before: Vec<_> = list(&folder, true)
        .backups
        .into_iter()
        .filter(|b| split_label(&b.device).1)
        .collect();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].counts["tracks"], 0);
    assert_eq!(zips(&folder).len(), 2);
    assert!(!config.library_backup_dir.exists());
    assert!(std::fs::read_dir(&config.sync_backup_dir).unwrap().count() >= 1);
    // Settings come back, except this device's own.
    assert!((h.app.settings.tempo_range - 16.0).abs() < 1e-9);
    assert_eq!(h.app.settings.buffer_frames, Some(128));
    assert!(
        !h.app
            .prefs
            .backup
            .config
            .work_dir
            .join("restoring.sqlite")
            .exists()
    );
}

#[test]
fn a_damaged_backup_is_refused_before_anything_changes() {
    let (mut h, config) = app_with_data("backup-damaged", Duration::from_secs(3600));
    let folder = config.default_folder.clone();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(&mut h, "the zip", |_| zips(&folder).len() == 1);
    until(&mut h, "its record", |h| {
        h.app.prefs.backup.stored().last.is_some()
    });
    let zip = zips(&folder).remove(0);
    let mut bytes = std::fs::read(&zip).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    std::fs::write(&zip, bytes).unwrap();
    h.app.prefs.backup.request = Some(Request::Prepare(zip));
    until(&mut h, "the refusal", |h| {
        matches!(
            h.app.prefs.backup.dialog,
            Some(Dialog::Ready { .. } | Dialog::Failed(_))
        )
    });
    assert!(matches!(h.app.prefs.backup.dialog, Some(Dialog::Failed(_))));
    assert_eq!(h.app.browser.library().unwrap().tracks().unwrap().len(), 3);
    assert!(!config.work_dir.join("restoring.sqlite").exists());
}

#[test]
fn a_device_without_backups_makes_none_and_still_restores_a_file() {
    let (mut h, config) = app_with_data("backup-none", Duration::from_secs(3600));
    let zip = backed_up(&mut h, &config);
    h.app.prefs.backup.config.keeps = false;
    h.app.prefs.backup.config.auto_delay = Duration::ZERO;
    h.app.browser.library().unwrap().clear_collection().unwrap();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    for _ in 0..10 {
        h.frame();
    }
    assert!(!h.app.prefs.backup.busy());
    dry_run(&mut h, &zip);
    h.app.prefs.backup.request = Some(Request::Apply { with_device: false });
    until(&mut h, "the restore", |h| {
        matches!(
            h.app.prefs.backup.dialog,
            Some(Dialog::Done(_) | Dialog::Failed(_))
        )
    });
    assert!(matches!(h.app.prefs.backup.dialog, Some(Dialog::Done(_))));
    assert_eq!(h.app.browser.library().unwrap().tracks().unwrap().len(), 3);
    assert_eq!(zips(&config.default_folder), [zip]);
    assert!(!config.library_backup_dir.exists());
}

/// An archive named for `label` whose manifest says `device_id` made it.
fn made_by(folder: &Path, label: &str, device_id: &str) -> PathBuf {
    let day = Day::new(2026, 12, 1).unwrap();
    let mut builder = BackupBuilder::create(folder, label, day).unwrap();
    builder.add_bytes("data/settings.json", b"{}").unwrap();
    let meta = Meta {
        device_id: device_id.to_owned(),
        ..Meta::default()
    };
    builder.finish(meta).unwrap().path
}

#[test]
fn a_device_without_backups_removes_its_own_old_ones_at_the_start() {
    let (mut h, config) = app_with_data("backup-removal", Duration::from_secs(3600));
    h.app.prefs.backup.config.keeps = false;
    let id = h.app.prefs.backup.stored().device_id.clone();
    let sync_id = h.app.sync.borrow().device_id().unwrap().to_string();
    std::fs::create_dir_all(&config.library_backup_dir).unwrap();
    let copy = config
        .library_backup_dir
        .join("library_2026y12m01d_08h00m00s.sqlite");
    std::fs::write(&copy, "x").unwrap();
    let own = made_by(&config.default_folder, "iPad", &id);
    let theirs = made_by(&config.default_folder, "Studio Mac", "the-mac");
    let other = config.default_folder.join("notes.txt");
    std::fs::write(&other, "mine").unwrap();
    let safety = made_by(&config.safety_dir, "iPad before-sync-5", &sync_id);
    until(&mut h, "the removal", |_| {
        !copy.exists() && !own.exists() && !safety.exists()
    });
    assert!(theirs.exists() && other.exists());
}

/// A backup of the three test tracks, made now.
fn backed_up(h: &mut Harness, config: &Config) -> PathBuf {
    let folder = config.default_folder.clone();
    h.app.prefs.backup.request = Some(Request::BackUpNow);
    until(h, "the zip", |_| zips(&folder).len() == 1);
    until(h, "its record", |h| {
        h.app.prefs.backup.stored().last.is_some()
    });
    zips(&folder).remove(0)
}

/// Runs the dry run of `zip`.
fn dry_run(h: &mut Harness, zip: &Path) {
    h.app.prefs.backup.dialog = None;
    h.app.prefs.backup.request = Some(Request::Prepare(zip.to_path_buf()));
    until(h, "the dry run", |h| {
        matches!(
            h.app.prefs.backup.dialog,
            Some(Dialog::Ready { .. } | Dialog::Failed(_))
        )
    });
    assert!(
        matches!(h.app.prefs.backup.dialog, Some(Dialog::Ready { .. })),
        "{:?}",
        h.app.prefs.backup.dialog
    );
}

/// Asks to apply the prepared restore and gives what the page then says.
fn applied(h: &mut Harness) -> Dialog {
    h.app.prefs.backup.request = Some(Request::Apply { with_device: false });
    until(h, "the restore", |h| {
        matches!(
            h.app.prefs.backup.dialog,
            Some(Dialog::Done(_) | Dialog::Failed(_))
        )
    });
    h.app.prefs.backup.dialog.clone().unwrap()
}

fn tracks_here(h: &mut Harness) -> usize {
    h.app.browser.library().unwrap().tracks().unwrap().len()
}

/// What a refused restore leaves: the library and the settings as they
/// were, and no waiting file.
fn assert_untouched(h: &mut Harness, config: &Config, said: &Dialog, expected: &str) {
    let Dialog::Failed(text) = said else {
        panic!("{said:?}");
    };
    assert!(text.contains(expected), "{text}");
    assert_eq!(tracks_here(h), 0, "{text}");
    assert!((h.app.settings.tempo_range - 8.0).abs() < 1e-9, "{text}");
    assert!(!config.work_dir.join("restoring.sqlite").exists(), "{text}");
    let live = Library::open(h.dir.join("library.db")).unwrap();
    assert_eq!(live.tracks().unwrap(), Vec::new(), "{text}");
}

#[test]
fn a_restore_that_cannot_keep_or_read_what_it_needs_replaces_nothing() {
    let (mut h, config) = app_with_data("backup-refused", Duration::from_secs(3600));
    let zip = backed_up(&mut h, &config);
    h.app.browser.library().unwrap().clear_collection().unwrap();
    h.app.settings.tempo_range = 8.0;

    // No place for the backup of what is here.
    dry_run(&mut h, &zip);
    let blocked = h.dir.join("blocked");
    std::fs::write(&blocked, "a file").unwrap();
    h.app.prefs.backup.stored().folder = Some(blocked.to_string_lossy().into_owned());
    let said = applied(&mut h);
    assert_untouched(&mut h, &config, &said, "Could not back up what is here");
    h.app.prefs.backup.stored().folder = None;

    // No place for the copy of the current settings.
    dry_run(&mut h, &zip);
    std::fs::write(&config.sync_backup_dir, "a file").unwrap();
    let said = applied(&mut h);
    assert_untouched(&mut h, &config, &said, "copy of the current settings");
    std::fs::remove_file(&config.sync_backup_dir).unwrap();

    // The new library file is damaged after the dry run.
    dry_run(&mut h, &zip);
    std::fs::write(config.work_dir.join("restoring.sqlite"), vec![0x5a; 4096]).unwrap();
    let said = applied(&mut h);
    assert_untouched(&mut h, &config, &said, "The current library is as it was");

    // The backup goes away between the dry run and Restore.
    dry_run(&mut h, &zip);
    std::fs::remove_file(&zip).unwrap();
    let Dialog::Failed(why) = applied(&mut h) else {
        panic!("applied a backup that is gone");
    };
    assert_ne!(why, "");
    assert_eq!(tracks_here(&mut h), 0);
}

#[test]
fn a_restore_is_refused_while_a_deck_plays() {
    let (mut h, config) = app_with_data("backup-playing", Duration::from_secs(3600));
    let zip = backed_up(&mut h, &config);
    h.app.browser.library().unwrap().clear_collection().unwrap();
    h.app.settings.tempo_range = 8.0;
    dry_run(&mut h, &zip);
    let song = super::silent_wav(&h.dir, "Sam");
    h.app.open_file(0, song);
    h.until_engine("deck A has the file", |s| s.decks[0].loaded);
    h.press(fades_control::Action::PlayPause { deck: 0 });
    h.until("deck A plays", |app| app.playing[0]);
    let here = tracks_here(&mut h);
    let said = applied(&mut h);
    let Dialog::Failed(text) = said else {
        panic!("{said:?}");
    };
    assert!(text.contains("A deck is playing"), "{text}");
    assert_eq!(tracks_here(&mut h), here);
    assert!((h.app.settings.tempo_range - 8.0).abs() < 1e-9);
    assert!(!config.library_backup_dir.exists());
    assert!(!config.work_dir.join("restoring.sqlite").exists());
}

#[test]
fn unreadable_parts_of_a_backup_are_said_and_leave_what_is_here() {
    let (mut h, config) = app_with_data("backup-bad-parts", Duration::from_secs(3600));
    // The backup is sound as a file, but three of its parts are not.
    let data = &config.data_dir;
    std::fs::write(data.join("settings.json"), "{\"tempo_range\": 1").unwrap();
    std::fs::write(data.join("mappings.json"), "not mappings").unwrap();
    std::fs::write(
        data.join("Kits/one/kit.json"),
        r#"{"name":"Sam","sounds":[{"name":"x","file":"gone.wav"}]}"#,
    )
    .unwrap();
    let zip = backed_up(&mut h, &config);
    // This device has its own kit of that folder name.
    let kits = h.dir.join("LiveKits");
    std::fs::create_dir_all(kits.join("one")).unwrap();
    let own = r#"{"name":"Mine","sounds":[]}"#;
    std::fs::write(kits.join("one/kit.json"), own).unwrap();
    h.app.fx.kits = crate::kits::KitLibrary::open(kits.clone());
    h.app.settings.tempo_range = 8.0;
    h.app.browser.library().unwrap().clear_collection().unwrap();
    dry_run(&mut h, &zip);
    let said = applied(&mut h);
    let Dialog::Done(text) = said else {
        panic!("{said:?}");
    };
    for part in [
        "The settings were not restored",
        "The mappings were not restored",
        "Kit one was not restored",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert_eq!(tracks_here(&mut h), 3, "the library part is sound");
    assert!((h.app.settings.tempo_range - 8.0).abs() < 1e-9);
    assert_eq!(
        std::fs::read_to_string(kits.join("one/kit.json")).unwrap(),
        own
    );
    assert_eq!(std::fs::read_dir(&kits).unwrap().count(), 1, "no leftovers");
}

#[test]
fn a_library_that_does_not_open_is_restored_and_kept_aside() {
    let (mut h, config) = app_with_data("backup-damaged", Duration::from_secs(3600));
    let zip = backed_up(&mut h, &config);
    let db = h.dir.join("library.db");
    h.app.browser = Browser::in_memory();
    let damaged = b"no library here".repeat(400);
    std::fs::write(&db, &damaged).unwrap();
    for side in ["-wal", "-shm"] {
        drop(std::fs::remove_file(
            h.dir.join(format!("library.db{side}")),
        ));
    }
    h.app.browser = Browser::damaged_at(&db);
    dry_run(&mut h, &zip);
    let Dialog::Done(text) = applied(&mut h) else {
        panic!("{:?}", h.app.prefs.backup.dialog);
    };
    assert!(text.contains("did not open is kept as"), "{text}");
    assert_eq!(tracks_here(&mut h), 3);
    assert_eq!(
        std::fs::read(h.dir.join("library.db.damaged")).unwrap(),
        damaged
    );
    assert_eq!(Library::open(&db).unwrap().tracks().unwrap().len(), 3);
}

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as Sql;
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::FileOptions;

use super::*;
use crate::Library;

/// A folder for one test, removed when it ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fades-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn day(y: i32, m: u32, d: u32) -> Day {
    Day::new(y, m, d).unwrap()
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/nml/small.nml")
}

/// The synthetic library: the test collection with cues and playlists, a
/// history session, identities, play counts, an overview and transients.
fn library_at(path: &Path) -> Library {
    let mut lib = Library::open(path).unwrap();
    lib.import_nml(fixture()).unwrap();
    let ids: Vec<i64> = lib.tracks().unwrap().iter().map(|t| t.id).collect();
    for (n, id) in ids.iter().enumerate() {
        lib.conn
            .execute(
                "UPDATE tracks SET uid = ?2, playcount = ?3, overview = x'0102' WHERE id = ?1",
                rusqlite::params![id, format!("uid{n}"), n as i64 + 4],
            )
            .unwrap();
        lib.conn
            .execute(
                "INSERT INTO transients (track_id, data) VALUES (?1, x'0304')",
                [id],
            )
            .unwrap();
    }
    let session = lib
        .start_history_session(crate::clock::LocalTime::now())
        .unwrap();
    lib.add_history_entry(session, ids[0], 1, crate::clock::LocalTime::now())
        .unwrap();
    lib
}

fn meta(waveforms: bool) -> Meta {
    Meta {
        app_version: "0.0.1".to_owned(),
        device_id: "abc".to_owned(),
        device_name: "Studio Mac".to_owned(),
        created_unix: 1_700_000_000,
        waveforms,
        counts: BTreeMap::new(),
    }
}

/// A backup of `lib` for `when` in `folder`, as the app makes it.
fn make_backup(folder: &Path, lib: &Library, when: Day, waveforms: bool) -> Listed {
    let copy = folder.join("copy.sqlite");
    std::fs::create_dir_all(folder).unwrap();
    lib.backup_copy(&copy, waveforms).unwrap();
    let mut b = BackupBuilder::create(folder, "Studio Mac", when).unwrap();
    b.add_file(LIBRARY_ENTRY, &copy).unwrap();
    b.add_bytes("data/settings.json", b"{\"a\":1}").unwrap();
    b.add_bytes("data/Kits/one/kit.json", b"{}").unwrap();
    let listed = b.finish(meta(waveforms)).unwrap();
    std::fs::remove_file(copy).unwrap();
    listed
}

/// Every row of the tables a backup is about, as text: what "equal content"
/// means.
fn content(lib: &Library, with_waveforms: bool) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for table in [
        "tracks",
        "cues",
        "nodes",
        "playlist_entries",
        "history_sessions",
        "history_entries",
        "sample_sets",
        "transients",
    ] {
        let mut cols: Vec<String> = lib
            .conn
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([table], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        if !with_waveforms {
            cols.retain(|c| c != "overview");
        }
        let sql = format!("SELECT {} FROM {table} ORDER BY rowid", cols.join(", "));
        let mut stmt = lib.conn.prepare(&sql).unwrap();
        let rows = stmt
            .query_map([], |r| {
                let mut line = String::new();
                for i in 0..cols.len() {
                    let _ = write!(line, "{:?}|", r.get::<_, Sql>(i)?);
                }
                Ok(line)
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        out.push((table.to_owned(), rows));
    }
    out
}

/// A zip made by hand: entries, then a manifest value as the last entry.
fn hand_zip(path: &Path, entries: &[(&str, &[u8])], manifest: Option<Value>) {
    let file = std::fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    for (name, bytes) in entries {
        zip.start_file(*name, FileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    if let Some(m) = manifest {
        zip.start_file(MANIFEST, FileOptions::default()).unwrap();
        zip.write_all(&serde_json::to_vec(&m).unwrap()).unwrap();
    }
    zip.finish().unwrap();
}

fn line(name: &str, bytes: &[u8]) -> Value {
    json!({"path": name, "sha256": sha256_hex(bytes), "size": bytes.len()})
}

fn no_live() -> Live {
    Live::default()
}

#[test]
fn a_backup_restores_into_an_empty_library_with_the_same_content() {
    let dir = Dir::new("roundtrip");
    let lib = library_at(&dir.path().join("live.sqlite"));
    let folder = dir.path().join("Fades Backup");
    let listed = make_backup(&folder, &lib, day(2026, 12, 8), true);
    assert_eq!(
        listed.path.file_name().unwrap().to_string_lossy(),
        "Fades Backup Studio Mac 2026-12-08.zip"
    );
    assert!(
        !folder
            .join("Fades Backup Studio Mac 2026-12-08.zip.part")
            .exists()
    );
    let archive = Archive::open(&listed.path).unwrap();
    assert!(archive.entry(LIBRARY_ENTRY).is_some());
    assert_eq!(archive.read("data/settings.json").unwrap(), b"{\"a\":1}");
    assert_eq!(archive.under("data/Kits"), ["data/Kits/one/kit.json"]);
    let target = dir.path().join("restored.sqlite");
    let plan = archive
        .prepare_library(&no_live(), &|_| true, &target)
        .unwrap();
    let restored = Library::open(&target).unwrap();
    assert_eq!(plan.backup, lib.live_for_restore().unwrap().counts);
    assert_eq!(plan.backup.tracks, 3);
    assert!(plan.backup.cues > 0 && plan.backup.playlists > 0 && plan.backup.history_sessions == 1);
    assert_eq!((plan.added, plan.missing_audio), (3, 0));
    assert_eq!(content(&lib, true), content(&restored, true));
}

#[test]
fn without_waveform_data_the_copy_leaves_out_overview_and_transients() {
    let dir = Dir::new("waveforms");
    let lib = library_at(&dir.path().join("live.sqlite"));
    let listed = make_backup(dir.path(), &lib, day(2026, 12, 8), false);
    assert!(!listed.waveforms);
    let target = dir.path().join("restored.sqlite");
    Archive::open(&listed.path)
        .unwrap()
        .prepare_library(&no_live(), &|_| true, &target)
        .unwrap();
    let restored = Library::open(&target).unwrap();
    assert_eq!(content(&lib, false)[..7], content(&restored, false)[..7]);
    let left: i64 = restored
        .conn
        .query_row("SELECT COUNT(*) FROM transients", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
    let overview: Option<Vec<u8>> = restored
        .conn
        .query_row("SELECT overview FROM tracks LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(overview, None);
    // The live library keeps its own.
    let live: Option<Vec<u8>> = lib
        .conn
        .query_row("SELECT overview FROM tracks LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert!(live.is_some());
}

#[test]
fn a_changed_entry_makes_the_backup_invalid_and_never_listed() {
    let dir = Dir::new("hash");
    let ok = b"{\"a\":1}";
    let path = dir.path().join(file_name("Mac", day(2026, 12, 8)));
    // The same size, other bytes.
    hand_zip(
        &path,
        &[("data/settings.json", b"{\"a\":2}")],
        Some(json!({
            "format": 1, "files": [line("data/settings.json", ok)]
        })),
    );
    assert!(matches!(Archive::open(&path), Err(BackupError::Damaged(_))));
    // Quick looks cannot see a hash, a full one does.
    assert!(Archive::open_quick(&path).is_ok());
    assert_eq!(list(dir.path(), false).backups.len(), 1);
    assert_eq!(list(dir.path(), true).backups.len(), 0);
    assert_eq!(list(dir.path(), true).ignored, 1);
    // Another size.
    hand_zip(
        &path,
        &[("data/settings.json", b"{\"a\":22}")],
        Some(json!({
            "format": 1, "files": [line("data/settings.json", ok)]
        })),
    );
    assert!(matches!(Archive::open(&path), Err(BackupError::Damaged(_))));
    assert!(Archive::open_quick(&path).is_err());
}

#[test]
fn a_zip_without_a_valid_manifest_is_not_a_backup() {
    let dir = Dir::new("partial");
    let path = dir.path().join("a.zip");
    hand_zip(&path, &[("data/settings.json", b"{}")], None);
    assert!(matches!(Archive::open(&path), Err(BackupError::NoManifest)));
    // The manifest must be the last entry.
    let file = std::fs::File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    zip.start_file(MANIFEST, FileOptions::default()).unwrap();
    zip.write_all(&serde_json::to_vec(&json!({"format": 1, "files": [line("x", b"")]})).unwrap())
        .unwrap();
    zip.start_file("x", FileOptions::default()).unwrap();
    zip.finish().unwrap();
    assert!(matches!(Archive::open(&path), Err(BackupError::NoManifest)));
    // Cut short, or not a zip at all.
    let lib_dir = Dir::new("partial2");
    let lib = library_at(&lib_dir.path().join("live.sqlite"));
    let listed = make_backup(lib_dir.path(), &lib, day(2026, 12, 8), true);
    let bytes = std::fs::read(&listed.path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    assert!(Archive::open(&path).is_err());
    std::fs::write(&path, b"hello").unwrap();
    assert!(Archive::open(&path).is_err());
    // A manifest that is not JSON.
    let file = std::fs::File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    zip.start_file(MANIFEST, FileOptions::default()).unwrap();
    zip.write_all(b"{\"format\":1,").unwrap();
    zip.finish().unwrap();
    assert!(matches!(
        Archive::open(&path),
        Err(BackupError::BadManifest(_))
    ));
    // A builder that never finished leaves nothing.
    let mut b = BackupBuilder::create(dir.path(), "Mac", day(2026, 12, 9)).unwrap();
    b.add_bytes("data/settings.json", b"{}").unwrap();
    drop(b);
    assert!(!dir.path().join("Fades Backup Mac 2026-12-09.zip").exists());
    assert!(
        !dir.path()
            .join("Fades Backup Mac 2026-12-09.zip.part")
            .exists()
    );
}

#[test]
fn an_older_and_a_newer_manifest_are_read() {
    let dir = Dir::new("versions");
    let path = dir.path().join("a.zip");
    let body: &[u8] = b"{}";
    hand_zip(
        &path,
        &[("data/settings.json", body)],
        Some(json!({
            "format": 1, "files": [line("data/settings.json", body)]
        })),
    );
    let older = Archive::open(&path).unwrap();
    assert_eq!(older.manifest.device_name, "");
    assert!(older.manifest.counts.is_empty());
    hand_zip(
        &path,
        &[("data/settings.json", body), ("later/x.bin", b"1")],
        Some(json!({
            "format": 2, "signature": "later", "future": {"a": 1},
            "files": [
                {"path": "data/settings.json", "sha256": sha256_hex(body), "size": 2, "compression": "zstd"},
                line("later/x.bin", b"1")
            ]
        })),
    );
    let newer = Archive::open(&path).unwrap();
    assert_eq!(newer.manifest.format, 2);
    assert_eq!(newer.read("data/settings.json").unwrap(), body);
    hand_zip(&path, &[], Some(json!({"format": 0, "files": []})));
    assert!(matches!(
        Archive::open(&path),
        Err(BackupError::BadManifest(_))
    ));
}

#[test]
fn entry_names_that_leave_the_backup_are_refused() {
    for bad in [
        "../x",
        "a/../../x",
        "/etc/passwd",
        "C:/evil",
        "a\\b",
        "a//b",
        "./a",
        "",
        ".hidden",
        "a/.hidden",
        "tab\tname",
        "dir/",
        MANIFEST,
    ] {
        assert!(check_rel(bad).is_err(), "{bad:?} was accepted");
    }
    for good in [
        LIBRARY_ENTRY,
        "data/Kits/My Kit/kit.json",
        "data/settings.json",
    ] {
        assert!(check_rel(good).is_ok(), "{good:?} was refused");
    }
    let dir = Dir::new("names");
    let path = dir.path().join("a.zip");
    for name in ["../outside", "/abs", "a\\b", "x/../../y"] {
        hand_zip(
            &path,
            &[(name, b"x")],
            Some(json!({
                "format": 1, "files": [line(name, b"x")]
            })),
        );
        assert!(
            matches!(Archive::open(&path), Err(BackupError::Unsafe(_))),
            "{name}"
        );
        assert_eq!(list(dir.path(), false).backups, Vec::new());
    }
    let mut b = BackupBuilder::create(dir.path(), "Mac", day(2026, 1, 1)).unwrap();
    assert!(b.add_bytes("../outside", b"x").is_err());
    assert!(b.add_bytes("a.txt", b"x").is_ok());
    assert!(b.add_bytes("a.txt", b"y").is_err());
    assert!(!dir.path().parent().unwrap().join("outside").exists());
}

#[test]
fn links_and_encrypted_looking_entries_are_refused() {
    let dir = Dir::new("links");
    let path = dir.path().join("a.zip");
    let file = std::fs::File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    zip.add_symlink("data/link", "/etc/passwd", FileOptions::default())
        .unwrap();
    zip.start_file(MANIFEST, FileOptions::default()).unwrap();
    zip.write_all(
        &serde_json::to_vec(&json!({
            "format": 1, "files": [line("data/link", b"/etc/passwd")]
        }))
        .unwrap(),
    )
    .unwrap();
    zip.finish().unwrap();
    assert!(matches!(Archive::open(&path), Err(BackupError::Unsafe(_))));
}

#[test]
fn a_zip_with_far_too_many_entries_is_refused_before_anything_is_read() {
    let dir = Dir::new("bomb");
    let path = dir.path().join("a.zip");
    let file = std::fs::File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    let mut files = Vec::new();
    for i in 0..(MAX_ENTRIES + 5) {
        let name = format!("data/{i}");
        zip.start_file(&name, FileOptions::default()).unwrap();
        files.push(line(&name, b""));
    }
    zip.start_file(MANIFEST, FileOptions::default()).unwrap();
    zip.write_all(&serde_json::to_vec(&json!({"format": 1, "files": files})).unwrap())
        .unwrap();
    zip.finish().unwrap();
    assert!(matches!(Archive::open(&path), Err(BackupError::TooBig)));
    // An entry the manifest does not list is as bad.
    hand_zip(
        &path,
        &[("data/a", b"1"), ("data/b", b"2")],
        Some(json!({
            "format": 1, "files": [line("data/a", b"1")]
        })),
    );
    assert!(Archive::open(&path).is_err());
}

#[test]
fn restoring_builds_beside_the_live_file_and_never_changes_it() {
    let dir = Dir::new("live");
    let live_path = dir.path().join("live.sqlite");
    let lib = library_at(&live_path);
    let listed = make_backup(
        &dir.path().join("Fades Backup"),
        &lib,
        day(2026, 12, 8),
        true,
    );
    let live = lib.live_for_restore().unwrap();
    lib.conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let before = std::fs::read(&live_path).unwrap();
    let archive = Archive::open(&listed.path).unwrap();
    let target = dir.path().join("new.sqlite");
    archive.prepare_library(&live, &|_| true, &target).unwrap();
    assert_eq!(std::fs::read(&live_path).unwrap(), before);
    // Never built over an existing file, the live one least.
    assert!(
        archive
            .prepare_library(&live, &|_| true, &live_path)
            .is_err()
    );
    assert!(archive.prepare_library(&live, &|_| true, &target).is_err());
    assert_eq!(std::fs::read(&live_path).unwrap(), before);
    assert!(target.exists());
}

#[test]
fn a_failed_restore_leaves_nothing_behind() {
    let dir = Dir::new("failed");
    let path = dir.path().join(file_name("Mac", day(2026, 12, 8)));
    hand_zip(
        &path,
        &[("data/settings.json", b"{}")],
        Some(json!({
            "format": 1, "files": [line("data/settings.json", b"{}")]
        })),
    );
    let archive = Archive::open(&path).unwrap();
    let target = dir.path().join("new.sqlite");
    assert!(matches!(
        archive.prepare_library(&no_live(), &|_| true, &target),
        Err(BackupError::Incomplete(_))
    ));
    // A library entry that is not a database.
    hand_zip(
        &path,
        &[(LIBRARY_ENTRY, b"not a database at all, not at all")],
        Some(json!({
            "format": 1, "files": [line(LIBRARY_ENTRY, b"not a database at all, not at all")]
        })),
    );
    let archive = Archive::open(&path).unwrap();
    assert!(
        archive
            .prepare_library(&no_live(), &|_| true, &target)
            .is_err()
    );
    assert!(!target.exists());
}

fn live_of(tracks: &[(&str, &str)]) -> Live {
    Live {
        tracks: tracks
            .iter()
            .map(|(uid, path)| LiveTrack {
                uid: (!uid.is_empty()).then(|| (*uid).to_owned()),
                path: (*path).to_owned(),
            })
            .collect(),
        counts: Counts {
            tracks: tracks.len() as u64,
            ..Counts::default()
        },
    }
}

fn paths_of(path: &Path) -> BTreeMap<String, String> {
    Library::open(path)
        .unwrap()
        .tracks()
        .unwrap()
        .into_iter()
        .map(|t| (t.title, t.path))
        .collect()
}

#[test]
fn tracks_are_tied_to_this_devices_audio_by_path_then_identity() {
    let dir = Dir::new("mapping");
    let lib = library_at(&dir.path().join("live.sqlite"));
    let tracks = lib.tracks().unwrap();
    let listed = make_backup(dir.path(), &lib, day(2026, 12, 8), true);
    let archive = Archive::open(&listed.path).unwrap();
    // This device has the first track's audio elsewhere (same content), the
    // second at the same path, and not the third.
    let live = live_of(&[
        ("uid0", "/here/first.flac"),
        ("", &tracks[1].path),
        ("uid9", "/here/other.flac"),
    ]);
    let here = tracks[1].path.clone();
    let exists = move |p: &str| p == "/here/first.flac" || p == here;
    let target = dir.path().join("new.sqlite");
    let plan = archive.prepare_library(&live, &exists, &target).unwrap();
    assert_eq!((plan.by_uid, plan.by_path, plan.added), (1, 1, 1));
    assert_eq!((plan.only_here, plan.missing_audio), (1, 1));
    assert_eq!(plan.missing_examples.len(), 1);
    let paths = paths_of(&target);
    assert_eq!(paths[&tracks[0].title], "/here/first.flac");
    assert_eq!(paths[&tracks[1].title], tracks[1].path);
    assert_eq!(paths[&tracks[2].title], tracks[2].path);
}

#[test]
fn two_backup_tracks_never_end_on_one_path() {
    let dir = Dir::new("collide");
    let lib = library_at(&dir.path().join("live.sqlite"));
    let tracks = lib.tracks().unwrap();
    lib.conn
        .execute(
            "UPDATE tracks SET uid = 'same' WHERE id IN (?1, ?2)",
            [tracks[0].id, tracks[1].id],
        )
        .unwrap();
    let listed = make_backup(dir.path(), &lib, day(2026, 12, 8), true);
    let archive = Archive::open(&listed.path).unwrap();
    let target = dir.path().join("new.sqlite");
    archive
        .prepare_library(&live_of(&[("same", "/here/one.flac")]), &|_| true, &target)
        .unwrap();
    let mut paths: Vec<String> = paths_of(&target).into_values().collect();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 3);
    assert!(paths.contains(&"/here/one.flac".to_owned()));
}

#[test]
fn the_swap_puts_the_new_file_in_place_and_keeps_the_library_open() {
    let dir = Dir::new("swap");
    let live_path = dir.path().join("live.sqlite");
    let mut lib = library_at(&live_path);
    let listed = make_backup(dir.path(), &lib, day(2026, 12, 8), true);
    lib.conn.execute("DELETE FROM tracks", []).unwrap();
    assert_eq!(lib.tracks().unwrap(), Vec::new());
    let live = lib.live_for_restore().unwrap();
    let target = dir.path().join("new.sqlite");
    Archive::open(&listed.path)
        .unwrap()
        .prepare_library(&live, &|_| true, &target)
        .unwrap();
    lib.adopt_file(&target).unwrap();
    assert_eq!(lib.tracks().unwrap().len(), 3);
    assert!(!target.exists());
    assert_eq!(
        Library::open(&live_path).unwrap().tracks().unwrap().len(),
        3
    );
    assert_eq!(
        lib.file_path().unwrap().canonicalize().unwrap(),
        live_path.canonicalize().unwrap()
    );
    let mut memory = Library::open_in_memory().unwrap();
    assert!(memory.adopt_file(&live_path).is_err());
}

#[test]
fn a_missing_or_empty_new_file_never_replaces_the_library() {
    let dir = Dir::new("swap-nothing");
    let live_path = dir.path().join("live.sqlite");
    let mut lib = library_at(&live_path);
    let tracks = lib.tracks().unwrap().len();
    let new = dir.path().join("restoring.sqlite");
    assert!(lib.adopt_file(&new).is_err(), "no file");
    assert!(!new.exists(), "none is made");
    std::fs::write(&new, b"").unwrap();
    assert!(lib.adopt_file(&new).is_err(), "an empty file");
    std::fs::remove_file(&new).unwrap();
    rusqlite::Connection::open(&new)
        .unwrap()
        .execute_batch("CREATE TABLE other (x)")
        .unwrap();
    assert!(lib.adopt_file(&new).is_err(), "another database");
    assert_eq!(lib.tracks().unwrap().len(), tracks);
    assert_eq!(
        Library::open(&live_path).unwrap().tracks().unwrap().len(),
        tracks
    );
}

#[test]
fn a_second_backup_on_the_same_day_replaces_the_first_only_once_it_verified() {
    let dir = Dir::new("same-day");
    let lib = library_at(&dir.path().join("live.sqlite"));
    let folder = dir.path().join("Fades Backup");
    let first = make_backup(&folder, &lib, day(2026, 12, 8), true);
    let first_bytes = std::fs::read(&first.path).unwrap();
    // A second one that fails (an entry named badly) leaves the first.
    let mut b = BackupBuilder::create(&folder, "Studio Mac", day(2026, 12, 8)).unwrap();
    assert!(b.add_bytes("../x", b"1").is_err());
    drop(b);
    assert_eq!(std::fs::read(&first.path).unwrap(), first_bytes);
    // One that finishes replaces it.
    lib.conn
        .execute("UPDATE tracks SET rating = 3", [])
        .unwrap();
    let second = make_backup(&folder, &lib, day(2026, 12, 8), true);
    assert_eq!(second.path, first.path);
    assert_ne!(std::fs::read(&second.path).unwrap(), first_bytes);
    assert_eq!(list(&folder, true).backups.len(), 1);
}

#[test]
fn names_and_days() {
    assert_eq!(
        parse_name("Fades Backup Studio Mac 2026-12-08.zip"),
        Some(("Studio Mac".to_owned(), day(2026, 12, 8)))
    );
    for no in [
        "Fades Backup 2026-12-08.zip",
        "Fades Backup X 2026-13-08.zip",
        "Fades Backup X 2026-02-30.zip",
        "Fades Backup X 2026-12-08.zip.part",
        "fades backup X 2026-12-08.zip",
        "notes.zip",
    ] {
        assert!(parse_name(no).is_none(), "{no}");
    }
    assert!(Day::new(2024, 2, 29).is_some() && Day::new(2100, 2, 29).is_none());
    assert!(Day::new(2000, 2, 29).is_some());
    assert_eq!(day(1970, 1, 1).ordinal(), 0);
    assert_eq!(day(2024, 3, 1).ordinal() - day(2024, 2, 28).ordinal(), 2);
    assert_eq!(day(2023, 3, 1).ordinal() - day(2023, 2, 28).ordinal(), 1);
    assert_eq!(time::iso(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(device_label("Studio Mac", "id"), "Studio Mac");
    assert_eq!(device_label("a/b:c*d", "id"), "a_b_c_d");
    assert_eq!(device_label("???", "xyz-1"), "xyz1");
    assert_eq!(device_label("  ", ""), "device");
    assert!(device_label(&"x".repeat(300), "id").len() <= 60);
}

fn kept(days: &[Day], today: Day) -> Vec<Day> {
    let gone = to_delete(days, today);
    days.iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, d)| *d)
        .collect()
}

#[test]
fn one_a_day_for_seven_days_then_one_a_month_for_six_months() {
    let today = day(2026, 12, 8);
    // Every day of April to December 8.
    let mut days = Vec::new();
    for (m, last) in (4..=11).map(|m| (m, 30)).chain([(12, 8)]) {
        for d in 1..=last {
            days.push(day(2026, m, d));
        }
    }
    let mut wanted: Vec<Day> = (6..=11).map(|m| day(2026, m, 30)).collect();
    // The last seven days: Dec 2 to 8. April and May are too old.
    wanted.extend((2..=8).map(|d| day(2026, 12, d)));
    assert_eq!(kept(&days, today), wanted);
}

#[test]
fn the_window_edges_and_the_newest_of_all() {
    let today = day(2026, 12, 20);
    // The 14th is the seventh day, the 13th is out and not its month's newest.
    let days = [day(2026, 12, 13), day(2026, 12, 14), day(2026, 12, 20)];
    assert_eq!(to_delete(&days, today), [0]);
    // Months after the sixth go, but never the newest of all.
    let old = [day(2020, 1, 1), day(2020, 3, 1)];
    assert_eq!(to_delete(&old, today), [0]);
    assert_eq!(to_delete(&[day(2020, 1, 1)], today), Vec::<usize>::new());
    assert_eq!(to_delete(&[], today), Vec::<usize>::new());
}

#[test]
fn gaps_month_boundaries_and_leap_days() {
    let today = day(2024, 3, 20);
    let days = [
        day(2024, 1, 3),
        day(2024, 1, 31),
        day(2024, 2, 10),
        day(2024, 2, 29),
        day(2024, 3, 1),
        day(2024, 3, 19),
    ];
    let left = kept(&days, today);
    // January keeps its newest, February its newest (the leap day), March the
    // one in the window.
    assert_eq!(left, [day(2024, 1, 31), day(2024, 2, 29), day(2024, 3, 19)]);
    // Across a year boundary, and a gap of months.
    let today = day(2025, 1, 10);
    let days = [
        day(2024, 11, 2),
        day(2024, 11, 30),
        day(2024, 12, 1),
        day(2025, 1, 9),
    ];
    assert_eq!(
        kept(&days, today),
        [day(2024, 11, 30), day(2024, 12, 1), day(2025, 1, 9)]
    );
}

#[test]
fn a_clock_that_went_backwards_never_costs_a_backup() {
    // Today is earlier than the newest backups.
    let today = day(2026, 6, 1);
    let days = [
        day(2026, 12, 1),
        day(2026, 12, 2),
        day(2027, 1, 5),
        day(2026, 5, 1),
    ];
    assert_eq!(to_delete(&days, today), Vec::<usize>::new());
    let mixed = [day(2026, 3, 3), day(2026, 3, 9), day(2026, 12, 2)];
    let gone: Vec<Day> = to_delete(&mixed, today)
        .into_iter()
        .map(|i| mixed[i])
        .collect();
    assert_eq!(gone, [day(2026, 3, 3)]);
}

fn tiny(folder: &Path, device: &str, when: Day) -> PathBuf {
    let mut b = BackupBuilder::create(folder, device, when).unwrap();
    b.add_bytes("data/settings.json", b"{}").unwrap();
    b.finish(meta(true)).unwrap().path
}

#[test]
fn retention_works_per_device_and_leaves_foreign_and_invalid_files_alone() {
    let dir = Dir::new("retention");
    let f = dir.path();
    let today = day(2026, 12, 8);
    let a: Vec<PathBuf> = [
        day(2026, 9, 3),
        day(2026, 9, 20),
        day(2026, 11, 1),
        day(2026, 12, 7),
        day(2026, 12, 8),
    ]
    .into_iter()
    .map(|d| tiny(f, "Mac", d))
    .collect();
    let b: Vec<PathBuf> = [day(2026, 9, 5), day(2026, 12, 8)]
        .into_iter()
        .map(|d| tiny(f, "Tablet", d))
        .collect();
    // Foreign files, one with a name like ours.
    std::fs::write(f.join("notes.txt"), "mine").unwrap();
    std::fs::write(f.join("holiday.zip"), "not ours").unwrap();
    let fake = f.join(file_name("Mac", day(2026, 8, 1)));
    std::fs::write(&fake, "no manifest").unwrap();
    std::fs::create_dir(f.join(file_name("Mac", day(2026, 7, 1)))).unwrap();
    let done = apply_retention(f, today, Some(&a[4]));
    assert_eq!((done.removed, done.failed), (1, 0));
    assert!(!a[0].exists(), "September's older Mac backup goes");
    assert!(a[1].exists() && a[2].exists() && a[3].exists() && a[4].exists());
    assert!(b[0].exists() && b[1].exists(), "one a month per device");
    for kept in ["notes.txt", "holiday.zip"] {
        assert!(f.join(kept).exists());
    }
    assert!(fake.exists());
    assert!(f.join(file_name("Mac", day(2026, 7, 1))).is_dir());
}

#[test]
fn the_copy_before_a_restore_ages_with_its_device() {
    let dir = Dir::new("retention-before-restore");
    let f = dir.path();
    let label = before_restore_label("Mac", 1_700_000_000);
    assert_eq!(split_label(&label), ("Mac", true));
    assert_eq!(split_label("Mac"), ("Mac", false));
    let before = tiny(f, &label, day(2026, 9, 3));
    let later = tiny(f, "Mac", day(2026, 9, 20));
    let done = apply_retention(f, day(2026, 12, 8), Some(&later));
    assert_eq!(done.removed, 1);
    assert!(!before.exists() && later.exists());
}

#[test]
fn a_damaged_backup_never_counts_and_never_costs_a_good_one() {
    let dir = Dir::new("retention-damaged");
    let f = dir.path();
    let today = day(2026, 12, 8);
    let old = tiny(f, "Mac", day(2026, 9, 3));
    let newer = tiny(f, "Mac", day(2026, 9, 20));
    let fresh = tiny(f, "Mac", day(2026, 12, 8));
    // The newest September backup is damaged (a file of the same size and
    // another hash), so the older good one is the month's.
    let name = "data/settings.json";
    hand_zip(
        &newer,
        &[(name, b"{x}")],
        Some(json!({
            "format": 1, "files": [line(name, b"{}")]
        })),
    );
    let done = apply_retention(f, today, Some(&fresh));
    assert_eq!(done.removed, 0);
    assert!(old.exists() && newer.exists() && fresh.exists());
}

#[test]
fn the_only_backup_is_never_deleted() {
    let dir = Dir::new("retention-one");
    let only = tiny(dir.path(), "Mac", day(2020, 1, 1));
    assert_eq!(
        apply_retention(dir.path(), day(2026, 12, 8), None).removed,
        0
    );
    assert!(only.exists());
}

#[test]
fn a_library_that_does_not_open_is_set_aside_and_the_restored_one_takes_its_place() {
    let dir = Dir::new("swap-damaged");
    let live_path = dir.path().join("live.sqlite");
    let lib = library_at(&live_path);
    let listed = make_backup(dir.path(), &lib, day(2026, 12, 8), true);
    drop(lib);
    let damaged = b"not a library any more".repeat(400);
    std::fs::write(&live_path, &damaged).unwrap();
    let target = dir.path().join("new.sqlite");
    Archive::open(&listed.path)
        .unwrap()
        .prepare_library(&Live::default(), &|_| true, &target)
        .unwrap();
    let missing = dir.path().join("missing.sqlite");
    assert!(replace_damaged(&live_path, &missing).is_err());
    assert_eq!(std::fs::read(&live_path).unwrap(), damaged, "as it was");
    let (lib, aside) = replace_damaged(&live_path, &target).unwrap();
    assert_eq!(lib.tracks().unwrap().len(), 3);
    assert_eq!(std::fs::read(&aside).unwrap(), damaged, "kept, not removed");
    assert!(!target.exists());
}

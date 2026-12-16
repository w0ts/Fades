use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fades_library::Library;
use fades_library::received::Origin;

use super::*;
use crate::received::destination::Destinations;
use crate::received::sweep::{Into, Staged};

struct Tree {
    dir: tempfile::TempDir,
    lib: Mutex<Library>,
}

impl Tree {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("dir"),
            lib: Mutex::new(Library::open_in_memory().expect("library")),
        }
    }

    /// `rel`'s parts under the test's folder, joined as the app joins them
    /// (on Windows a `/` kept in a joined text is not the separator).
    fn at(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.dir.path().to_path_buf(), |p, part| p.join(part))
    }

    /// A file at `rel` and a row for it with identity `uid`.
    fn file(&self, rel: &str, uid: &str) -> i64 {
        let path = self.at(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, rel).expect("file");
        let mut lib = self.lib.lock().expect("lock");
        lib.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES (?1, 'T', ?2)",
                rusqlite::params![path.to_string_lossy(), uid],
            )
            .expect("row");
        lib.sync_connection().last_insert_rowid()
    }

    fn path_of(&self, row: i64) -> String {
        self.lib
            .lock()
            .expect("lock")
            .path_of_row(row)
            .expect("read")
            .expect("row")
    }

    /// The old Fades Sync folder holds Mac's files; everything goes into
    /// `Music/Synced`.
    fn job(&self) -> Job {
        std::fs::create_dir_all(self.at("Music")).expect("dir");
        Job {
            sync: sweep::Job {
                staging: self.at("Imported/Fades Sync"),
                senders: vec![Staged {
                    dir: "MAC".to_owned(),
                    source: Source {
                        id: "mac-id".to_owned(),
                        name: "Mac".to_owned(),
                        short: "MAC".to_owned(),
                        origin: Origin::Sync,
                    },
                    places: Some(self.at("records")),
                    into: Into::Collection("Collection".to_owned()),
                }],
                destinations: Destinations::default().with(
                    "collection-id",
                    "Collection",
                    self.at("Music/Synced"),
                ),
                hurry: true,
                ..sweep::Job::default()
            },
            imports: Some(self.at("Imported")),
            share_fallback: "Collection".to_owned(),
            copies: Some(self.at("copies")),
            ..Job::default()
        }
    }
}

#[test]
fn a_dry_run_changes_nothing_and_the_move_can_be_undone() {
    let t = Tree::new();
    let one = t.file("Imported/Fades Sync/MAC/u1/One.mp3", "u1");
    std::fs::write(t.at("Imported/Fades Sync/MAC/u1/One.fstem"), "stems").expect("stems");
    let places = [("u1".to_owned(), "Live/One.mp3".to_owned())].into();
    fades_syncdata::places::write_at(&t.at("records"), &places).expect("places");
    let two = t.file("Imported/Fades Sync/MAC/u2/Two.mp3", "u2");
    let job = t.job();

    let dry = dry_run(&t.lib, &job);
    assert_eq!(
        dry.senders["Mac"],
        Count {
            tracks: 2,
            bytes: 68,
            placed: 1
        }
    );
    assert!(
        t.at("Imported/Fades Sync/MAC/u1/One.mp3").is_file(),
        "nothing moved"
    );
    assert!(!t.at("Music/Synced").exists());

    let log = t.at("move.jsonl");
    let done = run(&t.lib, &job, &dry.ready, &log);
    assert_eq!((done.moved, done.failed), (2, 0));
    let placed = t.at("Music/Synced/Mac/Live/One.mp3");
    assert_eq!(t.path_of(one), placed.to_string_lossy());
    assert!(
        t.at("Music/Synced/Mac/Live/One.fstem").is_file(),
        "stems go along"
    );
    assert!(
        t.at("Music/Synced/Mac/Two.mp3").is_file(),
        "no place: by its name"
    );
    assert!(
        !t.at("Imported/Fades Sync/MAC").exists(),
        "emptied folders go"
    );
    assert_eq!(read_log(&log).len(), 2);
    assert!(
        std::fs::read_dir(t.at("copies")).expect("copies").count() > 0,
        "a safety copy first"
    );

    let back = undo(&t.lib, &log, &BTreeSet::new());
    assert_eq!(back.moved, 2);
    assert!(t.at("Imported/Fades Sync/MAC/u1/One.fstem").is_file());
    assert_eq!(
        t.path_of(two),
        t.at("Imported/Fades Sync/MAC/u2/Two.mp3").to_string_lossy()
    );
    assert!(!log.exists() && log.with_extension("jsonl.undone").exists());
}

#[test]
fn a_track_on_a_deck_is_left_and_a_stop_halfway_is_resumed() {
    let t = Tree::new();
    let one = t.file("Imported/Fades Sync/MAC/u1/One.mp3", "u1");
    let mut job = t.job();
    let on_deck = t.path_of(one);
    job.sync.loaded = BTreeSet::from([on_deck.clone()]);
    let dry = dry_run(&t.lib, &job);
    assert_eq!((dry.loaded, dry.ready.len()), (1, 0));
    // Moved, then stopped before the library followed.
    let log = t.at("move.jsonl");
    let to = t.at("Music/Synced/Mac/One.mp3");
    append(
        &log,
        &Moved {
            row: one,
            from: PathBuf::from(&on_deck),
            to: to.clone(),
        },
    )
    .expect("log");
    std::fs::create_dir_all(to.parent().expect("parent")).expect("dir");
    std::fs::rename(&on_deck, &to).expect("moved");
    assert_eq!(resume(&t.lib, &log), 1);
    assert_eq!(t.path_of(one), to.to_string_lossy());
    assert_eq!(resume(&t.lib, &log), 0, "once");
}

#[test]
fn what_fades_share_kept_goes_under_its_giver() {
    let t = Tree::new();
    let row = t.file("Imported/Received from Sam/A - B.mp3", "u9");
    t.lib
        .lock()
        .expect("lock")
        .mark_received(row, "abcdef0123", "Sam")
        .expect("mark");
    let mut job = t.job();
    job.share_collections
        .insert("abcdef0123".to_owned(), "Friends".to_owned());
    // Friends is not here (deleted since): the fallback collection, never
    // a question.
    let dry = dry_run(&t.lib, &job);
    assert_eq!((dry.waiting, dry.ready.len()), (0, 1));
    assert_eq!(dry.ready[0].root, t.at("Music/Synced"));
    job.sync.destinations =
        job.sync
            .destinations
            .with("friends-id", "Friends", t.at("Music/Shared"));
    let dry = dry_run(&t.lib, &job);
    let done = run(&t.lib, &job, &dry.ready, &t.at("move.jsonl"));
    assert_eq!(done.moved, 1);
    assert_eq!(
        t.path_of(row),
        t.at("Music/Shared/Sam/A - B.mp3").to_string_lossy()
    );
    let noted = t
        .lib
        .lock()
        .expect("lock")
        .received_file(row)
        .expect("read")
        .expect("noted");
    assert_eq!(noted.origin, Origin::Share);
    assert!(!Path::new(&t.at("Imported/Received from Sam")).exists());
    assert!(t.at("Imported").is_dir(), "the imports folder stays");
}

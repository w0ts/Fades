use fades_syncdata::clock::Clock;
use fades_syncdata::leaving::{Replied, Reply};
use fades_syncdata::pair::Entry;

use super::*;

const PAD: &str = "PAD";

/// A library on a disk of its own: the collection "Ingrid" in its folder,
/// with the tracks u1 and u2.
struct Disk {
    dir: tempfile::TempDir,
    lib: Library,
    collections: Collections,
}

impl Disk {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("folder");
        let folder = dir.path().join("music/Ingrid");
        let collections = Collections::default()
            .adopted("c", "Ingrid", 1, folder)
            .expect("added");
        let mut disk = Self {
            lib: Library::open_in_memory().expect("library"),
            dir,
            collections,
        };
        disk.add("u1");
        disk.add("u2");
        disk
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join("music").join(path)
    }

    fn add(&mut self, uid: &str) {
        let path = self.at(&format!("Ingrid/Set/{uid}.mp3"));
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(&path, uid).expect("file");
        self.lib
            .sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid, filesize_kib) VALUES (?1, ?2, ?2, 1)",
                (path.to_string_lossy(), uid),
            )
            .expect("row");
    }

    fn path_of(&mut self, uid: &str) -> String {
        self.lib
            .sync_connection()
            .query_row("SELECT path FROM tracks WHERE uid = ?1", [uid], |r| {
                r.get(0)
            })
            .expect("row")
    }

    fn job(&self, theirs: Left) -> Job {
        Job {
            state: self.dir.path().join("leaving.json"),
            log: self.dir.path().join("moves.jsonl"),
            device: "MAC".to_owned(),
            shared: [("c".to_owned(), vec![theirs])].into(),
            ticked: ["c".to_owned()].into(),
            replies: Replies::new(),
            loaded: BTreeSet::new(),
            fallback: self.dir.path().join("Shared"),
        }
    }

    fn run(&mut self, job: &Job) -> Done {
        let done = run(&mut self.lib, &self.collections, job).expect("looked at");
        if let Some(next) = self.collections.with_left_folders(done.folders.iter()) {
            self.collections = next;
        }
        done
    }
}

/// The other device says whether `uid` left, later than anything here.
fn said(uid: &str, on: bool, later: u64) -> Left {
    let at = Clock::after(None, crate::collections::now_ms() + later, PAD);
    [(uid.to_owned(), Entry { on, at })].into()
}

#[test]
fn a_track_that_left_there_goes_beside_the_folder_and_comes_back_when_put_back() {
    let mut d = Disk::new();
    let first = d.run(&d.job(Left::new()));
    assert_eq!((first.moved, first.holds["c"].tracks), (0, 2));
    let done = d.run(&d.job(said("u1", true, 1_000)));
    let left = d.at("Left Ingrid/Set/u1.mp3");
    assert_eq!((done.moved, done.holds["c"].tracks), (1, 1));
    assert_eq!(std::fs::read(&left).expect("kept"), b"u1");
    assert_eq!(d.path_of("u1"), left.to_string_lossy());
    assert!(!d.at("Ingrid/Set/u1.mp3").exists());
    assert!(d.at("Ingrid/Set/u2.mp3").is_file(), "the other stays");
    let again = d.run(&d.job(said("u1", true, 1_000)));
    assert_eq!(again.moved, 0, "once");
    let back = d.run(&d.job(said("u1", false, 9_000)));
    assert_eq!((back.moved, back.holds["c"].tracks), (1, 2));
    assert_eq!(
        std::fs::read(d.at("Ingrid/Set/u1.mp3")).expect("back"),
        b"u1"
    );
}

#[test]
fn a_file_of_the_same_name_is_never_replaced() {
    let mut d = Disk::new();
    let taken = d.at("Left Ingrid/Set/u1.mp3");
    std::fs::create_dir_all(taken.parent().expect("folder")).expect("folder");
    std::fs::write(&taken, "another").expect("file");
    d.run(&d.job(Left::new()));
    d.run(&d.job(said("u1", true, 1_000)));
    assert_eq!(std::fs::read(&taken).expect("there"), b"another");
    let beside = d.at("Left Ingrid/Set/u1 2.mp3");
    assert_eq!(std::fs::read(&beside).expect("beside it"), b"u1");
}

#[test]
fn a_track_on_a_deck_waits_until_the_deck_lets_go() {
    let mut d = Disk::new();
    d.run(&d.job(Left::new()));
    let loaded = [d.path_of("u1")].into();
    let job = Job {
        loaded,
        ..d.job(said("u1", true, 1_000))
    };
    let done = d.run(&job);
    assert_eq!((done.moved, done.waiting), (0, 1));
    assert!(d.at("Ingrid/Set/u1.mp3").is_file());
    let done = d.run(&d.job(said("u1", true, 1_000)));
    assert_eq!((done.moved, done.waiting), (1, 0));
}

#[test]
fn a_track_deleted_from_the_library_there_keeps_its_file_here() {
    let mut d = Disk::new();
    d.run(&d.job(Left::new()));
    // The records took the row away already.
    d.lib
        .sync_connection()
        .execute("DELETE FROM tracks WHERE uid = 'u1'", [])
        .expect("deleted");
    let done = d.run(&d.job(said("u1", true, 1_000)));
    assert_eq!(done.moved, 1);
    assert_eq!(
        std::fs::read(d.at("Left Ingrid/Set/u1.mp3")).expect("kept"),
        b"u1"
    );
}

#[test]
fn what_is_taken_out_here_is_said_to_the_other_device() {
    let mut d = Disk::new();
    d.run(&d.job(Left::new()));
    let (from, to) = (d.at("Ingrid/Set/u2.mp3"), d.at("Other/u2.mp3"));
    std::fs::create_dir_all(to.parent().expect("folder")).expect("folder");
    std::fs::rename(&from, &to).expect("moved");
    d.lib
        .sync_connection()
        .execute(
            "UPDATE tracks SET path = ?1 WHERE uid = 'u2'",
            [to.to_string_lossy()],
        )
        .expect("row");
    let done = d.run(&d.job(Left::new()));
    assert!(done.left["c"]["u2"].on, "{:?}", done.left);
    assert!(to.is_file(), "not moved by this");
    assert_eq!(done.moved, 0);
}

#[test]
fn nothing_is_said_or_moved_for_a_collection_not_looked_at_before() {
    let mut d = Disk::new();
    let done = d.run(&d.job(said("u1", true, 1_000)));
    assert_eq!(
        done.moved, 0,
        "sharing starts: both devices' tracks together"
    );
    assert!(d.at("Ingrid/Set/u1.mp3").is_file());
}

#[test]
fn an_older_library_put_back_takes_nothing_out_there() {
    let mut d = Disk::new();
    d.run(&d.job(Left::new()));
    // The row is gone, the file still in the collection's folder.
    d.lib
        .sync_connection()
        .execute("DELETE FROM tracks WHERE uid = 'u2'", [])
        .expect("deleted");
    let done = d.run(&d.job(Left::new()));
    assert!(!done.left.contains_key("c"), "{:?}", done.left);
    let again = d.run(&d.job(Left::new()));
    assert!(!again.left.contains_key("c"), "still remembered");
    std::fs::remove_file(d.at("Ingrid/Set/u2.mp3")).expect("removed");
    let done = d.run(&d.job(Left::new()));
    assert!(done.left["c"]["u2"].on, "gone from the folder: it left");
}

impl Disk {
    /// A collection of 32 tracks, looked at once.
    fn many() -> Self {
        let mut d = Self::new();
        for n in 3..=32 {
            d.add(&format!("u{n}"));
        }
        d.written_down();
        d.run(&d.job(Left::new()));
        d
    }

    /// The library's edits written down, as a round does.
    fn written_down(&mut self) {
        let conn = self.lib.sync_connection();
        fades_syncdata::db::install(conn).expect("journal");
        let tx = conn.transaction().expect("transaction");
        let mut ctx = fades_syncdata::capture::Ctx::new(&tx, "MAC").expect("ctx");
        fades_syncdata::capture::capture(&mut ctx).expect("captured");
        ctx.finish().expect("kept");
        tx.commit().expect("committed");
    }

    /// Deletes the tracks numbered `which` from the library and the disk.
    fn delete(&mut self, which: std::ops::RangeInclusive<usize>) {
        for n in which {
            let uid = format!("u{n}");
            std::fs::remove_file(self.path_of(&uid)).expect("file");
            self.lib
                .sync_connection()
                .execute("DELETE FROM tracks WHERE uid = ?1", [&uid])
                .expect("row");
        }
    }

    /// A round after the person's answer to what `asked` found.
    fn answered(&mut self, asked: &Done, reply: Reply) -> Done {
        let at = asked.asks["c"].at;
        let job = Job {
            replies: [("c".to_owned(), Replied { at, reply })].into(),
            ..self.job(Left::new())
        };
        self.run(&job)
    }
}

#[test]
fn most_of_it_gone_is_asked_about_and_nothing_is_said_before_the_answer() {
    let mut d = Disk::many();
    d.delete(1..=30);
    for _ in 0..3 {
        let done = d.run(&d.job(Left::new()));
        assert_eq!(done.asks["c"].tracks.len(), 30);
        assert_eq!(done.asks["c"].of, 32);
        assert!(done.left.is_empty() && done.wants.is_empty());
    }
}

#[test]
fn remove_says_they_left() {
    let mut d = Disk::many();
    d.delete(1..=30);
    let asked = d.run(&d.job(Left::new()));
    let done = d.answered(&asked, Reply::Remove);
    assert!(done.asks.is_empty() && done.wants.is_empty());
    assert_eq!(done.left["c"].values().filter(|e| e.on).count(), 30);
}

#[test]
fn keep_brings_their_rows_back_and_asks_for_their_audio() {
    let mut d = Disk::many();
    d.delete(1..=29);
    // One more was only moved to another place on this device.
    let (from, to) = (d.at("Ingrid/Set/u30.mp3"), d.at("Other/u30.mp3"));
    std::fs::create_dir_all(to.parent().expect("folder")).expect("folder");
    std::fs::rename(&from, &to).expect("moved");
    let row = d.lib.track_by_uid("u30").expect("query").expect("row");
    let place = to.to_string_lossy().into_owned();
    d.lib.repoint(&[(row, place.clone())]).expect("row");
    let asked = d.run(&d.job(Left::new()));
    assert_eq!(asked.asks["c"].tracks.len(), 30);
    let done = d.answered(&asked, Reply::Keep);
    assert!(done.asks.is_empty() && done.left.is_empty(), "nothing left");
    assert_eq!(done.wants["c"].len(), 29);
    assert!(fades_syncdata::is_placeholder(&d.path_of("u1")));
    assert_eq!(d.path_of("u30"), place, "where the person put it");
    let later = d.run(&d.job(Left::new()));
    assert!(later.asks.is_empty() && later.left.is_empty());
    assert_eq!(later.wants, done.wants, "until their audio is here");
}

#[test]
fn a_drive_that_is_not_connected_asks_nothing_and_says_nothing() {
    let mut d = Disk::many();
    let (folder, away) = (d.at("Ingrid"), d.at("Away"));
    // The drive goes, and its tracks are cleaned out of the library.
    std::fs::rename(&folder, &away).expect("gone");
    d.lib
        .sync_connection()
        .execute("DELETE FROM tracks", [])
        .expect("rows");
    let done = d.run(&d.job(Left::new()));
    assert!(done.asks.is_empty() && done.left.is_empty());
    // Connected again: the files are there, so still nothing left.
    std::fs::rename(&away, &folder).expect("back");
    let done = d.run(&d.job(Left::new()));
    assert!(done.asks.is_empty() && done.left.is_empty());
    // Only files that are really gone from a folder that is there.
    for n in 1..=30 {
        std::fs::remove_file(d.at(&format!("Ingrid/Set/u{n}.mp3"))).expect("file");
    }
    let done = d.run(&d.job(Left::new()));
    assert_eq!(done.asks["c"].tracks.len(), 30);
}

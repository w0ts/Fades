//! Timings at the size of a big library. Run by hand:
//! `cargo test -p fades-syncdata --release perf -- --ignored --nocapture`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;

#[test]
#[ignore = "20,000 tracks: run by hand and read the timings"]
fn twenty_thousand_tracks_export_import_and_increment() {
    let mut a = Dev::new("DEV-A");
    {
        let conn = a.lib.sync_connection();
        let tx = conn.transaction().expect("tx");
        {
            let mut ins = tx.prepare("INSERT INTO tracks (path, title, artist, uid, rating, bpm) VALUES (?1, ?2, 'artist', ?3, 3, 128.0)").expect("prep");
            for i in 0..20_000 {
                ins.execute(params![
                    format!("/music/{i}.mp3"),
                    format!("Track {i}"),
                    format!("{i:032x}")
                ])
                .expect("ins");
            }
        }
        tx.commit().expect("commit");
    }
    let t = Instant::now();
    let first = a.export();
    println!(
        "first export: {:?}, {} lines",
        t.elapsed(),
        first.lines_written
    );
    let size: u64 = fs::read_dir(shard::own_dir(a.root(), "DEV-A"))
        .expect("dir")
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    println!("record files: {} KiB", size / 1024);
    let mut b = Dev::new("DEV-B");
    copy_records(a.root(), b.root(), "DEV-A");
    let t = Instant::now();
    let report = b.import();
    println!(
        "first import: {:?}, {} registers changed",
        t.elapsed(),
        report.registers_changed
    );
    assert_eq!(b.lib.tracks().expect("tracks").len(), 20_000);
    a.set_rating(&format!("{:032x}", 777), 5);
    let t = Instant::now();
    let inc = a.export();
    println!(
        "incremental export (1 edit): {:?}, {} lines",
        t.elapsed(),
        inc.lines_written
    );
    copy_records(a.root(), b.root(), "DEV-A");
    let t = Instant::now();
    let report = b.import();
    println!(
        "incremental import: {:?}, {} registers changed",
        t.elapsed(),
        report.registers_changed
    );
    let t = Instant::now();
    let quiet = b.import();
    println!(
        "import with nothing new: {:?} ({} files)",
        t.elapsed(),
        quiet.files_read
    );
}

/// A library of `count` tracks with every group filled in and a sound
/// vector each, in a file.
fn with_vectors(id: &str, count: usize) -> Dev {
    use fades_library::sound::{self, LEN, MODEL};
    let mut d = Dev::in_file(id);
    let conn = d.lib.sync_connection();
    let tx = conn.transaction().expect("tx");
    for i in 0..count {
        tx.prepare_cached("INSERT INTO tracks (path, title, artist, uid, bpm) VALUES (?1, ?2, 'artist', ?3, 128.0)")
            .expect("prep")
            .execute(params![format!("/music/{i}.mp3"), format!("Track {i}"), format!("{i:032x}")])
            .expect("ins");
        let track = tx.last_insert_rowid();
        for m in 0..40 {
            tx.prepare_cached("INSERT INTO track_measures (track_id, family, name, value) VALUES (?1, 'signal', ?2, ?3)")
                .expect("prep")
                .execute(params![track, format!("measure {m}"), ((i + m) as f64).sin()])
                .expect("ins");
        }
        let vector: Vec<f32> = (0..LEN)
            .map(|n| ((n * 7 + i * 131) as f32 * 0.37).sin() * 0.06)
            .collect();
        sound::store(&tx, track, MODEL, &vector).expect("vector");
    }
    tx.commit().expect("commit");
    d
}

/// How big the library file is once its journal is folded back.
fn file_mib(d: &mut Dev) -> f64 {
    let conn = d.lib.sync_connection();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE)")
        .expect("fold");
    let len = fs::metadata(d.root().join("library.sqlite"))
        .expect("file")
        .len();
    len as f64 / f64::from(1 << 20)
}

#[test]
#[ignore = "22,000 tracks: run by hand and read the timings"]
fn an_updated_library_catches_up_on_its_sound_vectors() {
    let mut a = with_vectors("DEV-A", 22_000);
    a.export();
    let mut b = Dev::new("DEV-B");
    copy_records(a.root(), b.root(), "DEV-A");
    b.import();
    super::sound::as_before(&mut a);
    b.sql("DELETE FROM sound_vectors", params![]);
    super::sound::as_before(&mut b);
    let before = file_mib(&mut a);
    // Another connection writes all along, as the open app may.
    let path = a.root().join("library.sqlite");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&stop);
    let app = std::thread::spawn(move || {
        let mut lib = Library::open(&path).expect("second connection");
        let (mut longest, mut writes) = (std::time::Duration::ZERO, 0);
        while !flag.load(std::sync::atomic::Ordering::Relaxed) {
            let t = Instant::now();
            lib.set_rating(1, 3).expect("write");
            longest = longest.max(t.elapsed());
            writes += 1;
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        (longest, writes)
    });
    let t = Instant::now();
    let report = a.export();
    println!(
        "catching up: {:?}, {:?}, {} lines",
        t.elapsed(),
        report.sounds,
        report.lines_written
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    println!(
        "longest wait of another writer, writes: {:?}",
        app.join().expect("app")
    );
    println!(
        "library file: {before:.1} MiB, then {:.1} MiB",
        file_mib(&mut a)
    );
    let t = Instant::now();
    let sounds = a.lib.sounds(fades_library::sound::MODEL).expect("sounds");
    println!("reading {} vectors: {:?}", sounds.len(), t.elapsed());
    copy_records(a.root(), b.root(), "DEV-A");
    let t = Instant::now();
    let report = b.import();
    println!(
        "taking them in: {:?}, {} changed",
        t.elapsed(),
        report.registers_changed
    );
}

/// The longest a hotcue save of another connection waits while `work` runs,
/// with how long the work took: the app saves one every frame.
fn longest_hotcue_wait(library: &Path, work: impl FnOnce()) -> (Duration, Duration) {
    let path = library.to_owned();
    let (ready, go) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let app = std::thread::spawn(move || {
        let mut lib = Library::open(&path).expect("second connection");
        lib.add_file(Path::new("/music/on the deck.mp3"))
            .expect("track");
        let track = lib
            .track_by_path("/music/on the deck.mp3")
            .expect("read")
            .expect("track")
            .id;
        ready.send(()).expect("ready");
        let (mut longest, mut n) = (Duration::ZERO, 0);
        while !flag.load(Ordering::Relaxed) {
            let t = Instant::now();
            lib.save_cues(track, &[hotcue(n)]).expect("write");
            longest = longest.max(t.elapsed());
            n += 1;
            std::thread::sleep(Duration::from_millis(16));
        }
        longest
    });
    go.recv().expect("ready");
    let t = Instant::now();
    work();
    let took = t.elapsed();
    stop.store(true, Ordering::Relaxed);
    (took, app.join().expect("app"))
}

fn hotcue(n: u32) -> fades_library::CuePoint {
    fades_library::CuePoint {
        kind: 0,
        name: format!("cue {n}"),
        start_s: f64::from(n % 300),
        len_s: 0.0,
        hotcue: Some(u8::try_from(n % 8).unwrap_or(0)),
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

/// Gives every track eight cues, and puts the tracks in lists of a hundred.
fn with_cues_and_lists(d: &mut Dev) {
    let tx = d.lib.sync_connection().transaction().expect("tx");
    tx.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 7) \
         INSERT INTO cues (track_id, position, kind, name, start_s, len_s, hotcue, display_order, repeats) \
         SELECT t.id, n.i, 0, 'cue ' || n.i, n.i * 30.0, 0, n.i, 0, -1 FROM tracks t, n; \
         INSERT INTO nodes (parent, position, kind, name, uuid) \
         SELECT NULL, id / 100, 'playlist', 'list ' || (id / 100), printf('%032x', id) \
         FROM tracks WHERE id % 100 = 0; \
         INSERT INTO playlist_entries (node_id, position, track_id, key) \
         SELECT n.id, t.id % 100, t.id, t.path FROM tracks t \
         JOIN nodes n ON n.position = t.id / 100;",
    )
    .expect("cues and lists");
    tx.commit().expect("commit");
}

#[test]
#[ignore = "20,000 tracks: run by hand and read the timings"]
fn a_hotcue_save_while_a_sync_writes() {
    let mut a = with_vectors("DEV-A", 20_000);
    with_cues_and_lists(&mut a);
    let library = a.library();
    let (took, longest) = longest_hotcue_wait(&library, || {
        a.export();
    });
    println!("first export: {took:?}, longest hotcue save {longest:?}");
    let mut b = with_vectors("DEV-B", 0);
    copy_records(a.root(), b.root(), "DEV-A");
    let library = b.library();
    let mut step = |name: &str, a: &mut Dev| {
        copy_records(a.root(), b.root(), "DEV-A");
        let mut changed = 0;
        let (took, longest) =
            longest_hotcue_wait(&library, || changed = b.import().registers_changed);
        println!("{name}: {took:?}, {changed} changed, longest hotcue save {longest:?}");
    };
    step("first import", &mut a);
    a.set_rating(&format!("{:032x}", 777), 5);
    a.export();
    step("import of 1 edit", &mut a);
    a.sql(
        "UPDATE tracks SET comment = 'edited' WHERE id <= 2000",
        params![],
    );
    a.export();
    step("import of 2,000 edits", &mut a);
    a.sql("UPDATE tracks SET comment = 'again'", params![]);
    a.export();
    step("import of 20,000 edits", &mut a);
    let library = a.library();
    let (took, longest) = longest_hotcue_wait(&library, || {
        crate::scope_db::catalog(&mut a.lib).expect("catalog");
    });
    println!("list of playlists: {took:?}, longest hotcue save {longest:?}");
}

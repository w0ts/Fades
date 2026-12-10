//! Timing at the size of a big library. Run by hand:
//! `cargo test -p fades-syncdata --release perf -- --ignored --nocapture`.

use std::time::Instant;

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

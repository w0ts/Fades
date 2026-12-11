use std::fs;

use crate::shard::Skip;

use super::*;

fn opts(dev: &Dev, confirmed: bool) -> ImportOptions {
    ImportOptions {
        backup_dir: Some(dev.root().join("backups")),
        confirmed,
        device_name: dev.id.clone(),
    }
}

fn backups(dev: &Dev) -> usize {
    fs::read_dir(dev.root().join("backups")).map_or(0, |d| {
        d.flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".zip"))
            .count()
    })
}

fn big_source(n: usize) -> [Dev; 2] {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    for i in 0..n {
        devs[0].add_track(&format!("t{i:05}"), "x");
    }
    settle(&mut devs);
    devs
}

#[test]
fn the_first_import_writes_a_backup_first() {
    let mut a = Dev::new("DEV-A");
    a.add_track("aa01", "One");
    a.export();
    let mut b = Dev::new("DEV-B");
    copy_records(a.root(), b.root(), "DEV-A");
    let ImportOutcome::Applied(report) = b.try_import(&opts(&b, false)) else {
        panic!("applied")
    };
    assert!(report.backup.is_some_and(|p| p.exists()));
    assert_eq!(backups(&b), 1);
    // Later small imports write none.
    a.set_rating("aa01", 3);
    a.export();
    copy_records(a.root(), b.root(), "DEV-A");
    b.import();
    assert_eq!(backups(&b), 1);
}

#[test]
fn a_large_removal_is_refused_until_confirmed_and_is_backed_up() {
    let mut devs = big_source(300);
    for i in 0..250 {
        devs[0].delete_track(&format!("t{i:05}"));
    }
    devs[0].export();
    copy_records(devs[0].root(), devs[1].root(), "DEV-A");
    let before = devs[1].snap();
    let ImportOutcome::NeedsConfirm(plan) = devs[1].try_import(&opts(&devs[1], false)) else {
        panic!("needs confirm")
    };
    assert!(plan.would_remove.tracks_removed >= 250);
    assert_eq!(devs[1].snap(), before, "nothing applied without a yes");
    let backups_before = backups(&devs[1]);
    let ImportOutcome::Applied(report) = devs[1].try_import(&opts(&devs[1], true)) else {
        panic!("applied")
    };
    assert_eq!(report.effects.tracks_removed, 250);
    assert_eq!(backups(&devs[1]), backups_before + 1);
    assert_eq!(devs[1].snap(), devs[0].snap());
}

#[test]
fn a_five_percent_removal_needs_confirmation_too() {
    let mut devs = big_source(100);
    for i in 0..6 {
        devs[0].delete_track(&format!("t{i:05}"));
    }
    devs[0].export();
    copy_records(devs[0].root(), devs[1].root(), "DEV-A");
    assert!(matches!(
        devs[1].try_import(&opts(&devs[1], false)),
        ImportOutcome::NeedsConfirm(_)
    ));
}

#[test]
fn a_needed_backup_without_a_folder_stops_the_import() {
    let mut a = Dev::new("DEV-A");
    a.add_track("aa01", "One");
    a.export();
    let mut b = Dev::new("DEV-B");
    copy_records(a.root(), b.root(), "DEV-A");
    let none = ImportOptions {
        backup_dir: None,
        confirmed: true,
        device_name: String::new(),
    };
    let result = Importer::new("DEV-B", b.root()).run(&mut b.lib, &none, &CancelToken::new());
    assert!(result.is_err());
    assert!(b.track_id("aa01").is_none(), "nothing applied");
}

#[test]
fn a_device_that_keeps_no_copies_imports_without_one_and_still_asks() {
    let mut devs = big_source(300);
    let mut b = Dev::new("DEV-C");
    let importer = |b: &Dev| Importer::new("DEV-C", b.root()).with_copies(false);
    let none = |confirmed| ImportOptions {
        backup_dir: None,
        confirmed,
        device_name: String::new(),
    };
    // The first import, with no place for a copy, goes through.
    copy_records(devs[0].root(), b.root(), "DEV-A");
    let first = importer(&b).run(&mut b.lib, &none(false), &CancelToken::new());
    let Ok(ImportOutcome::Applied(report)) = first else {
        panic!("applied: {first:?}")
    };
    assert_eq!(report.backup, None);
    assert!(b.track_id("t00000").is_some());
    // The large removal waits for a yes, then goes through.
    for i in 0..250 {
        devs[0].delete_track(&format!("t{i:05}"));
    }
    devs[0].export();
    copy_records(devs[0].root(), b.root(), "DEV-A");
    let held = importer(&b).run(&mut b.lib, &none(false), &CancelToken::new());
    assert!(
        matches!(held, Ok(ImportOutcome::NeedsConfirm(_))),
        "{held:?}"
    );
    assert!(b.track_id("t00000").is_some(), "nothing applied");
    let done = importer(&b).run(&mut b.lib, &none(true), &CancelToken::new());
    let Ok(ImportOutcome::Applied(report)) = done else {
        panic!("applied: {done:?}")
    };
    assert_eq!(report.backup, None);
    assert!(b.track_id("t00000").is_none());
    assert_eq!(backups(&b), 0);
}

#[test]
fn a_tombstone_removes_rows_never_audio_files() {
    let mut devs = big_source(3);
    let file = devs[1].root().join("song.mp3");
    fs::write(&file, b"audio").expect("file");
    devs[1]
        .lib
        .sync_connection()
        .execute(
            "UPDATE tracks SET path = ?1 WHERE uid = 't00000'",
            [file.to_string_lossy().as_ref()],
        )
        .expect("path");
    devs[0].delete_track("t00000");
    settle(&mut devs);
    assert!(devs[1].track_id("t00000").is_none());
    assert!(file.exists());
}

fn two_devices_one_file() -> (Dev, Dev, std::path::PathBuf) {
    let mut a = Dev::new("DEV-A");
    a.add_track("aa01", "One");
    a.add_track("aa02", "Two");
    a.export();
    let b = Dev::new("DEV-B");
    copy_records(a.root(), b.root(), "DEV-A");
    let file = shard::own_dir(b.root(), "DEV-A").join("track-0000.jsonl");
    (a, b, file)
}

#[test]
fn a_damaged_file_is_reported_and_applies_nothing_of_itself() {
    let (_a, mut b, file) = two_devices_one_file();
    let mut text = fs::read_to_string(&file).expect("read");
    text.push_str("{ this is not json }\n");
    fs::write(&file, text).expect("write");
    let other = shard::own_dir(b.root(), "DEV-C");
    fs::create_dir_all(&other).expect("dir");
    fs::write(
        other.join("track-0000.jsonl"),
        "garbage, not even a header\n",
    )
    .expect("write");
    let report = b.import();
    assert_eq!(report.issues.len(), 2, "{:?}", report.issues);
    assert!(
        report
            .issues
            .iter()
            .all(|i| matches!(i.skip, Skip::Corrupt(_)))
    );
    assert!(
        b.track_id("aa01").is_none(),
        "a bad line rejects the whole file"
    );
}

#[test]
fn a_half_written_last_line_waits_for_the_rest() {
    let (_a, mut b, file) = two_devices_one_file();
    let text = fs::read_to_string(&file).expect("read");
    let cut = text.trim_end().rfind('{').expect("a line");
    fs::write(&file, &text[..cut + 5]).expect("truncate");
    let report = b.import();
    assert_eq!(report.issues.len(), 0);
    assert!(b.track_id("aa01").is_some() || b.track_id("aa02").is_some());
    fs::write(&file, &text).expect("complete");
    b.import();
    assert!(b.track_id("aa01").is_some() && b.track_id("aa02").is_some());
}

#[test]
fn newer_format_files_are_skipped_and_older_ones_read() {
    let (_a, mut b, file) = two_devices_one_file();
    let text = fs::read_to_string(&file).expect("read");
    let newer = text.replacen("\"fades_sync\":1", "\"fades_sync\":2", 1);
    fs::write(&file, &newer).expect("write");
    let report = b.import();
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.issues[0].skip, Skip::NewerFormat(2));
    assert!(b.track_id("aa01").is_none());
    // A header with only the format field (what an earlier writer made) reads.
    let older: Vec<&str> = text.lines().collect();
    let plain = format!("{{\"fades_sync\":1}}\n{}\n", older[1..].join("\n"));
    fs::write(&file, plain).expect("write");
    let report = b.import();
    assert_eq!(report.issues.len(), 0);
    assert!(b.track_id("aa01").is_some());
}

#[test]
fn unknown_record_kinds_are_ignored() {
    let (_a, mut b, file) = two_devices_one_file();
    let mut text = fs::read_to_string(&file).expect("read");
    text.push_str("{\"k\":\"hologram\",\"i\":\"x\",\"g\":\"g\",\"c\":\"0000000000000009-00000000-DEV-A\",\"v\":1}\n");
    fs::write(&file, text).expect("write");
    let report = b.import();
    assert_eq!(report.issues.len(), 0);
    assert!(b.track_id("aa01").is_some());
}

#[test]
fn a_library_restored_on_another_device_is_refused() {
    let mut a = Dev::new("DEV-A");
    a.add_track("aa01", "One");
    a.export();
    let result = Exporter::new("DEV-X", a.root()).run(
        &mut a.lib,
        ExportOptions::default(),
        &CancelToken::new(),
    );
    assert!(result.is_err());
}

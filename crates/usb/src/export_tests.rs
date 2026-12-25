use super::*;
use crate::anlz::Cue;
use crate::pdb::read::Database;
use crate::pdb::seed;

fn track(music: &Path, name: &str, artist: &str, data: &[u8]) -> DeviceTrack {
    let source = music.join(name);
    if !source.exists() {
        std::fs::write(&source, data).expect("audio");
    }
    DeviceTrack {
        source,
        title: name.trim_end_matches(".mp3").into(),
        artist: artist.into(),
        bpm: 124.0,
        duration_s: 30,
        bitrate_kbps: 320,
        sample_rate: 44_100,
        first_beat_ms: 50.0,
        cues: vec![Cue {
            time_ms: 50,
            hot_cue: 1,
            ..Cue::default()
        }],
        waveform: vec![10; 400],
        ..DeviceTrack::default()
    }
}

fn options(merge: bool) -> Options {
    Options {
        merge,
        refresh_existing: true,
        reanalyse: false,
        today: "2026-12-03".into(),
    }
}

fn set(members: Vec<usize>) -> Playlists {
    vec![(
        PlaylistKey {
            folders: vec!["Gigs".into()],
            name: "Set".into(),
        },
        members,
    )]
}

#[test]
fn a_key_is_written_then_merged() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let dest = key.path();
    let mut tracks = vec![
        track(music.path(), "One.mp3", "A", b"one"),
        track(music.path(), "Two.mp3", "B", b"two!"),
    ];
    let (report, _) = export(
        &mut tracks,
        dest,
        &seed::build(),
        &set(vec![1, 0]),
        &options(false),
        -5.0,
        &mut Quiet,
    );
    assert!(report.ok(), "{:?}", report.errors);
    assert_eq!((report.copied, report.on_key, report.added), (2, 2, 2));
    assert_eq!(tracks[0].device_path, "/Contents/A/Unknown Album/One.mp3");
    let db = Database::from_file(&dest.join(DB_DIR).join("export.pdb")).expect("pdb");
    assert_eq!(db.tracks.len(), 2);
    assert_eq!(db.tree.len(), 2, "the folder and its playlist");
    assert_eq!(db.entries.len(), 2);
    let dat = dest.join(tracks[0].analyze_path.trim_start_matches('/'));
    assert!(dat.is_file() && dat.with_extension("EXT").is_file());
    assert!(dest.join(DB_DIR).join(onelibrary::DB_NAME).is_file());
    assert!(dest.join("PIONEER/MYSETTING.DAT").is_file());
    assert!(
        dest.join(DB_DIR)
            .join(crate::manifest::MANIFEST_NAME)
            .is_file()
    );

    // Merging the same tracks again changes nothing; a new one is added beside them.
    let mut again = vec![
        track(music.path(), "One.mp3", "A", b"one"),
        track(music.path(), "Three.mp3", "C", b"three"),
    ];
    let (report, _) = export(
        &mut again,
        dest,
        &seed::build(),
        &set(vec![0]),
        &options(true),
        3.0,
        &mut Quiet,
    );
    assert!(report.ok(), "{:?}", report.errors);
    assert_eq!((report.unchanged, report.added, report.on_key), (1, 1, 3));
    let db = Database::from_file(&dest.join(DB_DIR).join("export.pdb")).expect("pdb");
    assert_eq!(db.tracks.len(), 3);
    // Each track's record keeps the offset its analysis files were written with.
    let record = crate::manifest::read_manifest(dest);
    let offset = |t: &DeviceTrack| crate::manifest::offset_of(&record, &t.device_path);
    assert!((offset(&again[0]) + 5.0).abs() < f64::EPSILON, "unchanged");
    assert!(
        (offset(&tracks[1]) + 5.0).abs() < f64::EPSILON,
        "carried over"
    );
    assert!(
        (offset(&again[1]) - 3.0).abs() < f64::EPSILON,
        "written now"
    );
}

#[test]
fn the_sample_rate_is_the_files_own() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let wav = crate::header::tests::wav(48_000);
    let mut tracks = vec![
        track(music.path(), "One.wav", "A", &wav),
        track(music.path(), "Two.mp3", "B", b"says nothing"),
    ];
    let (report, _) = export(
        &mut tracks,
        key.path(),
        &seed::build(),
        &set(vec![0, 1]),
        &options(false),
        0.0,
        &mut Quiet,
    );
    assert!(report.ok(), "{:?}", report.errors);
    let db = Database::from_file(&pdb_path(key.path())).expect("pdb");
    let rates: Vec<u32> = db.tracks.iter().map(|t| t.sample_rate).collect();
    assert_eq!(rates, [48_000, 44_100]);
}

#[test]
fn file_types_by_extension() {
    assert_eq!(file_type_code("/Contents/a.MP3"), Some(1));
    assert_eq!(file_type_code("/Contents/a.aiff"), Some(0x0C));
    assert_eq!(file_type_code("/Contents/a.ogg"), None);
}

#[test]
fn the_record_holds_each_tracks_content_hash_and_reads_it_once() {
    use crate::manifest::{HASH_FIELD, read_manifest, render_manifest};
    use fades_library::storage::{hash_text, track_hash};

    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let dest = key.path();
    let mut tracks = vec![
        track(music.path(), "One.mp3", "A", b"one"),
        track(music.path(), "Two.mp3", "B", b"two!"),
    ];
    let run = |tracks: &mut [DeviceTrack], merge: bool| {
        let (report, _) = export(
            tracks,
            dest,
            &seed::build(),
            &set(vec![0, 1]),
            &options(merge),
            0.0,
            &mut Quiet,
        );
        assert!(report.ok(), "{:?}", report.errors);
    };
    run(&mut tracks, false);
    let hash_of = |t: &DeviceTrack| {
        read_manifest(dest)
            .get(&t.device_path)
            .and_then(|e| e.get(HASH_FIELD))
            .cloned()
    };
    for t in &tracks {
        let want = hash_text(track_hash(None, &t.source).expect("hash"));
        assert_eq!(hash_of(t), Some(want), "{}", t.device_path);
    }

    // A recorded hash is trusted while the file is unchanged, merging or replacing: plant a
    // marker in the record and it stays; the file that changed is read again.
    let mut record = read_manifest(dest);
    for entry in record.values_mut() {
        entry.insert(HASH_FIELD.into(), "planted".into());
    }
    let path = dest.join(DB_DIR).join(crate::manifest::MANIFEST_NAME);
    std::fs::write(&path, render_manifest(&record)).expect("record");
    std::fs::write(&tracks[1].source, b"two, longer now").expect("audio");
    run(&mut tracks, true);
    assert_eq!(hash_of(&tracks[0]).as_deref(), Some("planted"));
    let two = hash_text(track_hash(None, &tracks[1].source).expect("hash"));
    assert_eq!(hash_of(&tracks[1]), Some(two.clone()));
    run(&mut tracks, false);
    assert_eq!(hash_of(&tracks[0]).as_deref(), Some("planted"), "replacing");
    assert_eq!(hash_of(&tracks[1]), Some(two));
}

/// What an export said, in order.
#[derive(Debug, Default)]
struct Told(Vec<String>);

impl Progress for Told {
    fn copying(&mut self, done: usize, total: usize, _: &str) {
        self.0.push(format!("copy {done}/{total}"));
    }
    fn analysing(&mut self, done: usize, total: usize, _: &str) {
        self.0.push(format!("write {done}/{total}"));
    }
    fn recording(&mut self, done: usize, total: usize, _: &str) {
        self.0.push(format!("record {done}/{total}"));
    }
    fn phase(&mut self, what: &str) {
        self.0.push(what.to_owned());
    }
}

#[test]
fn steps_come_in_order_and_unchanged_tracks_cost_nothing() {
    use crate::manifest::{HASH_FIELD, read_manifest, render_manifest};
    use fades_library::storage::{hash_text, track_hash};

    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let dest = key.path();
    let mut tracks: Vec<DeviceTrack> = (0..3)
        .map(|i| {
            let data = format!("audio {i}").repeat(100 + i);
            track(music.path(), &format!("T{i}.mp3"), "A", data.as_bytes())
        })
        .collect();
    let run = |tracks: &mut [DeviceTrack], merge: bool| {
        let mut told = Told::default();
        let (report, _) = export(
            tracks,
            dest,
            &seed::build(),
            &set(vec![0, 1, 2]),
            &options(merge),
            0.0,
            &mut told,
        );
        assert!(report.ok(), "{:?}", report.errors);
        told.0
    };
    let fresh = run(&mut tracks, false);
    assert_eq!(
        fresh,
        [
            "copy 1/3",
            "copy 2/3",
            "copy 3/3",
            "write 1/3",
            "write 2/3",
            "write 3/3",
            "Writing covers…",
            "Writing the database…",
            "Writing the OneLibrary database…",
            "Removing macOS sidecars…",
        ],
        "the copy took each hash: nothing is read again"
    );
    let want: Vec<String> = tracks
        .iter()
        .map(|t| hash_text(track_hash(None, &t.source).expect("hash")))
        .collect();
    let recorded = |tracks: &[DeviceTrack]| -> Vec<Option<String>> {
        let record = read_manifest(dest);
        tracks
            .iter()
            .map(|t| record.get(&t.device_path)?.get(HASH_FIELD).cloned())
            .collect()
    };
    assert_eq!(
        recorded(&tracks),
        want.iter().cloned().map(Some).collect::<Vec<_>>()
    );

    let unchanged = run(&mut tracks, true);
    assert_eq!(
        unchanged,
        [
            "Writing covers…",
            "Writing the database…",
            "Writing the OneLibrary database…",
            "Removing macOS sidecars…",
        ],
        "unchanged tracks are only asked for a cover, as they have none yet"
    );

    // A record written before hashes were kept: the files are read, on a few threads, and
    // give the same hashes one thread reading them in turn does.
    let mut record = read_manifest(dest);
    for entry in record.values_mut() {
        entry.remove(HASH_FIELD);
    }
    let path = dest.join(DB_DIR).join(crate::manifest::MANIFEST_NAME);
    std::fs::write(&path, render_manifest(&record)).expect("record");
    let older = run(&mut tracks, true);
    assert_eq!(
        older[3..6],
        ["record 1/3", "record 2/3", "record 3/3"],
        "{older:?}"
    );
    assert_eq!(
        recorded(&tracks),
        want.into_iter().map(Some).collect::<Vec<_>>()
    );
}

/// Stops once `after` files are copied.
struct StopsAfter {
    after: usize,
    copied: usize,
}

impl Progress for StopsAfter {
    fn copying(&mut self, done: usize, _: usize, _: &str) {
        self.copied = self.copied.max(done);
    }
    fn should_stop(&self) -> bool {
        self.copied >= self.after
    }
}

#[test]
fn a_replace_stopped_halfway_leaves_the_key_its_library() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let dest = key.path();
    let run = |names: &[&str], merge: bool, progress: &mut dyn Progress| {
        let mut tracks: Vec<_> = names
            .iter()
            .map(|n| track(music.path(), n, "A", n.as_bytes()))
            .collect();
        let members = (0..tracks.len()).collect();
        export(
            &mut tracks,
            dest,
            &seed::build(),
            &set(members),
            &options(merge),
            0.0,
            progress,
        )
        .0
    };
    assert!(run(&["One.mp3", "Two.mp3"], false, &mut Quiet).ok());
    let players = [pdb_path(dest), dest.join(DB_DIR).join(onelibrary::DB_NAME)];
    let before = players.clone().map(|p| std::fs::read(p).expect("written"));
    let mut stops = StopsAfter {
        after: 1,
        copied: 0,
    };
    let names = ["Three.mp3", "Four.mp3", "Five.mp3"];
    let report = run(&names, false, &mut stops);
    assert!(report.kept_library && report.db_path.is_none());
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let after = players.map(|p| std::fs::read(p).expect("still there"));
    assert!(before == after, "both databases as they were");
    for name in ["One.mp3", "Two.mp3"] {
        assert!(dest.join("Contents/A/Unknown Album").join(name).is_file());
    }
    // Adding to the key: what was copied before the stop is listed.
    stops.copied = 0;
    let report = run(&names, true, &mut stops);
    assert!(!report.kept_library && report.db_path.is_some());
    assert!(report.on_key > 2, "{}", report.on_key);
}

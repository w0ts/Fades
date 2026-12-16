use super::*;
use fades_library::storage::{hash_text, track_hash};

fn source(dir: &Path, name: &str, artist: &str, data: &[u8]) -> Source {
    let path = dir.join(name);
    std::fs::write(&path, data).expect("write");
    Source {
        path: path.to_string_lossy().into_owned(),
        artist: artist.into(),
        album: String::new(),
    }
}

#[test]
fn tracks_are_filed_by_artist_and_never_collide() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    std::fs::create_dir(music.path().join("x")).expect("dir");
    let a = source(music.path(), "Song.mp3", "Kölsch", b"aaa");
    let b = source(&music.path().join("x"), "Song.mp3", "Kölsch", b"bbbb");
    let gone = Source {
        path: music.path().join("gone.mp3").to_string_lossy().into_owned(),
        artist: String::new(),
        album: String::new(),
    };
    let plan = plan_export(&[a, b, gone], key.path(), &HashMap::new());
    let devices: Vec<String> = plan
        .copies
        .iter()
        .filter(|c| !c.missing)
        .map(|c| device_path(key.path(), &c.target))
        .collect();
    assert_eq!(
        devices,
        [
            "/Contents/Kolsch/Unknown Album/Song.mp3",
            "/Contents/Kolsch/Unknown Album/Song (2).mp3"
        ]
    );
    assert_eq!(plan.missing().len(), 1);
    assert_eq!(plan.bytes_needed(), 7);
    let mut seen = Vec::new();
    let copied = run_export(&plan, &mut |i, n, _| seen.push((i, n)), &|| false);
    assert_eq!(
        (copied.count, copied.errors.len(), seen),
        (2, 0, vec![(1, 2), (2, 2)])
    );
    assert!(plan.to_copy().is_empty(), "a second run copies nothing");
    for c in plan.copies.iter().filter(|c| !c.missing) {
        let mut part = c.target.file_name().expect("name").to_os_string();
        part.push(".part");
        assert!(!c.target.with_file_name(part).exists(), "no part file left");
        let key = (
            c.source.to_string_lossy().into_owned(),
            audio_fingerprint(&c.source),
        );
        let read = hash_text(track_hash(None, &c.source).expect("hash"));
        assert_eq!(
            copied.hashes.get(&key),
            Some(&read),
            "the copy's hash is the file's"
        );
        assert_eq!(std::fs::read(&c.target).ok(), std::fs::read(&c.source).ok());
    }
}

#[test]
fn more_files_than_a_batch_all_land_and_one_that_cannot_is_told() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let items: Vec<Source> = (0..70)
        .map(|i| source(music.path(), &format!("{i}.mp3"), "A", &[i; 9]))
        .collect();
    let plan = plan_export(&items, key.path(), &HashMap::new());
    // A folder where a copy has to go: only that one fails.
    let blocked = &plan.copies[3].target;
    std::fs::create_dir_all(blocked.join("in the way")).expect("dir");
    let copied = run_export(&plan, &mut |_, _, _| {}, &|| false);
    assert_eq!(copied.count, 69);
    assert_eq!(copied.errors.len(), 1, "{:?}", copied.errors);
    assert!(copied.errors[0].starts_with("3.mp3: "));
    let folder = blocked.parent().expect("folder");
    let left = std::fs::read_dir(folder).expect("read").flatten();
    assert!(
        left.map(|e| e.path())
            .all(|p| p.extension().is_none_or(|x| x != "part")),
        "no part file left"
    );
}

/// Copies the files of one folder to a drive and tells how long it took, by hand:
/// `FADES_COPY_FROM=/folder FADES_COPY_TO=/Volumes/X/new-folder`.
#[test]
#[ignore = "times a real drive"]
fn how_fast_a_drive_is_filled() {
    let var = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
    let items: Vec<Source> = std::fs::read_dir(var("FADES_COPY_FROM"))
        .expect("from")
        .flatten()
        .enumerate()
        .map(|(i, e)| Source {
            path: e.path().to_string_lossy().into_owned(),
            artist: format!("Artist {i}"),
            album: "Album".into(),
        })
        .collect();
    let plan = plan_export(&items, &var("FADES_COPY_TO"), &HashMap::new());
    let bytes = plan.bytes_needed();
    let start = std::time::Instant::now();
    let copied = run_export(&plan, &mut |_, _, _| {}, &|| false);
    let took = start.elapsed().as_secs_f64();
    assert!(copied.errors.is_empty(), "{:?}", copied.errors);
    eprintln!(
        "{} files, {:.0} MB in {took:.1} s: {:.1} MB/s",
        copied.count,
        bytes as f64 / 1e6,
        bytes as f64 / 1e6 / took
    );
}

#[test]
fn a_file_already_flat_on_the_key_stays_there() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let a = source(music.path(), "Flat.mp3", "A", b"same");
    std::fs::create_dir(key.path().join(AUDIO_DIRNAME)).expect("dir");
    std::fs::write(key.path().join("Contents/Flat.mp3"), b"same").expect("write");
    let plan = plan_export(&[a], key.path(), &HashMap::new());
    assert_eq!(
        device_path(key.path(), &plan.copies[0].target),
        "/Contents/Flat.mp3"
    );
}

#[test]
fn sidecars_are_swept_and_unchanged_files_left_alone() {
    let key = tempfile::tempdir().expect("key");
    std::fs::create_dir_all(key.path().join("a/.Trashes")).expect("dir");
    for f in ["a/._x.mp3", "a/.DS_Store", "a/.Trashes/._y", "a/_intro.mp3"] {
        std::fs::write(key.path().join(f), b"x").expect("write");
    }
    assert_eq!(strip_macos_metadata(key.path()), 2);
    assert!(key.path().join("a/_intro.mp3").is_file());
    let f = key.path().join("f.txt");
    assert!(write_if_changed(&f, b"1").expect("w"));
    assert!(!write_if_changed(&f, b"1").expect("w"));
    assert!(free_space(&key.path().join("not/yet")) > 0);
}

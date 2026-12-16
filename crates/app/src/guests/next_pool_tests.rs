use super::*;
use fades_library::drive_analysis::Sound;

fn track(path: &str, title: &str) -> ExternalTrack {
    ExternalTrack {
        path: path.into(),
        title: title.into(),
        bpm: Some(100.0),
        genre: "Tagged".into(),
        ..ExternalTrack::default()
    }
}

fn row(id: i64, t: &ExternalTrack) -> TrackRow {
    TrackRow {
        id,
        path: t.path.clone(),
        title: t.title.clone(),
        bpm: t.bpm,
        genre: t.genre.clone(),
        ..TrackRow::default()
    }
}

fn analysed_file(model: &str) -> DriveFile {
    let a = TrackAnalysis {
        bpm: Some(126.0),
        key: Some(3),
        genre: "Techno".into(),
        styles: vec![("dub techno".into(), 0.6)],
        measures: vec![("mood_party".into(), 0.7)],
        sound: Some(Sound {
            model: model.into(),
            vector: vec![1.0, 0.0],
        }),
        ..TrackAnalysis::default()
    };
    DriveFile::Read {
        tracks: [("Music/a.mp3".to_owned(), a)].into_iter().collect(),
        skipped: false,
    }
}

#[test]
fn next_guest_ids_never_meet_the_lists_ids() {
    assert_eq!(next_id(0), NEXT_BASE);
    assert_eq!(next_index(next_id(7)), Some(7));
    assert_eq!(next_index(-1), None, "a list's outside row");
    assert_eq!(next_index(-1_000_000), None);
    assert_eq!(next_index(42), None, "a library track");
}

#[test]
fn next_takes_a_guests_tracks_its_file_describes() {
    let tracks = [
        track("/Volumes/KEY/Music/a.mp3", "A"),
        track("/Volumes/KEY/Music/b.mp3", "B"),
        track("", "Not on the key"),
    ];
    let file = analysed_file("m");
    let drives = [Drive {
        guest: 5,
        root: Path::new("/Volumes/KEY"),
        tracks: &tracks,
        file: &file,
    }];
    let pool = build(&drives, &|_| false, &row, "m");
    assert_eq!(pool.rows.len(), 1, "b has no analysis: not suggested");
    let r = &pool.rows[0];
    assert_eq!((r.id, r.title.as_str()), (NEXT_BASE, "A"));
    assert_eq!((r.bpm, r.musical_key), (Some(126.0), Some(3)), "the file's");
    assert_eq!(r.genre, "Techno");
    assert_eq!(pool.origins, [(5, 0)]);
    let (id, measures) = &pool.measures[0];
    assert_eq!(*id, NEXT_BASE);
    assert!(measures.contains(&("style:dub techno".to_owned(), 0.6)));
    assert_eq!(pool.sounds, [(NEXT_BASE, vec![1.0, 0.0])]);
    let other = build(&drives, &|_| false, &row, "other model");
    assert!(other.sounds.is_empty(), "another model's vector");
}

#[test]
fn next_leaves_out_a_guest_track_the_library_has() {
    let tracks = [track("/Volumes/KEY/Music/a.mp3", "A")];
    let file = analysed_file("m");
    let drives = [Drive {
        guest: 1,
        root: Path::new("/Volumes/KEY"),
        tracks: &tracks,
        file: &file,
    }];
    let pool = build(&drives, &|t| t.title == "A", &row, "m");
    assert_eq!(pool.rows, Vec::<TrackRow>::new());
    let absent = DriveFile::Absent;
    let none = [Drive {
        file: &absent,
        ..drives[0]
    }];
    assert!(
        build(&none, &|_| false, &row, "m").rows.is_empty(),
        "no file"
    );
}

#[test]
fn next_notes_say_why_a_drive_is_not_suggested() {
    let read = analysed_file("m");
    let skipped = DriveFile::Read {
        tracks: HashMap::new(),
        skipped: true,
    };
    assert!(notes(&[Some(&read)]).is_empty(), "a drive with its file");
    assert!(notes(&[None]).is_empty(), "still being read");
    assert_eq!(
        notes(&[Some(&read), Some(&DriveFile::Absent)]),
        ["This drive has no Fades analysis: right-click it and choose Analyse."]
    );
    assert_eq!(
        notes(&[Some(&skipped)]),
        ["Some of this drive's analysis is from another Fades version and is not used."]
    );
    assert_eq!(notes(&[]), Vec::<&str>::new());
}

use super::*;
use crate::key_read::NoAnalysis;
use crate::pdb::edit::{Editor, TrackFields};
use crate::pdb::seed;
use fades_formats::nml::{CueKind, MusicalKey, Nml, Node};

/// An MP3 stream whose first frame is a header frame (an `Info` tag without the encoder's
/// extension): 1152 samples at 44.1 kHz before the music.
pub(crate) fn header_frame_mp3() -> Vec<u8> {
    let frame = || {
        let mut f = vec![0u8; 417];
        f[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        f
    };
    let mut info = frame();
    info[36..40].copy_from_slice(b"Info");
    let mut out = info;
    for _ in 0..4 {
        out.extend(frame());
    }
    out
}

pub(crate) const HEADER_FRAME_MS: f64 = 1152.0 / 44.1;

#[test]
fn locations_count_from_the_volume_root() {
    let v = KeyVolume {
        name: "DJSTICK".into(),
        dest_folders: vec!["Sets".into()],
    };
    let loc = location_of(&v, "/Contents/A: B/x.mp3");
    assert_eq!(loc.dir, "/:Sets/:Contents/:A// B/:");
    assert_eq!(loc.file, "x.mp3");
    assert_eq!(loc.primary_key(), "DJSTICK/:Sets/:Contents/:A// B/:x.mp3");
    let root = location_of(&KeyVolume::default(), "/x.mp3");
    assert_eq!((root.dir.as_str(), root.file.as_str()), ("/:", "x.mp3"));
}

#[test]
fn the_volume_is_the_mount_point_as_listed_or_the_drive() {
    let is_mount = |p: &Path| p == Path::new("/Volumes/Key");
    let list = |p: &Path| (p == Path::new("/Volumes")).then(|| vec!["KEY".to_owned()]);
    let v = mount_volume(Path::new("/Volumes/Key/Sets/A"), &is_mount, &list);
    assert_eq!(v.name, "KEY");
    assert_eq!(v.dest_folders, vec!["Sets".to_owned(), "A".to_owned()]);
    let nowhere = mount_volume(Path::new("/a/b"), &|p| p == Path::new("/"), &|_| None);
    assert_eq!(nowhere.name, NAMELESS_VOLUME);
    let drive = drive_volume(r"\\?\e:", vec!["Sets".into()]);
    assert_eq!((drive.name.as_str(), drive.dest_folders.len()), ("E:", 1));
}

#[test]
fn dates_and_the_mp3_lead() {
    assert_eq!(collection_date("2026-01-05").as_deref(), Some("2026/1/5"));
    assert_eq!(collection_date(""), None);
    assert_eq!(collection_date("2026-x-05"), None);
    let dir = tempfile::tempdir().expect("dir");
    let mp3 = dir.path().join("a.MP3");
    std::fs::write(&mp3, header_frame_mp3()).expect("write");
    assert!((untrimmed_lead_ms(&mp3) - HEADER_FRAME_MS).abs() < 1e-9);
    let flac = dir.path().join("a.flac");
    std::fs::write(&flac, header_frame_mp3()).expect("write");
    assert!(untrimmed_lead_ms(&flac).abs() < f64::EPSILON);
    assert!(untrimmed_lead_ms(&dir.path().join("none.mp3")).abs() < f64::EPSILON);
}

fn analysed_track() -> (KeyTrack, KeyAnalysis) {
    let t = KeyTrack {
        title: "Song".into(),
        artist: "A".into(),
        album: "Alb".into(),
        genre: "Techno".into(),
        key: MusicalKey::from_value(21),
        bpm: Some(128.0),
        duration_s: 200,
        bitrate_kbps: 320,
        stars: 4,
        date_added: "2026-12-04".into(),
        ..KeyTrack::default()
    };
    let cue = |start_ms, hotcue, len_ms| KeyCue {
        start_ms,
        hotcue,
        len_ms,
        ..KeyCue::default()
    };
    let a = KeyAnalysis {
        bpm: Some(127.999),
        first_beat_ms: Some(250.5),
        cues: vec![
            // A break of the library, unnamed: a plain cue named "Break".
            KeyCue {
                kind: crate::cue_types::CUE_BREAK,
                ..cue(30_000.0, None, 0.0)
            },
            KeyCue {
                name: "Drop".into(),
                rgb: Some((255, 0, 16)),
                ..cue(10_000.0, Some(1), 0.0)
            },
            cue(20_000.0, Some(0), 4000.0),
        ],
    };
    (t, a)
}

#[test]
fn an_entry_reads_back_with_the_public_reader() {
    let (t, a) = analysed_track();
    let v = KeyVolume {
        name: "KEY".into(),
        dest_folders: Vec::new(),
    };
    let loc = location_of(&v, "/Contents/a.mp3");
    let e = entry(&t, Some(&a), 26.0, &loc);
    let list = TreeList {
        key: PlaylistKey {
            folders: vec!["Gigs".into(), "Club".into()],
            name: "Set".into(),
        },
        keys: vec![loc.primary_key()],
        uuid: "u".into(),
    };
    let text = document(&[e], tree(&[list]));
    assert!(text.starts_with(&format!("{DECLARATION}\n{MARKER}\n<NML VERSION=\"20\">")));
    let nml: Nml = text.parse().expect("parses");
    let back = &nml.entries[0];
    assert_eq!(back.location.primary_key(), "KEY/:Contents/:a.mp3");
    assert_eq!(back.musical_key.map(MusicalKey::value), Some(21));
    assert_eq!(back.tempo.and_then(|t| t.bpm), Some(127.999));
    assert_eq!(
        (back.info.ranking, back.info.playtime),
        (Some(204), Some(200))
    );
    assert_eq!(back.info.import_date.as_deref(), Some("2026/12/4"));
    let cues: Vec<_> = back
        .cues
        .iter()
        .map(|c| (c.kind, c.start_ms, c.len_ms, c.hotcue, c.name.as_str()))
        .collect();
    assert_eq!(
        cues,
        vec![
            (CueKind::Grid, 276.5, 0.0, None, "n.n."),
            (CueKind::Loop, 20_026.0, 4000.0, Some(0), "n.n."),
            (CueKind::Cue, 10_026.0, 0.0, Some(1), "Drop"),
            (CueKind::Cue, 30_026.0, 0.0, None, "Break"),
        ]
    );
    assert_eq!(back.cues[0].grid_bpm, Some(127.999));
    assert_eq!(back.cues[2].color.as_deref(), Some("#FF0010"));
    let Some(Node::Folder { children, .. }) = &nml.playlists else {
        panic!("no root");
    };
    let Node::Folder { name, children } = &children[0] else {
        panic!("no folder");
    };
    assert_eq!(name, "Gigs");
    assert!(matches!(&children[0], Node::Folder { name, .. } if name == "Club"));
}

fn key_with_two_lists(dest: &Path) -> PathBuf {
    let mut ed = Editor::new(seed::build()).expect("seed");
    let id = ed
        .add_track(&TrackFields {
            title: "T".into(),
            file_path: "/Contents/a.mp3".into(),
            filename: "a.mp3".into(),
            tempo: 12_000,
            ..TrackFields::default()
        })
        .expect("track");
    let top = ed.create_playlist("collection", 0, false).expect("list");
    let gigs = ed.create_playlist("Gigs", 0, true).expect("folder");
    let set = ed.create_playlist("Set", gigs, false).expect("list");
    ed.create_playlist("Empty", 0, false).expect("list");
    ed.add_to_playlist(top, id).expect("entry");
    ed.add_to_playlist(set, id).expect("entry");
    let pdb = dest.join("export.pdb");
    std::fs::write(&pdb, ed.into_bytes()).expect("pdb");
    pdb
}

#[test]
fn the_collection_sits_beside_the_playlists_and_survives_their_tidying() {
    let key = tempfile::tempdir().expect("key");
    let dest = key.path();
    let pdb = key_with_two_lists(dest);
    // A stale top-level copy of ours of "Set", now in a folder.
    let out = dest.join(NML_DIRNAME);
    std::fs::create_dir_all(&out).expect("dir");
    std::fs::write(out.join("Set.nml"), format!("{DECLARATION}\n{MARKER}\n")).expect("w");
    let named = [
        PlaylistKey {
            folders: vec![],
            name: "collection".into(),
        },
        PlaylistKey {
            folders: vec!["Gigs".into()],
            name: "Set".into(),
        },
        PlaylistKey {
            folders: vec![],
            name: "Empty".into(),
        },
    ];
    let v = KeyVolume {
        name: "KEY".into(),
        dest_folders: Vec::new(),
    };
    let written = write_from_key(dest, &pdb, &named, &v, &NoAnalysis).expect("writes");
    assert_eq!(written.collection, out.join(COLLECTION_NAME));
    assert_eq!(
        written.playlists,
        vec![out.join("collection (2).nml"), out.join("Gigs/Set.nml")]
    );
    assert!(!out.join("Set.nml").exists(), "the stale copy is tidied");
    let all = Nml::from_path(&written.collection).expect("collection");
    assert_eq!(all.entries.len(), 1);
    let names: Vec<&str> = all.playlists.as_ref().map_or_else(Vec::new, |root| {
        root.walk().iter().map(|n| n.name()).collect()
    });
    assert_eq!(names, vec!["$ROOT", "collection", "Gigs", "Set", "Empty"]);
    let before = std::fs::read(&written.collection).expect("read");
    write_from_key(dest, &pdb, &named, &v, &NoAnalysis).expect("again");
    assert_eq!(std::fs::read(&written.collection).expect("read"), before);
}

use super::*;
use crate::anlz::Cue;
use crate::pdb::edit::{Editor, TrackFields};
use crate::pdb::seed;

fn node(id: u32, parent_id: u32, sort_order: u32, name: &str, is_folder: bool) -> TreeNode {
    TreeNode {
        id,
        parent_id,
        sort_order,
        name: name.into(),
        is_folder,
    }
}

#[test]
fn lists_come_in_tree_order_by_sort_order() {
    let tree = vec![
        node(1, 0, 2, "Gigs", true),
        node(2, 1, 1, "Late", false),
        node(3, 1, 0, "Early", false),
        node(4, 0, 1, "Top", false),
        // A parent that is not there: listed after the walk.
        node(5, 99, 0, "Lost", false),
    ];
    assert_eq!(tree_order(&tree), vec![4, 3, 2, 5]);
    // A folder that is its own parent does not loop.
    assert_eq!(
        tree_order(&[node(1, 1, 0, "Loop", true)]),
        Vec::<u32>::new()
    );
}

fn pdb_bytes() -> Vec<u8> {
    let mut ed = Editor::new(seed::build()).expect("seed");
    let fields = |path: &str, key: &str, tempo: u32| TrackFields {
        title: "T".into(),
        file_path: path.into(),
        filename: path.rsplit('/').next().unwrap_or_default().into(),
        artist: Some("A".into()),
        album: Some("Alb".into()),
        genre: Some("Techno".into()),
        key: Some(key.into()),
        date_added: "2026-12-04".into(),
        tempo,
        duration: 245,
        bitrate: 320,
        rating: 4,
        ..TrackFields::default()
    };
    let a = ed
        .add_track(&fields("/Contents/a.mp3", "8A", 12_800))
        .expect("a");
    let b = ed
        .add_track(&fields("/Contents/b.flac", "nonsense", 0))
        .expect("b");
    let gigs = ed.create_playlist("Gigs", 0, true).expect("folder");
    let set = ed.create_playlist("Set", gigs, false).expect("list");
    ed.create_playlist("Empty", 0, false).expect("list");
    ed.add_to_playlist(set, b).expect("entry");
    ed.add_to_playlist(set, a).expect("entry");
    ed.into_bytes()
}

#[test]
fn a_key_reads_back_as_plain_tracks_and_playlists() {
    let lib = KeyLibrary::from_database(&Database::parse(&pdb_bytes()).expect("parses"));
    let a = &lib.tracks[0];
    assert_eq!(a.device_path, "/Contents/a.mp3");
    assert_eq!((a.artist.as_str(), a.album.as_str()), ("A", "Alb"));
    assert_eq!(a.genre, "Techno");
    assert_eq!(a.key.map(MusicalKey::value), Some(21), "8A is A minor");
    assert!(a.bpm.is_some_and(|b| (b - 128.0).abs() < 1e-9));
    assert_eq!((a.duration_s, a.stars, a.rating()), (245, 4, 204));
    assert_eq!(a.date_added, "2026-12-04");
    let b = &lib.tracks[1];
    assert_eq!(
        (b.key, b.key_name.as_str(), b.bpm),
        (None, "nonsense", None)
    );
    let lists: Vec<_> = lib
        .playlists
        .iter()
        .map(|p| (p.key.folders.clone(), p.key.name.clone(), p.tracks.clone()))
        .collect();
    assert_eq!(
        lists,
        vec![
            (vec!["Gigs".to_owned()], "Set".to_owned(), vec![1, 0]),
            (vec![], "Empty".to_owned(), vec![])
        ]
    );
}

#[test]
fn an_exported_track_comes_back_in_the_library_timeline() {
    let t = DeviceTrack {
        device_path: "/Contents/a.mp3".into(),
        bpm: 127.99,
        first_beat_ms: 245.25,
        cues: vec![
            Cue {
                time_ms: 9995,
                hot_cue: 2,
                comment: "Drop".into(),
                rgb: Some((1, 2, 3)),
                ..Cue::default()
            },
            Cue {
                time_ms: 19995,
                hot_cue: 0,
                loop_end_ms: Some(23995),
                ..Cue::default()
            },
        ],
        ..DeviceTrack::default()
    };
    let a = analysis_of(&t, -5.0);
    assert!(a.first_beat_ms.is_some_and(|f| (f - 250.25).abs() < 1e-9));
    assert_eq!(a.bpm, Some(127.99));
    assert_eq!(
        a.cues,
        vec![
            KeyCue {
                start_ms: 10_000.0,
                hotcue: Some(1),
                len_ms: 0.0,
                name: "Drop".into(),
                rgb: Some((1, 2, 3)),
                kind: 0,
            },
            KeyCue {
                start_ms: 20_000.0,
                hotcue: None,
                len_ms: 4000.0,
                ..KeyCue::default()
            }
        ]
    );
    let source = Exported::new(std::slice::from_ref(&t), -5.0);
    let on_key = KeyTrack {
        device_path: t.device_path.clone(),
        ..KeyTrack::default()
    };
    assert_eq!(source.analysis(&on_key), Some(a));
    assert_eq!(source.analysis(&KeyTrack::default()), None);
    assert_eq!(NoAnalysis.analysis(&on_key), None);
    let gridless = analysis_of(&DeviceTrack::default(), 0.0);
    assert_eq!((gridless.bpm, gridless.first_beat_ms), (None, None));
}

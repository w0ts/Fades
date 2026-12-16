use std::collections::HashSet;

use fades_library::outside::guest::{self as guests, GuestKind};

use super::*;
use crate::key_fixture::{OFFSET_MS, expected_cues, export, list, sources};
use crate::key_read::KeyPlaylist;
use crate::m3u::PlaylistKey;
use crate::manifest::{DB_DIR, MANIFEST_NAME};

fn reader(collection: HashSet<String>) -> PlayersKey {
    PlayersKey::new(
        "Players' key",
        Arc::new(move || CollectionIndex::new(collection.clone(), [])),
    )
}

/// A key written by the export: Alpha and Beta, in "Gigs/Set" and "Top".
fn written_key(music: &Path, key: &Path) -> Vec<crate::track::SourceTrack> {
    let src = sources(music);
    let lists = vec![
        list(&["Gigs"], "Set", vec![1, 0]),
        list(&[], "Top", vec![0]),
    ];
    export(&src, key, lists, false);
    src
}

#[test]
fn a_players_key_reads_as_a_guest_with_its_marks() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let root = key.path();
    let src = written_key(music.path(), root);
    let r = reader(HashSet::new());
    assert!(r.detect(root));
    let read = r.read(root).expect("reads");
    assert_eq!(read.own, None, "none of its tracks is in the collection");
    let lib = &read.library;
    let titles: Vec<&str> = lib.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Alpha", "Beta"]);
    let a = &lib.tracks[0];
    assert!(Path::new(&a.path).starts_with(root) && Path::new(&a.path).is_file());
    assert_eq!((a.artist.as_str(), a.genre.as_str()), ("Art", "Techno"));
    assert_eq!(a.musical_key, Some(21));
    assert!(a.bpm.is_some_and(|b| (b - 127.99).abs() < 1e-9));
    assert_eq!((a.rating, a.import_date.as_str()), (204, "2026/12/4"));
    assert_eq!(
        lib.playlists,
        vec![
            ExternalNode::Folder {
                name: "Gigs".into(),
                children: vec![ExternalNode::Playlist {
                    name: "Set".into(),
                    tracks: vec![1, 0],
                }],
            },
            ExternalNode::Playlist {
                name: "Top".into(),
                tracks: vec![0],
            },
        ]
    );

    for (i, source) in src.iter().enumerate() {
        let marks = r.marks(root, i, &lib.tracks[i]).expect("marks");
        let got: Vec<_> = marks
            .cues
            .iter()
            .map(|c| (c.start_s * 1000.0, c.hotcue, c.len_s * 1000.0, c.kind, c))
            .collect();
        let want = expected_cues(source);
        assert_eq!(got.len(), want.len(), "{}", source.title);
        for (g, w) in got.iter().zip(&want) {
            assert!((g.0 - w.0).abs() <= 1.0, "{g:?} {w:?}");
            assert!((g.2 - w.2).abs() <= 1.0, "{g:?} {w:?}");
            assert_eq!((g.1, g.3, &g.4.name, &g.4.color), (w.1, w.5, &w.3, &w.4));
        }
        let grid = marks.grid.expect("grid");
        let anchor = source.grid_anchor_s.expect("anchor");
        assert!((grid.anchor_s - anchor).abs() <= 0.001, "{grid:?}");
        assert!((grid.bpm - source.bpm.expect("bpm")).abs() < 0.006);
    }
    // Read again by the path alone, as a reader that has not read the key would.
    let fresh = reader(HashSet::new());
    let again = fresh.marks(root, 9, &lib.tracks[0]).expect("marks");
    assert_eq!(again.cues.len(), expected_cues(&src[0]).len());
}

#[test]
fn our_key_with_its_tracks_in_the_collection_is_the_users_own() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let root = key.path();
    let src = written_key(music.path(), root);
    let collection: HashSet<String> = [src[1].path.clone(), "/elsewhere.mp3".into()].into();
    let read = reader(collection.clone()).read(root).expect("reads");
    assert_eq!(read.own, Some(vec![None, Some(src[1].path.clone())]));

    // Wired the way the app does: the reader goes first, and the row loads the collection's.
    let readers: Vec<Arc<dyn GuestReader>> = vec![Arc::new(reader(collection.clone()))];
    let kind = guests::guest_kind(root, &readers);
    assert_eq!(kind, GuestKind::Reader(0));
    let wired = guests::read_guest(&kind, root, &readers).expect("reads");
    assert_eq!(wired.own, read.own);

    // A foreign key: no record of ours, so nothing is the user's, whatever the paths.
    std::fs::remove_file(root.join(DB_DIR).join(MANIFEST_NAME)).expect("record");
    assert_eq!(reader(collection).read(root).expect("reads").own, None);
    let marks = reader(HashSet::new())
        .marks(root, 0, &read.library.tracks[0])
        .expect("marks");
    let first = expected_cues(&src[0])[0].0;
    assert!(
        (marks.cues[0].start_s * 1000.0 - (first + OFFSET_MS)).abs() <= 1.0,
        "no record, no nudge taken off"
    );
}

#[test]
fn a_key_with_only_the_one_library_database_is_left_to_the_app() {
    let key = tempfile::tempdir().expect("key");
    let root = key.path();
    let db = root.join(DB_DIR).join("exportLibrary.db");
    std::fs::create_dir_all(db.parent().expect("dir")).expect("dir");
    std::fs::write(&db, b"").expect("db");
    let r = reader(HashSet::new());
    assert!(!r.detect(root));
    let readers: Vec<Arc<dyn GuestReader>> = vec![Arc::new(r)];
    assert_eq!(guests::guest_kind(root, &readers), GuestKind::OneLibrary);
    assert!(readers[0].read(root).is_err(), "no players' database");
}

#[test]
fn playlists_nest_in_their_folders_and_paths_map_both_ways() {
    let key = |folders: &[&str], name: &str, tracks: Vec<usize>| KeyPlaylist {
        key: PlaylistKey {
            folders: folders.iter().map(|f| (*f).to_owned()).collect(),
            name: name.into(),
        },
        tracks,
    };
    let tree = playlist_tree(&[
        key(&["A", "B"], "One", vec![0]),
        key(&["A"], "Two", vec![]),
        key(&[], "Three", vec![1]),
    ]);
    let ExternalNode::Folder { name, children } = &tree[0] else {
        panic!("a folder first");
    };
    assert_eq!((name.as_str(), children.len(), tree.len()), ("A", 2, 2));
    assert!(matches!(&children[0], ExternalNode::Folder { name, .. } if name == "B"));
    let root = Path::new("/Volumes/KEY");
    let file = file_on_key(root, "/Contents/A/x.mp3");
    assert_eq!(file, Path::new("/Volumes/KEY/Contents/A/x.mp3"));
    assert_eq!(
        device_path_of(root, &file).as_deref(),
        Some("/Contents/A/x.mp3")
    );
    assert_eq!(device_path_of(root, Path::new("/elsewhere/x.mp3")), None);
}

#[test]
fn our_key_on_another_computer_is_the_users_own_by_content() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let elsewhere = tempfile::tempdir().expect("the other computer's music");
    let root = key.path();
    let src = written_key(music.path(), root);
    // The same music under other paths: Alpha the same file, Beta the same name and size
    // but other content.
    let alpha = elsewhere.path().join("a.flac");
    std::fs::copy(&src[0].path, &alpha).expect("alpha");
    let beta = elsewhere.path().join("b.flac");
    std::fs::write(&beta, b"not really flac c").expect("beta");
    let paths: HashSet<String> = [&alpha, &beta]
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let read = reader(paths).read(root).expect("reads");
    assert_eq!(
        read.own,
        Some(vec![Some(alpha.to_string_lossy().into_owned()), None])
    );
}

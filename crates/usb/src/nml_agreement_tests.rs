//! The three libraries of one key agree: a synthetic export is run, then the players'
//! `export.pdb` and analysis files, the NML collection (read with the public reader) and the
//! `OneLibrary` rows are read back and compared track by track and list by list.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use fades_formats::nml::{CueKind, Entry, MusicalKey, Nml, Node};

use super::tests::{HEADER_FRAME_MS, header_frame_mp3};
use super::*;
use crate::anlz::{self, Cue};
use crate::cue_types::{CUE_FADE_IN, CUE_FADE_OUT, CUE_LOAD, key_name};
use crate::existing::tree_positions;
use crate::export::Options;
use crate::job::{Job, Status, run};
use crate::m3u::Playlists;
use crate::manifest::DB_DIR;
use crate::pdb::read::Database;
use crate::pdb::seed;
use crate::track::{CUE_LOOP, SourceCue, SourceTrack, cue_name, device_track_from, parse_rgb};

const OFFSET_MS: f64 = -5.0;

fn cue(kind: i32, start_s: f64, hotcue: Option<u8>) -> SourceCue {
    SourceCue {
        kind,
        start_s,
        hotcue,
        ..SourceCue::default()
    }
}

fn sources(music: &Path) -> Vec<SourceTrack> {
    std::fs::write(music.join("a.mp3"), header_frame_mp3()).expect("a");
    std::fs::write(music.join("b.flac"), b"not really flac").expect("b");
    let a = SourceTrack {
        path: music.join("a.mp3").to_string_lossy().into_owned(),
        title: "Alpha".into(),
        artist: "Art".into(),
        bpm: Some(127.99),
        grid_anchor_s: Some(0.3),
        duration_s: Some(30.0),
        musical_key: Some(21),
        rating: 204,
        cues: vec![
            cue(CUE_GRID, 0.3, None),
            cue(0, 0.3, Some(0)),
            SourceCue {
                name: "Drop".into(),
                color: Some("#FF8000".into()),
                ..cue(0, 5.0, Some(1))
            },
            SourceCue {
                len_s: 2.0,
                ..cue(CUE_LOOP, 10.0, Some(2))
            },
            cue(0, 15.0, None),
            // A fade in, a fade out in a slot and a named load point: memory cues on the key.
            cue(CUE_FADE_IN, 1.0, None),
            cue(CUE_FADE_OUT, 25.0, Some(3)),
            SourceCue {
                name: "Start".into(),
                ..cue(CUE_LOAD, 0.5, None)
            },
        ],
        ..SourceTrack::default()
    };
    let b = SourceTrack {
        path: music.join("b.flac").to_string_lossy().into_owned(),
        title: "Beta".into(),
        bpm: Some(140.0),
        grid_anchor_s: Some(0.1),
        duration_s: Some(20.0),
        cues: vec![cue(0, 2.0, Some(0))],
        ..SourceTrack::default()
    };
    vec![a, b]
}

fn key_of(folders: &[&str], name: &str) -> PlaylistKey {
    PlaylistKey {
        folders: folders.iter().map(|f| (*f).to_owned()).collect(),
        name: name.into(),
    }
}

fn make_job(
    tracks: Vec<crate::track::DeviceTrack>,
    dest: &Path,
    playlists: Playlists,
    merge: bool,
) -> Job {
    Job {
        tracks,
        dest: dest.to_path_buf(),
        seed: seed::build(),
        playlists,
        options: Options {
            merge,
            refresh_existing: true,
            reanalyse: false,
            today: "2026-12-04".into(),
        },
        sweep_orphans: false,
        cache: None,
        offset_ms: OFFSET_MS,
        pace: None,
        drive_analysis: crate::drive_file::Analyses::new(),
        engine: false,
    }
}

fn run_job(j: Job) -> crate::job::Outcome {
    let out = run(j, &Mutex::new(Status::default()), &AtomicBool::new(false));
    let report = out.report.as_ref().expect("report");
    assert!(report.ok(), "{:?}", report.errors);
    out
}

/// A list: its folders, its name and its tracks (primary keys or paths), in order.
type List = (Vec<String>, String, Vec<String>);

/// Every list in an NML tree.
fn nml_lists(node: &Node, folders: &mut Vec<String>, out: &mut Vec<List>) {
    match node {
        Node::Folder { name, children } => {
            let root = name == "$ROOT";
            if !root {
                folders.push(name.clone());
            }
            for c in children {
                nml_lists(c, folders, out);
            }
            if !root {
                folders.pop();
            }
        }
        Node::Playlist { name, entries, .. } => {
            out.push((folders.clone(), name.clone(), entries.clone()));
        }
        _ => {}
    }
}

/// The `OneLibrary` database on the key, decrypted: (path by id, lists with their paths).
fn onelibrary_rows(dest: &Path) -> (HashMap<i64, (String, i64)>, Vec<List>) {
    let cipher = std::fs::read(dest.join(DB_DIR).join(crate::onelibrary::DB_NAME)).expect("db");
    let plain = crate::sqlcipher::decrypt_with(
        &cipher,
        crate::onelibrary::PASSPHRASE,
        crate::sqlcipher::KDF_ITERATIONS,
    );
    let work = tempfile::tempdir().expect("work");
    let path = work.path().join("plain.db");
    std::fs::write(&path, plain).expect("plain");
    let conn = rusqlite::Connection::open(&path).expect("opens");
    let mut stmt = conn
        .prepare("SELECT content_id, path, bpmx100 FROM content")
        .expect("content");
    let content: HashMap<i64, (String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("rows");
    let mut stmt = conn
        .prepare("SELECT playlist_id, name, attribute, playlist_id_parent FROM playlist")
        .expect("playlist");
    let nodes: Vec<(i64, String, i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("rows");
    let by_id: HashMap<i64, &(i64, String, i64, i64)> = nodes.iter().map(|n| (n.0, n)).collect();
    let mut lists = Vec::new();
    for n in nodes.iter().filter(|n| n.2 == 0) {
        let mut folders = Vec::new();
        let mut parent = n.3;
        while let Some(p) = by_id.get(&parent) {
            folders.insert(0, p.1.clone());
            parent = p.3;
        }
        let mut stmt = conn
            .prepare(
                "SELECT content_id FROM playlist_content WHERE playlist_id = ? ORDER BY sequenceNo",
            )
            .expect("entries");
        let paths: Vec<String> = stmt
            .query_map([n.0], |r| r.get::<_, i64>(0))
            .expect("rows")
            .map(|id| content[&id.expect("id")].0.clone())
            .collect();
        lists.push((folders, n.1.clone(), paths));
    }
    (content, lists)
}

/// The cues an NML entry implies on the key: its times back on the key's timeline.
fn cues_on_key(e: &Entry, lead_ms: f64) -> (Vec<Cue>, Vec<Cue>) {
    let to_key = |ms: f64| (ms - lead_ms + OFFSET_MS).round() as i64;
    let (hot, memory): (Vec<Cue>, Vec<Cue>) = e
        .cues
        .iter()
        .filter(|c| c.kind != CueKind::Grid)
        .map(|c| Cue {
            time_ms: to_key(c.start_ms),
            hot_cue: c.hotcue.map_or(0, |h| u32::from(h) + 1),
            loop_end_ms: (c.len_ms > 0.0).then(|| to_key(c.start_ms + c.len_ms)),
            rgb: c.color.as_deref().and_then(parse_rgb),
            comment: key_name(i32::from(c.kind), cue_name(&c.name)),
            kind: i32::from(c.kind),
        })
        .partition(|c| c.hot_cue > 0);
    (hot, memory)
}

fn tag_bytes(anlz: &anlz::Anlz, fourcc: [u8; 4]) -> Vec<Vec<u8>> {
    anlz.tags
        .iter()
        .filter(|t| t.fourcc == fourcc)
        .map(|t| t.body.clone())
        .collect()
}

/// The grid and the cues of one NML entry, rebuilt with the analysis builders, are the
/// tags the key holds.
fn agrees_with_analysis(dest: &Path, row: &crate::pdb::read::Track, e: &Entry, lead_ms: f64) {
    let dat_path = dest.join(row.analyze_path().trim_start_matches('/'));
    let dat = anlz::parse(&std::fs::read(&dat_path).expect("dat")).expect("dat parses");
    let ext = anlz::parse(&std::fs::read(dat_path.with_extension("EXT")).expect("ext"))
        .expect("ext parses");
    let grid = e.grid_cue().expect("grid");
    let bpm = grid.grid_bpm.expect("grid bpm");
    let first_on_key = grid.start_ms - lead_ms + OFFSET_MS;
    let beats = anlz::beats_from_grid(bpm, first_on_key, f64::from(row.duration) * 1000.0);
    let pqtz = anlz::beat_grid_tag(&beats).expect("pqtz");
    assert_eq!(
        tag_bytes(&dat, *b"PQTZ"),
        vec![pqtz.body],
        "{}",
        row.file_path()
    );
    let (hot, memory) = cues_on_key(e, lead_ms);
    let expected = vec![
        anlz::cue2_tag(&hot, true).expect("hot").body,
        anlz::cue2_tag(&memory, false).expect("memory").body,
    ];
    assert_eq!(tag_bytes(&ext, *b"PCO2"), expected, "{}", row.file_path());
}

#[test]
fn the_players_library_the_collection_and_onelibrary_agree() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let dest = key.path();
    let src = sources(music.path());
    let tracks = src
        .iter()
        .map(|t| device_track_from(t, OFFSET_MS))
        .collect();
    let lists = vec![
        (key_of(&["Gigs"], "Set"), vec![1, 0]),
        (key_of(&[], "Top"), vec![0]),
    ];
    let out = run_job(make_job(tracks, dest, lists, false));
    assert_eq!(out.nml_written, 3, "the collection and two playlists");

    let db = Database::from_file(&dest.join(DB_DIR).join("export.pdb")).expect("pdb");
    let nml = Nml::from_path(dest.join("Traktor/collection.nml")).expect("collection");
    let (content, one_lists) = onelibrary_rows(dest);
    let volume = KeyVolume::of(dest);
    assert_eq!(
        (db.tracks.len(), nml.entries.len(), content.len()),
        (2, 2, 2)
    );
    let mut key_of_path: HashMap<String, String> = HashMap::new();
    for (row, s) in db.tracks.iter().zip(&src) {
        let pk = location_of(&volume, row.file_path()).primary_key();
        let e = nml.entry_by_key(&pk).expect("entry for every row");
        let one = &content[&i64::from(row.id)];
        assert_eq!(one.0, row.file_path(), "same path in OneLibrary");
        assert_eq!(one.1, i64::from(row.tempo), "same tempo in OneLibrary");
        let bpm = e.tempo.and_then(|t| t.bpm).expect("tempo");
        let source_bpm = s.bpm.expect("bpm");
        assert!((bpm - source_bpm).abs() < 1e-6);
        assert_eq!(row.tempo, (source_bpm * 100.0).round() as u32);
        let lead = untrimmed_lead_ms(&dest.join(row.file_path().trim_start_matches('/')));
        let first = e.grid_cue().expect("grid").start_ms - lead;
        let anchor_ms = s.grid_anchor_s.expect("anchor") * 1000.0;
        assert!(
            (first - anchor_ms).abs() < 1.0,
            "first beat {first} vs {anchor_ms}"
        );
        agrees_with_analysis(dest, row, e, lead);
        key_of_path.insert(row.file_path().to_owned(), pk);
    }
    // The MP3's positions carry its header frame; the other file's do not.
    let alpha = nml
        .entries
        .iter()
        .find(|e| e.title.as_deref() == Some("Alpha"))
        .expect("a");
    let cues: Vec<_> = alpha
        .cues
        .iter()
        .map(|c| {
            (
                c.kind,
                (c.start_ms - HEADER_FRAME_MS).round(),
                c.len_ms,
                c.hotcue,
                c.name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        cues,
        vec![
            (CueKind::Grid, 300.0, 0.0, None, "n.n."),
            (CueKind::Cue, 5000.0, 0.0, Some(1), "Drop"),
            (CueKind::Loop, 10_000.0, 2000.0, Some(2), "n.n."),
            (CueKind::Load, 500.0, 0.0, None, "Start"),
            (CueKind::FadeIn, 1000.0, 0.0, None, "n.n."),
            (CueKind::Cue, 15_000.0, 0.0, None, "n.n."),
            (CueKind::FadeOut, 25_000.0, 0.0, None, "n.n."),
        ]
    );
    assert_eq!(alpha.cues[1].color.as_deref(), Some("#FF8000"));
    assert_eq!(alpha.musical_key.map(MusicalKey::value), Some(21));
    markers_are_memory_cues_on_the_key(dest, &db);
    trees_agree(dest, &db, &nml, one_lists, &key_of_path);
    merging_keeps_what_was_there(music.path(), dest);
}

/// On the key, Alpha's fades and load point are memory cues; one without a name carries its
/// type's word.
fn markers_are_memory_cues_on_the_key(dest: &Path, db: &Database) {
    let alpha = db
        .tracks
        .iter()
        .find(|r| r.title() == "Alpha")
        .expect("row");
    let ext = std::fs::read(
        dest.join(alpha.analyze_path().trim_start_matches('/'))
            .with_extension("EXT"),
    )
    .expect("ext");
    let mut on_key: Vec<_> = fades_library::outside::anlz::cues(&[], &ext)
        .into_iter()
        .filter(|c| c.hotcue.is_none())
        .map(|c| (c.start_ms + 5, c.comment))
        .collect();
    on_key.sort_unstable();
    assert_eq!(
        on_key,
        vec![
            (500, "Start".to_owned()),
            (1000, "Fade in".to_owned()),
            (15_000, String::new()),
            (25_000, "Fade out".to_owned()),
        ]
    );
}

/// One playlist tree in all three, and a playlist file holds its list and the same
/// entries as the collection.
fn trees_agree(
    dest: &Path,
    db: &Database,
    nml: &Nml,
    one_lists: Vec<List>,
    key_of_path: &HashMap<String, String>,
) {
    let positions: HashMap<u32, PlaylistKey> = tree_positions(&db.tree).into_iter().collect();
    let path_of: HashMap<u32, &str> = db.tracks.iter().map(|t| (t.id, t.file_path())).collect();
    let mut entries = db.entries.clone();
    entries.sort_by_key(|e| (e.playlist_id, e.entry_index));
    let mut pdb_lists: Vec<List> = positions
        .iter()
        .map(|(id, k)| {
            let keys = entries
                .iter()
                .filter(|e| e.playlist_id == *id)
                .map(|e| key_of_path[path_of[&e.track_id]].clone())
                .collect();
            (k.folders.clone(), k.name.clone(), keys)
        })
        .collect();
    let mut nml_tree = Vec::new();
    nml_lists(
        nml.playlists.as_ref().expect("tree"),
        &mut Vec::new(),
        &mut nml_tree,
    );
    let mut one_tree: Vec<_> = one_lists
        .into_iter()
        .map(|(f, n, paths)| (f, n, paths.iter().map(|p| key_of_path[p].clone()).collect()))
        .collect();
    pdb_lists.sort();
    nml_tree.sort();
    one_tree.sort();
    assert_eq!(nml_tree, pdb_lists);
    assert_eq!(one_tree, pdb_lists);
    assert_eq!(pdb_lists.len(), 2);
    let set = Nml::from_path(dest.join("Traktor/Gigs/Set.nml")).expect("set");
    let mut set_tree = Vec::new();
    nml_lists(
        set.playlists.as_ref().expect("tree"),
        &mut Vec::new(),
        &mut set_tree,
    );
    let in_collection = pdb_lists.iter().find(|l| l.1 == "Set").expect("set");
    assert_eq!(
        set_tree,
        vec![(vec![], "Set".to_owned(), in_collection.2.clone())]
    );
    for e in &set.entries {
        assert_eq!(Some(e), nml.entry_by_key(&e.location.primary_key()));
    }
}

/// A later export that adds to the key: the collection still lists every track and list.
fn merging_keeps_what_was_there(music: &Path, dest: &Path) {
    let alpha_of = |nml: &Nml| {
        nml.entries
            .iter()
            .find(|e| e.title.as_deref() == Some("Alpha"))
            .expect("a")
            .clone()
    };
    let before = alpha_of(&Nml::from_path(dest.join("Traktor/collection.nml")).expect("before"));
    std::fs::write(music.join("c.flac"), b"another").expect("c");
    let c = SourceTrack {
        path: music.join("c.flac").to_string_lossy().into_owned(),
        title: "Gamma".into(),
        bpm: Some(122.0),
        duration_s: Some(10.0),
        ..SourceTrack::default()
    };
    let lists = vec![(key_of(&[], "Next"), vec![0])];
    let out = run_job(make_job(
        vec![device_track_from(&c, OFFSET_MS)],
        dest,
        lists,
        true,
    ));
    assert_eq!(out.nml_written, 2, "the collection and the one list named");
    let nml = Nml::from_path(dest.join("Traktor/collection.nml")).expect("collection");
    let titles: Vec<_> = nml.entries.iter().filter_map(|e| e.title.clone()).collect();
    assert_eq!(titles.len(), 3, "{titles:?}");
    let mut tree = Vec::new();
    nml_lists(
        nml.playlists.as_ref().expect("tree"),
        &mut Vec::new(),
        &mut tree,
    );
    let mut names: Vec<_> = tree.iter().map(|l| l.1.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["Next", "Set", "Top"]);
    // Carried over, a track keeps its row's tempo, and its grid and cues are read back from
    // its analysis files: the same as the export that wrote it said, to the millisecond. A
    // fade or load point the key names with its type's word is that type again; one with a
    // name of its own comes back as a cue of that name (the key does not hold the type).
    let alpha = alpha_of(&nml);
    assert_eq!(alpha.tempo.and_then(|t| t.bpm), Some(127.99));
    assert_eq!(alpha.cues.len(), before.cues.len());
    for (now, was) in alpha.cues.iter().zip(&before.cues) {
        let marker = matches!(was.kind, CueKind::FadeIn | CueKind::FadeOut | CueKind::Load);
        let kind = if marker && was.name != "n.n." {
            CueKind::Cue
        } else {
            was.kind
        };
        assert_eq!(
            (now.kind, now.hotcue, &now.name, &now.color, now.grid_bpm),
            (kind, was.hotcue, &was.name, &was.color, was.grid_bpm)
        );
        assert!(
            (now.start_ms - was.start_ms).abs() <= 1.0,
            "{now:?} {was:?}"
        );
        assert!((now.len_ms - was.len_ms).abs() <= 1.0, "{now:?} {was:?}");
    }
    assert!(
        dest.join("Traktor/Gigs/Set.nml").is_file(),
        "not named, left alone"
    );
}

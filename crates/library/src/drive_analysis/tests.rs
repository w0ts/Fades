use super::codec::{self, MEASURES, SOUNDS, TAGS, TEMPO_KEY};
use super::*;
use crate::Library;

fn analysis(n: usize) -> TrackAnalysis {
    // Numbers with no pattern to compress, as a model's are.
    let mut state = (n as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let vector: Vec<f32> = (0..512)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % 2001) as f32 / 1000.0 - 1.0
        })
        .collect();
    TrackAnalysis {
        bpm: Some(120.0 + (n % 20) as f64),
        key: Some((n % 24) as u8),
        genre: "Techno, Minimal".into(),
        label: "planet rhythm".into(),
        styles: vec![("techno".into(), 0.75), ("minimal".into(), 0.25)],
        measures: vec![("mood_party".into(), 0.5), ("rating".into(), 4.0)],
        sound: Some(Sound {
            model: "model-a".into(),
            vector,
        }),
    }
}

fn entry(n: usize) -> Entry {
    Entry {
        path: format!("Contents/Artist {n}/Track {n}.mp3"),
        size: 9_000_000 + n as u64,
        modified: 1_765_000_000 + n as i64,
        analysis: analysis(n),
    }
}

/// A folder standing in for a drive, removed when dropped.
struct Root(PathBuf);

impl Root {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let n = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    dot / n(a) / n(b)
}

#[test]
fn drive_analysis_round_trips() {
    let entries = vec![entry(1), entry(2), Entry::default()];
    let decoded = codec::decode(&codec::encode(&entries).unwrap()).unwrap();
    assert_eq!(decoded.skipped, Vec::<String>::new());
    assert_eq!(decoded.entries.len(), 3);
    for (got, want) in decoded.entries.iter().zip(&entries) {
        assert_eq!(
            (&got.path, got.size, got.modified),
            (&want.path, want.size, want.modified)
        );
        let (g, w) = (&got.analysis, &want.analysis);
        assert_eq!((g.bpm, g.key), (w.bpm, w.key));
        assert_eq!(
            (&g.genre, &g.label, &g.styles),
            (&w.genre, &w.label, &w.styles)
        );
        assert_eq!(g.measures, w.measures);
        match (&g.sound, &w.sound) {
            (Some(g), Some(w)) => {
                assert_eq!(g.model, w.model);
                assert!(cosine(&g.vector, &w.vector) > 0.999, "kept close");
            }
            (g, w) => assert_eq!(g.is_some(), w.is_some()),
        }
    }
}

#[test]
fn drive_analysis_uses_the_parts_it_knows_and_names_the_others() {
    let entries = vec![entry(1)];
    // A later version of the measures, and a part this version never heard of.
    let extra = [
        (MEASURES.0, MEASURES.1 + 1, vec![1, 2, 3]),
        ("rhythm", 1, vec![9; 16]),
    ];
    let bytes = codec::encode_with(&entries, &extra).unwrap();
    let decoded = codec::decode(&bytes).unwrap();
    assert_eq!(decoded.skipped, ["measures v2", "rhythm v1"]);
    let a = &decoded.entries[0].analysis;
    assert_eq!(a.bpm, Some(121.0), "tempo and key still used");
    assert_eq!(a.genre, "Techno, Minimal", "tags still used");
    assert!(a.sound.is_some(), "sounds still used");
    assert_eq!(
        a.measures, entries[0].analysis.measures,
        "this version's own measures part came first and is kept"
    );
}

#[test]
fn drive_analysis_part_cut_short_is_skipped_whole() {
    let entries = vec![entry(1), entry(2)];
    // A second sounds part, too short for its two tracks.
    let file = codec::encode_with(&entries, &[(SOUNDS.0, SOUNDS.1, vec![0u8; 3])]).unwrap();
    let decoded = codec::decode(&file).unwrap();
    assert_eq!(decoded.skipped, ["sounds v1"]);
    assert!(
        decoded.entries.iter().all(|e| e.analysis.sound.is_some()),
        "the whole part read first stays, nothing of the cut one"
    );
}

#[test]
fn drive_analysis_of_a_newer_layout_gives_no_track() {
    let mut bytes = codec::encode(&[entry(1)]).unwrap();
    bytes[8..10].copy_from_slice(&(codec::SCHEMA + 1).to_le_bytes());
    let decoded = codec::decode(&bytes).unwrap();
    assert_eq!(decoded.entries, Vec::<Entry>::new());
    assert_eq!(decoded.skipped, ["schema v2"]);
    assert!(codec::decode(b"not ours").is_err());
}

#[test]
fn drive_analysis_parts_are_known_by_name_and_version() {
    for (name, version) in [TEMPO_KEY, MEASURES, SOUNDS, TAGS] {
        assert!(!name.is_empty() && version >= 1);
    }
}

#[test]
fn drive_analysis_of_a_changed_file_is_not_trusted() {
    let dir = std::env::temp_dir().join(format!("fades-drive-analysis-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    let root = Root(dir);
    let music = root.path().join("Contents");
    std::fs::create_dir_all(&music).unwrap();
    let (a, b) = (music.join("a.mp3"), music.join("b.mp3"));
    std::fs::write(&a, b"aaaa").unwrap();
    std::fs::write(&b, b"bbbb").unwrap();
    let entries: Vec<Entry> = [&a, &b]
        .iter()
        .map(|p| entry_for(root.path(), p, analysis(1)).unwrap())
        .collect();
    assert_eq!(entries[0].path, "Contents/a.mp3");
    write(root.path(), &entries).unwrap();
    assert!(file(root.path()).is_file());
    assert_eq!(read_trusted(root.path()).unwrap().unwrap().entries.len(), 2);
    std::fs::write(&b, b"bbbbbbbb").unwrap();
    let left = read_trusted(root.path()).unwrap().unwrap();
    let paths: Vec<&str> = left.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["Contents/a.mp3"], "a size changed: dropped");
    let mut moved = entries[0].clone();
    moved.modified += 10;
    assert!(
        !still_true(&moved, file_facts(&a)),
        "a modified time changed"
    );
    assert!(still_true(&entries[0], file_facts(&a)));
    assert!(read_trusted(&root.path().join("none")).unwrap().is_none());
}

#[test]
fn drive_analysis_new_entries_take_the_place_of_old_ones() {
    let mut newer = entry(1);
    newer.analysis.bpm = Some(99.0);
    let all = merged(vec![entry(1), entry(2)], vec![newer.clone(), entry(3)]);
    let paths: Vec<&str> = all.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths.len(), 3);
    assert_eq!(
        all.iter()
            .find(|e| e.path == newer.path)
            .unwrap()
            .analysis
            .bpm,
        Some(99.0)
    );
}

#[test]
fn drive_analysis_paths_are_relative_with_slashes() {
    let root = Path::new("/Volumes/KEY");
    assert_eq!(
        relative(root, Path::new("/Volumes/KEY/Music/A/x.mp3")).as_deref(),
        Some("Music/A/x.mp3")
    );
    assert_eq!(relative(root, Path::new("/Volumes/OTHER/x.mp3")), None);
    assert_eq!(relative(root, root), None);
}

/// 5,000 tracks with a 512-number vector each, as a real drive would hold:
/// about 0.6 KB a track (the vectors are most of it).
#[test]
fn drive_analysis_stays_compact() {
    let scalars = crate::matching::DIMS
        .iter()
        .filter(|d| d.kind == crate::matching::Kind::Scalar);
    let entries: Vec<Entry> = (0..5000)
        .map(|n| {
            let mut e = entry(n);
            e.analysis.measures = scalars
                .clone()
                .enumerate()
                .map(|(i, d)| {
                    (
                        d.measure.to_owned(),
                        ((n * 7 + i * 13) % 1000) as f64 / 999.0,
                    )
                })
                .collect();
            e
        })
        .collect();
    let bytes = codec::encode(&entries).unwrap();
    eprintln!("drive analysis: 5,000 tracks in {} bytes", bytes.len());
    assert!(bytes.len() < 3_500_000, "{} bytes", bytes.len());
}

#[test]
fn drive_analysis_of_a_library_track_is_what_next_reads() {
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib
        .add_read_files(vec![("/m/a.mp3".into(), crate::FileFacts::default())])
        .unwrap()[0]
        .unwrap();
    lib.save_measures(id, "signal", &[("melodic", 0.4), ("style:Techno", 0.8)])
        .unwrap();
    lib.save_sound(id, "model-a", &[0.5, -0.5]).unwrap();
    let got = from_library(&lib, &[id, 999], "model-a");
    assert_eq!(got.len(), 1, "an unknown track is left out");
    let a = &got[&id];
    assert!(a.measures.contains(&("melodic".to_owned(), 0.4)));
    assert!(a.measures.contains(&("rating".to_owned(), 0.0)));
    assert_eq!(a.styles, [("techno".to_owned(), 0.8)]);
    assert_eq!(
        a.sound.as_ref().map(|s| s.vector.clone()),
        Some(vec![0.5, -0.5])
    );
    assert!(from_library(&lib, &[id], "model-b")[&id].sound.is_none());
}

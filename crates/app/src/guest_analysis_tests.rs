use std::path::Path;

use super::*;

fn track(path: &str) -> Track {
    Track {
        path: path.into(),
        name: path.into(),
        tags: TrackAnalysis {
            genre: "House".into(),
            bpm: Some(120.0),
            measures: vec![("rating".into(), 3.0)],
            ..TrackAnalysis::default()
        },
    }
}

fn known(paths: &[&str], skipped: bool) -> Decoded {
    Decoded {
        entries: paths
            .iter()
            .map(|p| Entry {
                path: (*p).into(),
                ..Entry::default()
            })
            .collect(),
        skipped: if skipped {
            vec!["sounds v2".into()]
        } else {
            Vec::new()
        },
    }
}

#[test]
fn drive_analysis_does_only_the_tracks_its_file_lacks() {
    let root = Path::new("/Volumes/KEY");
    let tracks = vec![track("/Volumes/KEY/a.mp3"), track("/Volumes/KEY/b.mp3")];
    let left = to_do(root, tracks.clone(), &known(&["a.mp3"], false));
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].path, Path::new("/Volumes/KEY/b.mp3"));
    assert_eq!(
        to_do(root, tracks, &known(&["a.mp3"], true)).len(),
        2,
        "a file of another version is done again"
    );
}

#[test]
fn drive_analysis_keeps_the_tags_and_adds_what_was_found() {
    let a = analysis_of(
        track("/x.mp3").tags,
        (Some(126.0), Some(5)),
        &[("melodic", 0.3)],
        None,
    );
    assert_eq!((a.bpm, a.key), (Some(126.0), Some(5)));
    assert_eq!(a.genre, "House");
    assert_eq!(
        a.measures,
        [("rating".to_owned(), 3.0), ("melodic".to_owned(), 0.3)]
    );
    assert!(a.sound.is_none());
    let tags_only = analysis_of(track("/x.mp3").tags, (None, None), &[], None);
    assert_eq!(
        tags_only.bpm,
        Some(120.0),
        "the tag's tempo when none is found"
    );
    let mut vector = vec![0.0f32; fades_separate::embed::DIMENSIONS];
    vector[0] = 1.0;
    let heard = analysis_of(
        TrackAnalysis::default(),
        (None, None),
        &[],
        Some(("m", vector)),
    );
    assert_eq!(heard.sound.as_ref().map(|s| s.model.as_str()), Some("m"));
    assert!(heard.measures.iter().any(|(n, _)| n == "mood_party"));
    assert!(!heard.styles.is_empty(), "what the model hears");
}

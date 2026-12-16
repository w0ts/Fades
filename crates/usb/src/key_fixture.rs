//! A synthetic key for tests: library tracks with cues, loops, names and colours, written by
//! the export itself ([`crate::job::run`]) with a timing nudge.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use crate::cue_types::{CUE_FADE_IN, is_marker, library_kind};
use crate::export::Options;
use crate::job::{Job, Outcome, Status, run};
use crate::m3u::{PlaylistKey, Playlists};
use crate::pdb::seed;
use crate::track::{CUE_GRID, CUE_LOOP, SourceCue, SourceTrack, device_track_from};

/// The nudge the fixture's exports use.
pub const OFFSET_MS: f64 = -5.0;

fn cue(kind: i32, start_s: f64, hotcue: Option<u8>) -> SourceCue {
    SourceCue {
        kind,
        start_s,
        hotcue,
        ..SourceCue::default()
    }
}

/// Two library tracks in `music` (not real audio: no waveform, no MP3 lead).
pub fn sources(music: &Path) -> Vec<SourceTrack> {
    std::fs::write(music.join("a.flac"), b"not really flac a").expect("a");
    std::fs::write(music.join("b.flac"), b"not really flac b").expect("b");
    let a = SourceTrack {
        path: music.join("a.flac").to_string_lossy().into_owned(),
        title: "Alpha".into(),
        artist: "Art".into(),
        album: "Alb".into(),
        genre: "Techno".into(),
        bpm: Some(127.99),
        grid_anchor_s: Some(0.3),
        duration_s: Some(30.0),
        musical_key: Some(21),
        rating: 204,
        cues: vec![
            cue(CUE_GRID, 0.3, None),
            cue(0, 1.0, Some(0)),
            SourceCue {
                name: "Peak".into(),
                color: Some("#FF8000".into()),
                ..cue(0, 5.0, Some(1))
            },
            SourceCue {
                len_s: 2.0,
                ..cue(CUE_LOOP, 10.0, Some(2))
            },
            cue(0, 15.0, None),
            cue(CUE_FADE_IN, 25.0, Some(4)),
            SourceCue {
                len_s: 1.5,
                name: "Break".into(),
                ..cue(CUE_LOOP, 20.0, None)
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

pub fn list(folders: &[&str], name: &str, tracks: Vec<usize>) -> (PlaylistKey, Vec<usize>) {
    (
        PlaylistKey {
            folders: folders.iter().map(|f| (*f).to_owned()).collect(),
            name: name.into(),
        },
        tracks,
    )
}

/// Exports `tracks` onto the key at `dest` (adding to it with `merge`), as the page does.
pub fn export(tracks: &[SourceTrack], dest: &Path, playlists: Playlists, merge: bool) -> Outcome {
    let job = Job {
        tracks: tracks
            .iter()
            .map(|t| device_track_from(t, OFFSET_MS))
            .collect(),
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
    };
    let out = run(job, &Mutex::new(Status::default()), &AtomicBool::new(false));
    let report = out.report.as_ref().expect("report");
    assert!(report.ok(), "{:?}", report.errors);
    out
}

/// A cue: (start ms, hot cue, length ms, name, colour, type as the library keeps it).
pub type ExpectedCue = (f64, Option<u8>, f64, String, Option<String>, i32);

/// `source`'s cues as the library keeps them, the grid marker and its mirror left out, in
/// time order.
pub fn expected_cues(source: &SourceTrack) -> Vec<ExpectedCue> {
    let mut cues: Vec<_> = source
        .cues
        .iter()
        .filter(|c| c.kind != CUE_GRID)
        .map(|c| {
            (
                c.start_s * 1000.0,
                c.hotcue.filter(|_| !is_marker(c.kind)),
                c.len_s * 1000.0,
                c.name.clone(),
                c.color.clone(),
                library_kind(c.kind, c.len_s * 1000.0),
            )
        })
        .collect();
    cues.sort_by(|a, b| a.0.total_cmp(&b.0));
    cues
}

/// A short silent MP3 (MPEG-1 layer III, 128 kbit/s, 44.1 kHz) whose tags hold `cover`.
pub fn mp3_with_cover(path: &Path, cover: Option<Vec<u8>>) {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::prelude::*;
    use lofty::tag::{Tag, TagType};

    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    std::fs::write(path, frame.repeat(40)).expect("mp3");
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_title("t".into());
    if let Some(cover) = cover {
        tag.push_picture(
            Picture::unchecked(cover)
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Png)
                .build(),
        );
    }
    tag.save_to_path(path, WriteOptions::default())
        .expect("tag");
}

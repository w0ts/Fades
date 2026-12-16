//! One track as it goes onto the key (`DeviceTrack`, `device_track_from`), from the library's row and cues.

use std::path::PathBuf;

use crate::anlz::Cue;
use crate::cue_types::{is_marker, key_name};
use crate::waveform::Waveform;

/// A library cue, in the library's own terms.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceCue {
    /// 0 cue, 1 fade in, 2 fade out, 3 load, 4 grid, 5 loop.
    pub kind: i32,
    pub start_s: f64,
    /// A loop's length in seconds; 0 for a point.
    pub len_s: f64,
    /// 0-based hot cue slot; `None` for a memory cue.
    pub hotcue: Option<u8>,
    pub name: String,
    /// `#RRGGBB`, when the cue has a colour of its own.
    pub color: Option<String>,
}

pub use crate::cue_types::{CUE_GRID, CUE_LOOP};
/// Hot cue slots a player has, A–H.
pub const HOT_CUE_SLOTS: u8 = 8;
/// The name a collection gives a cue nobody named.
pub const UNNAMED_CUE: &str = "n.n.";

/// `#RRGGBB` (the `#` optional) as red, green and blue.
pub fn parse_rgb(text: &str) -> Option<(u8, u8, u8)> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some((byte(0)?, byte(2)?, byte(4)?))
}

/// A cue's name as it goes onto the key: the collection's placeholder for "no name" is none.
pub fn cue_name(name: &str) -> String {
    let name = name.trim();
    if name == UNNAMED_CUE {
        String::new()
    } else {
        name.to_owned()
    }
}

/// A library cue as the players keep it ([`crate::cue_types`]), or `None` for one they cannot
/// hold (a slot past H). Memory cues (no slot) are kept; a loop keeps its end; a fade or a
/// load point goes on as a memory cue named with its type's word when it has no name.
fn device_cue(c: &SourceCue, offset_ms: f64) -> Option<Cue> {
    let hot_cue = match c.hotcue {
        _ if is_marker(c.kind) => 0,
        None => 0,
        Some(slot) if slot < HOT_CUE_SLOTS => u32::from(slot) + 1,
        Some(_) => return None,
    };
    let shift = |s: f64| (s * 1000.0 + offset_ms).trunc() as i64;
    Some(Cue {
        time_ms: shift(c.start_s),
        hot_cue,
        loop_end_ms: (c.kind == CUE_LOOP && c.len_s > 0.0).then(|| shift(c.start_s + c.len_s)),
        rgb: c.color.as_deref().and_then(parse_rgb),
        comment: key_name(c.kind, cue_name(&c.name)),
        kind: c.kind,
    })
}

/// A library track, as much of it as the export reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceTrack {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    /// 0–11 major keys in pitch-class order, 12–23 the minor ones.
    pub musical_key: Option<u8>,
    pub bpm: Option<f64>,
    pub grid_anchor_s: Option<f64>,
    pub duration_s: Option<f64>,
    /// Bits a second.
    pub bitrate: Option<u32>,
    /// 0–255, 51 a star.
    pub rating: u8,
    pub cues: Vec<SourceCue>,
}

/// One track with everything the export needs about it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceTrack {
    /// Where the audio is now.
    pub source: PathBuf,
    /// The path the player sees, e.g. `/Contents/A/B/x.mp3`; set by the export.
    pub device_path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub key: String,
    pub bpm: f64,
    pub duration_s: i64,
    pub bitrate_kbps: i64,
    pub sample_rate: i64,
    pub file_size: i64,
    /// 0–5 stars.
    pub rating: i64,
    pub year: i64,
    pub first_beat_ms: f64,
    pub cues: Vec<Cue>,
    /// The 400-column overview, when known apart from `analysis`.
    pub waveform: Vec<i32>,
    pub analysis: Option<Waveform>,
    /// `/PIONEER/USBANLZ/Pxxx/xxxxxxxx/ANLZ0000.DAT`; set by the export.
    pub analyze_path: String,
}

/// Camelot codes of the 24 keys, majors then minors, by pitch class.
const CAMELOT_MAJOR: [&str; 12] = [
    "8B", "3B", "10B", "5B", "12B", "7B", "2B", "9B", "4B", "11B", "6B", "1B",
];
const CAMELOT_MINOR: [&str; 12] = [
    "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "1A", "8A", "3A", "10A",
];

/// The Camelot code ("8B") of a key value, or "" when unknown.
pub fn camelot(musical_key: Option<u8>) -> &'static str {
    match musical_key {
        Some(k @ 0..=11) => CAMELOT_MAJOR[usize::from(k)],
        Some(k @ 12..=23) => CAMELOT_MINOR[usize::from(k - 12)],
        _ => "",
    }
}

/// 0–5 stars from the 0–255 rating; off-ladder values round down.
pub fn stars(rating: u8) -> i64 {
    (i64::from(rating) / 51).clamp(0, 5)
}

/// How near the grid anchor a cue has to sit to be its mirror, in ms.
pub const GRID_MIRROR_MS: f64 = 1.0;

/// Is `cue` the duplicate of the grid anchor the collection keeps in hot cue slot 1?
pub fn is_grid_mirror(cue: &SourceCue, grid_ms: Option<f64>) -> bool {
    let Some(grid_ms) = grid_ms else {
        return false;
    };
    cue.kind != CUE_GRID
        && cue.hotcue == Some(0)
        && (cue.start_s * 1000.0 - grid_ms).abs() < GRID_MIRROR_MS
}

/// A library track as it goes onto the key: cues and grid shifted by `offset_ms`, the grid
/// marker and its mirror cue left out, and cues in a slot past H dropped. Memory cues,
/// loops with their ends, names and colours go on as they are.
pub fn device_track_from(t: &SourceTrack, offset_ms: f64) -> DeviceTrack {
    let grid_cue_ms = t
        .cues
        .iter()
        .find(|c| c.kind == CUE_GRID)
        .map(|c| c.start_s * 1000.0);
    let anchor_ms = t.grid_anchor_s.map(|s| s * 1000.0).or(grid_cue_ms);
    let mirror_ms = grid_cue_ms.or(anchor_ms);
    let cues = t
        .cues
        .iter()
        .filter(|c| c.kind != CUE_GRID && !is_grid_mirror(c, mirror_ms))
        .filter_map(|c| device_cue(c, offset_ms))
        .collect();
    DeviceTrack {
        source: PathBuf::from(&t.path),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        genre: t.genre.clone(),
        key: camelot(t.musical_key).to_owned(),
        bpm: t.bpm.unwrap_or(0.0),
        duration_s: t.duration_s.unwrap_or(0.0).trunc() as i64,
        bitrate_kbps: i64::from(t.bitrate.unwrap_or(0) / 1000),
        sample_rate: 44_100,
        rating: stars(t.rating),
        first_beat_ms: anchor_ms.unwrap_or(0.0) + offset_ms,
        cues,
        ..DeviceTrack::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(kind: i32, start_s: f64, hotcue: Option<u8>) -> SourceCue {
        SourceCue {
            kind,
            start_s,
            hotcue,
            ..SourceCue::default()
        }
    }

    #[test]
    fn the_grid_and_its_mirror_stay_off_the_key_memory_cues_and_loops_go_on() {
        let t = SourceTrack {
            path: "/m/a.mp3".into(),
            bpm: Some(128.0),
            grid_anchor_s: Some(0.25),
            duration_s: Some(200.7),
            bitrate: Some(320_000),
            rating: 204,
            musical_key: Some(21),
            cues: vec![
                cue(CUE_GRID, 0.25, None),
                cue(0, 0.2504, Some(0)),
                SourceCue {
                    name: "Drop".into(),
                    color: Some("#FF8000".into()),
                    ..cue(0, 10.0, Some(1))
                },
                SourceCue {
                    len_s: 4.0,
                    name: UNNAMED_CUE.into(),
                    ..cue(CUE_LOOP, 20.0, Some(7))
                },
                cue(0, 30.0, None),
                cue(0, 40.0, Some(9)),
                // A loop without a length is a point.
                cue(CUE_LOOP, 50.0, None),
            ],
            ..SourceTrack::default()
        };
        let d = device_track_from(&t, -5.0);
        assert_eq!(
            d.cues
                .iter()
                .map(|c| (c.time_ms, c.hot_cue, c.loop_end_ms))
                .collect::<Vec<_>>(),
            vec![
                (9995, 2, None),
                (19995, 8, Some(23995)),
                (29995, 0, None),
                (49995, 0, None)
            ]
        );
        assert_eq!(
            (d.cues[0].comment.as_str(), d.cues[0].rgb),
            ("Drop", Some((0xFF, 0x80, 0)))
        );
        assert_eq!((d.cues[1].comment.as_str(), d.cues[1].rgb), ("", None));
        assert_eq!(
            (d.first_beat_ms, d.duration_s, d.bitrate_kbps),
            (245.0, 200, 320)
        );
        assert_eq!((d.rating, d.key.as_str()), (4, "8A"));
    }

    #[test]
    fn fades_and_load_points_go_on_as_memory_cues_named_with_their_type() {
        use crate::cue_types::{CUE_FADE_IN, CUE_FADE_OUT, CUE_LOAD};
        let t = SourceTrack {
            cues: vec![
                cue(CUE_FADE_IN, 1.0, Some(2)),
                SourceCue {
                    name: "Start".into(),
                    color: Some("#00FF00".into()),
                    ..cue(CUE_LOAD, 2.0, None)
                },
                // Past the last slot, still on: a memory cue needs none.
                cue(CUE_FADE_OUT, 3.0, Some(12)),
            ],
            ..SourceTrack::default()
        };
        let got: Vec<_> = device_track_from(&t, 0.0)
            .cues
            .into_iter()
            .map(|c| {
                (
                    c.time_ms,
                    c.hot_cue,
                    c.loop_end_ms,
                    c.comment,
                    c.rgb,
                    c.kind,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (1000, 0, None, "Fade in".to_owned(), None, CUE_FADE_IN),
                (
                    2000,
                    0,
                    None,
                    "Start".to_owned(),
                    Some((0, 0xFF, 0)),
                    CUE_LOAD
                ),
                (3000, 0, None, "Fade out".to_owned(), None, CUE_FADE_OUT),
            ]
        );
    }

    #[test]
    fn drops_and_breaks_go_on_as_plain_cues_named_with_their_type() {
        use crate::cue_types::{CUE_BREAK, CUE_DROP};
        let t = SourceTrack {
            cues: vec![
                cue(CUE_DROP, 1.0, Some(3)),
                cue(CUE_BREAK, 2.0, None),
                SourceCue {
                    name: "Big one".into(),
                    ..cue(CUE_DROP, 3.0, Some(0))
                },
            ],
            ..SourceTrack::default()
        };
        let got: Vec<_> = device_track_from(&t, 0.0)
            .cues
            .into_iter()
            .map(|c| (c.time_ms, c.hot_cue, c.loop_end_ms, c.comment))
            .collect();
        assert_eq!(
            got,
            vec![
                (1000, 4, None, "Drop".to_owned()),
                (2000, 0, None, "Break".to_owned()),
                (3000, 1, None, "Big one".to_owned()),
            ]
        );
    }

    #[test]
    fn keys_and_stars() {
        assert_eq!(camelot(Some(0)), "8B");
        assert_eq!(camelot(Some(23)), "10A");
        assert_eq!(camelot(Some(24)), "");
        assert_eq!(camelot(None), "");
        assert_eq!((stars(0), stars(50), stars(51), stars(255)), (0, 0, 1, 5));
    }

    #[test]
    fn colours_and_names() {
        assert_eq!(parse_rgb("#00c4ff"), Some((0, 0xC4, 0xFF)));
        assert_eq!(parse_rgb("FF0000"), Some((0xFF, 0, 0)));
        assert_eq!(parse_rgb("#F00"), None);
        assert_eq!(parse_rgb("#GG0000"), None);
        assert_eq!(parse_rgb("#ÿÿÿ"), None);
        assert_eq!(cue_name(" n.n. "), "");
        assert_eq!(cue_name(" Break "), "Break");
    }
}

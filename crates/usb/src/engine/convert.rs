//! One exported track as the library holds it: its row's facts and its four blobs, worked
//! out from the export's [`DeviceTrack`]. Pure: the sample rate and any waveform read back
//! from the key are handed in.

use super::beat_data::{self, BeatData, steady_grid};
use super::loops::{self, Loop};
use super::overview;
use super::quick_cues::{self, QuickCue, QuickCues};
use super::track_data::{self, TrackData};
use crate::anlz::{Cue, HOTCUE_COLOURS};
use crate::cue_types::CUE_LOAD;
use crate::track::DeviceTrack;
use crate::waveform::{DETAIL_RATE, Waveform};

/// One track's row and blobs.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineTrack {
    /// Relative to the library's folder: `../Contents/A/B/x.mp3`.
    pub path: String,
    pub filename: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<i64>,
    /// Whole seconds.
    pub length: i64,
    pub bpm: f64,
    /// Kilobits a second.
    pub bitrate: Option<i64>,
    pub file_bytes: i64,
    pub key: Option<i32>,
    /// 0–100, 20 a star.
    pub rating: i64,
    pub file_type: String,
    pub track_data: Vec<u8>,
    /// `None`: no waveform is known; one already in the library is kept.
    pub overview: Option<Vec<u8>>,
    pub beat_data: Vec<u8>,
    pub quick_cues: Vec<u8>,
    pub loops: Vec<u8>,
    /// The track's cover: its place among the export's covers; `None` for none.
    pub art: Option<usize>,
}

/// A key-relative device path (`/Contents/x.mp3`) as the library, one folder down, names it.
pub fn library_path(device_path: &str) -> String {
    format!("../{}", device_path.trim_start_matches('/'))
}

/// The library's key code for a Camelot code: 8B is 0, 8A 1, then up the wheel two by two
/// (9B 2, 9A 3, … 7A 23). `None` for no key.
pub fn key_code(camelot: &str) -> Option<i32> {
    let text = camelot.trim();
    let (number, letter) = text.split_at(text.len().checked_sub(1)?);
    let n: i32 = number.parse().ok().filter(|n| (1..=12).contains(n))?;
    let minor = match letter {
        "A" | "a" => 1,
        "B" | "b" => 0,
        _ => return None,
    };
    Some((n - 8).rem_euclid(12) * 2 + minor)
}

/// A cue's colour with full alpha; a cue without one takes the slot's stock colour.
fn argb(cue: &Cue, slot: usize) -> [u8; 4] {
    let (r, g, b) = cue
        .rgb
        .unwrap_or(HOTCUE_COLOURS[slot % HOTCUE_COLOURS.len()]);
    [0xFF, r, g, b]
}

/// Milliseconds on the key's timeline as samples of the audio.
#[derive(Debug, Clone, Copy)]
struct Clock {
    rate: f64,
    /// The nudge the export's cues and grid carry; taken back off here.
    offset_ms: f64,
}

impl Clock {
    fn at(self, ms: f64) -> f64 {
        (ms - self.offset_ms) / 1000.0 * self.rate
    }
}

/// The hot cue slots: each hot cue that is not a loop in its slot.
fn quick_cue_slots(cues: &[Cue], clock: Clock) -> Vec<QuickCue> {
    let mut slots = vec![QuickCue::empty(); quick_cues::SLOTS];
    for c in cues.iter().filter(|c| !c.is_loop()) {
        let Some(slot) = (c.hot_cue as usize).checked_sub(1) else {
            continue;
        };
        if slot < slots.len() && !slots[slot].is_set() {
            slots[slot] = QuickCue {
                label: c.comment.clone(),
                sample: clock.at(c.time_ms as f64).max(0.0),
                argb: argb(c, slot),
            };
        }
    }
    slots
}

/// The loop slots: a hot loop in its own slot, then the other loops in time order in the
/// slots left; loops past the eighth are left out.
fn loop_slots(cues: &[Cue], clock: Clock) -> Vec<Loop> {
    let mut slots = vec![Loop::empty(); loops::SLOTS];
    let mut loops: Vec<&Cue> = cues.iter().filter(|c| c.is_loop()).collect();
    loops.sort_by_key(|c| (c.hot_cue == 0, c.time_ms));
    for c in loops {
        let wanted = (c.hot_cue as usize)
            .checked_sub(1)
            .filter(|&s| s < slots.len() && !slots[s].is_set());
        let Some(slot) = wanted.or_else(|| slots.iter().position(|l| !l.is_set())) else {
            break;
        };
        let end = c.loop_end_ms.unwrap_or(c.time_ms) as f64;
        slots[slot] = Loop {
            label: c.comment.clone(),
            start: clock.at(c.time_ms as f64).max(0.0),
            end: clock.at(end).max(0.0),
            start_set: true,
            end_set: true,
            argb: argb(c, slot),
        };
    }
    slots
}

/// Where the track loads: its load cue, else its first beat, else the start; and whether
/// that point was set by hand.
fn main_cue(t: &DeviceTrack, clock: Clock, grid_start: f64) -> (f64, bool) {
    if let Some(c) = t.cues.iter().find(|c| c.kind == CUE_LOAD) {
        return (clock.at(c.time_ms as f64).max(0.0), true);
    }
    (grid_start.max(0.0), false)
}

/// The track's length in samples: from the detail waveform when there is one (it is
/// measured to the sample's column), else from the whole seconds the row holds.
fn length_in_samples(t: &DeviceTrack, wave: Option<&Waveform>, rate: f64) -> f64 {
    match wave.filter(|w| !w.detail.is_empty()) {
        Some(w) => w.detail.len() as f64 / DETAIL_RATE * rate,
        None => t.duration_s.max(0) as f64 * rate,
    }
}

/// The row and blobs of `t`, whose audio runs at `rate`; `offset_ms` is the nudge the
/// export's times carry, and `wave` the waveform when the export has none in hand.
pub fn engine_track(
    t: &DeviceTrack,
    rate: u32,
    offset_ms: f64,
    wave: Option<&Waveform>,
) -> EngineTrack {
    let rate_f = f64::from(rate.max(1));
    let clock = Clock {
        rate: rate_f,
        offset_ms,
    };
    let wave = t.analysis.as_ref().or(wave);
    let samples = length_in_samples(t, wave, rate_f);
    let grid_start = clock.at(t.first_beat_ms);
    let grid = steady_grid(rate_f, samples, t.bpm, grid_start);
    let (main, adjusted) = main_cue(t, clock, if grid.is_empty() { 0.0 } else { grid_start });
    let key = key_code(&t.key);
    let filename = t
        .device_path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let title = if t.title.is_empty() {
        filename
            .rsplit_once('.')
            .map_or(filename.as_str(), |(stem, _)| stem)
            .to_owned()
    } else {
        t.title.clone()
    };
    let file_type = filename
        .rsplit_once('.')
        .map_or_else(String::new, |(_, ext)| ext.to_lowercase());
    EngineTrack {
        path: library_path(&t.device_path),
        title,
        artist: t.artist.clone(),
        album: t.album.clone(),
        genre: t.genre.clone(),
        year: (t.year > 0).then_some(t.year),
        length: t.duration_s.max(0),
        bpm: t.bpm,
        bitrate: (t.bitrate_kbps > 0).then_some(t.bitrate_kbps),
        file_bytes: t.file_size,
        key,
        rating: t.rating.clamp(0, 5) * 20,
        file_type,
        track_data: track_data::encode(&TrackData {
            sample_rate: rate_f,
            samples: samples.round() as i64,
            key: key.unwrap_or(0),
            loudness: [0.0; 3],
        }),
        overview: wave
            .or(Some(&Waveform {
                preview: t.waveform.clone(),
                ..Waveform::default()
            }))
            .and_then(|w| overview::from_waveform(w, samples))
            .map(|o| overview::encode(&o)),
        beat_data: beat_data::encode(&BeatData {
            sample_rate: rate_f,
            samples,
            is_set: !grid.is_empty(),
            default_grid: grid.clone(),
            adjusted_grid: grid,
        }),
        quick_cues: quick_cues::encode(&QuickCues {
            cues: quick_cue_slots(&t.cues, clock),
            adjusted_main: main,
            main_adjusted: adjusted,
            default_main: main,
        }),
        loops: loops::encode(&loop_slots(&t.cues, clock)),
        art: None,
        filename,
    }
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;

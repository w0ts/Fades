//! The beat grid blob (`beatData`, packed). Big-endian header: sample rate, length in
//! samples (a double), a "grid is set" byte. Then two grids, the analysed one and the one
//! the user adjusted, each a big-endian count and that many markers. A marker is
//! little-endian: its sample position, its beat number, the beats up to the next marker,
//! and a word that is always 0 here.

use super::bytes::{In, Out, pack, unpack};
use crate::Result;

/// One grid marker.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Marker {
    pub sample: f64,
    pub beat: i64,
    /// Beats from this marker to the next; 0 on the last.
    pub beats_to_next: i32,
    pub unknown: i32,
}

/// What the blob holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BeatData {
    pub sample_rate: f64,
    pub samples: f64,
    pub is_set: bool,
    pub default_grid: Vec<Marker>,
    pub adjusted_grid: Vec<Marker>,
}

const MARKER_LEN: usize = 24;

/// The beats before the first one a grid starts on.
pub const LEAD_IN_BEATS: i64 = 4;
const BEATS_PER_BAR: f64 = 4.0;

/// A constant-tempo grid over `samples` at `rate`: a marker `LEAD_IN_BEATS` before the
/// track's first bar (numbered minus that), and one past the end. `first_beat_sample` may
/// start a later bar: the bars are counted back from it, so the grid begins before the
/// track. Empty without a tempo.
pub fn steady_grid(rate: f64, samples: f64, bpm: f64, first_beat_sample: f64) -> Vec<Marker> {
    if bpm <= 0.0 || rate <= 0.0 || !bpm.is_finite() {
        return Vec::new();
    }
    let per_beat = rate * 60.0 / bpm;
    let per_bar = BEATS_PER_BAR * per_beat;
    let first_beat_sample =
        first_beat_sample - (first_beat_sample / per_bar).floor().max(0.0) * per_bar;
    let beats_to_end = ((samples - first_beat_sample) / per_beat).ceil().max(1.0) as i64;
    let first = Marker {
        sample: first_beat_sample - LEAD_IN_BEATS as f64 * per_beat,
        beat: -LEAD_IN_BEATS,
        beats_to_next: i32::try_from(beats_to_end + LEAD_IN_BEATS).unwrap_or(i32::MAX),
        unknown: 0,
    };
    let last = Marker {
        sample: first_beat_sample + beats_to_end as f64 * per_beat,
        beat: beats_to_end,
        beats_to_next: 0,
        unknown: 0,
    };
    vec![first, last]
}

fn put_grid(o: &mut Out, grid: &[Marker]) {
    o.i64_be(grid.len() as i64);
    for m in grid {
        o.f64_le(m.sample);
        o.i64_le(m.beat);
        o.i32_le(m.beats_to_next);
        o.i32_le(m.unknown);
    }
}

fn get_grid(r: &mut In) -> Result<Vec<Marker>> {
    let raw = r.i64_be()?;
    let n = r.count(raw, MARKER_LEN)?;
    (0..n)
        .map(|_| {
            Ok(Marker {
                sample: r.f64_le()?,
                beat: r.i64_le()?,
                beats_to_next: r.i32_le()?,
                unknown: r.i32_le()?,
            })
        })
        .collect()
}

pub fn encode(d: &BeatData) -> Vec<u8> {
    let mut o = Out::default();
    o.f64_be(d.sample_rate);
    o.f64_be(d.samples);
    o.u8(u8::from(d.is_set));
    put_grid(&mut o, &d.default_grid);
    put_grid(&mut o, &d.adjusted_grid);
    pack(&o.0)
}

pub fn decode(blob: &[u8]) -> Result<BeatData> {
    let raw = unpack(blob)?;
    let mut r = In::new(&raw);
    Ok(BeatData {
        sample_rate: r.f64_be()?,
        samples: r.f64_be()?,
        is_set: r.u8()? != 0,
        default_grid: get_grid(&mut r)?,
        adjusted_grid: get_grid(&mut r)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let grid = steady_grid(44_100.0, 44_100.0 * 60.0, 120.0, 1000.0);
        let d = BeatData {
            sample_rate: 44_100.0,
            samples: 44_100.0 * 60.0,
            is_set: true,
            default_grid: grid.clone(),
            adjusted_grid: grid,
        };
        let blob = encode(&d);
        assert_eq!(decode(&blob).expect("decode"), d);
        // 8 + 8 + 1 + two counts of 8 + four markers of 24.
        assert_eq!(&blob[..4], &(17u32 + 16 + 96).to_be_bytes());
    }

    #[test]
    fn a_steady_grid_starts_four_beats_early_and_ends_past_the_last_sample() {
        // 120 BPM at 44.1 kHz: 22,050 samples a beat; a minute from sample 1000.
        let g = steady_grid(44_100.0, 2_646_000.0, 120.0, 1000.0);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].beat, g[0].sample), (-4, 1000.0 - 88_200.0));
        assert_eq!((g[1].beat, g[1].beats_to_next), (120, 0));
        assert!(g[1].sample >= 2_646_000.0);
        assert_eq!(i64::from(g[0].beats_to_next), g[1].beat - g[0].beat);
        assert_eq!(steady_grid(44_100.0, 1.0, 0.0, 0.0), Vec::new());
    }

    #[test]
    fn a_late_first_beat_still_gets_a_grid_from_before_the_track_on_the_same_bars() {
        // 22,050 samples a beat, 88,200 a bar: an anchor 2 bars and 1000 samples in.
        let g = steady_grid(44_100.0, 2_646_000.0, 120.0, 177_400.0);
        assert_eq!(g, steady_grid(44_100.0, 2_646_000.0, 120.0, 1000.0));
        // Right on a bar's length: that bar's first beat is the track's first sample.
        let g = steady_grid(44_100.0, 2_646_000.0, 120.0, 88_200.0);
        assert_eq!((g[0].beat, g[0].sample), (-4, -88_200.0));
        // Before the track: left where it is.
        let g = steady_grid(44_100.0, 2_646_000.0, 120.0, -500.0);
        assert_eq!((g[0].beat, g[0].sample), (-4, -88_700.0));
    }
}

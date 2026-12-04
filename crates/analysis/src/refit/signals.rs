//! Synthetic click tracks for the tests: tempo ramps, steps, a loose
//! drummer and a breakdown, with where their grid lines belong.

use std::sync::OnceLock;

use crate::onset::{Envelopes, envelopes, tests::kicks};
use crate::tempo::GRID_LEAD_S;

/// A track: where its kicks sound, where the grid line of each beat
/// belongs (beat `k` at `lines[k]`), and how long it lasts, s.
pub struct Clicks {
    pub onsets: Vec<f64>,
    pub lines: Vec<f64>,
    pub seconds: f64,
}

impl Clicks {
    pub fn envelopes(&self) -> Envelopes {
        envelopes(&kicks(&self.onsets, self.seconds))
    }

    /// Kicks on the beats (the analysis draws each line a little before
    /// its onset).
    fn of(onsets: Vec<f64>) -> Self {
        let seconds = onsets.last().copied().unwrap_or(0.0) + 1.0;
        let lines = onsets.iter().map(|t| t - GRID_LEAD_S).collect();
        Self {
            onsets,
            lines,
            seconds,
        }
    }
}

/// `beats` kicks whose tempo goes from `from` to `to` BPM in even steps.
pub fn ramp(first: f64, from: f64, to: f64, beats: usize) -> Clicks {
    let mut t = first;
    let mut onsets = Vec::with_capacity(beats);
    for k in 0..beats {
        onsets.push(t);
        let bpm = from + (to - from) * k as f64 / (beats - 1).max(1) as f64;
        t += 60.0 / bpm;
    }
    Clicks::of(onsets)
}

/// One tempo throughout.
pub fn steady(first: f64, bpm: f64, beats: usize) -> Clicks {
    ramp(first, bpm, bpm, beats)
}

/// `a` beats at `bpm_a`, then `b` at `bpm_b`.
pub fn step(first: f64, (bpm_a, a): (f64, usize), (bpm_b, b): (f64, usize)) -> Clicks {
    let mut onsets: Vec<f64> = (0..a).map(|k| first + k as f64 * 60.0 / bpm_a).collect();
    let from = first + a as f64 * 60.0 / bpm_a;
    onsets.extend((0..b).map(|k| from + k as f64 * 60.0 / bpm_b));
    Clicks::of(onsets)
}

/// Each kick played up to `±spread_s` off its beat, evenly at random
/// (fixed seed); the lines stay on the beats.
pub fn loose(clicks: &Clicks, spread_s: f64) -> Clicks {
    let mut seed = 7u32;
    let onsets = clicks
        .onsets
        .iter()
        .map(|t| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let unit = f64::from(seed >> 8) / f64::from(1u32 << 24);
            t + (2.0 * unit - 1.0) * spread_s
        })
        .collect();
    Clicks {
        onsets,
        lines: clicks.lines.clone(),
        seconds: clicks.seconds,
    }
}

/// The kicks of beats `from..to` taken out; their lines stay.
pub fn breakdown(clicks: &Clicks, from: usize, to: usize) -> Clicks {
    let onsets = clicks
        .onsets
        .iter()
        .enumerate()
        .filter(|(k, _)| !(from..to).contains(k))
        .map(|(_, &t)| t)
        .collect();
    Clicks {
        onsets,
        lines: clicks.lines.clone(),
        seconds: clicks.seconds,
    }
}

/// A test track and its envelopes, made once for all the tests.
pub struct Fixture {
    pub clicks: Clicks,
    pub env: Envelopes,
}

fn made(cell: &'static OnceLock<Fixture>, make: fn() -> Clicks) -> &'static Fixture {
    cell.get_or_init(|| {
        let clicks = make();
        let env = clicks.envelopes();
        Fixture { clicks, env }
    })
}

/// 256 beats at 128 BPM.
pub fn constant() -> &'static Fixture {
    static CELL: OnceLock<Fixture> = OnceLock::new();
    made(&CELL, || steady(0.3, 128.0, 256))
}

/// 256 beats from 120 to 126 BPM.
pub fn ramping() -> &'static Fixture {
    static CELL: OnceLock<Fixture> = OnceLock::new();
    made(&CELL, || ramp(0.3, 120.0, 126.0, 256))
}

/// 32 bars at 124 BPM, then from bar 33 on 32 bars at 128.
pub fn stepping() -> &'static Fixture {
    static CELL: OnceLock<Fixture> = OnceLock::new();
    made(&CELL, || step(0.3, (124.0, 128), (128.0, 128)))
}

/// 256 beats at 128 BPM played up to ±8 ms off.
pub fn drummer() -> &'static Fixture {
    static CELL: OnceLock<Fixture> = OnceLock::new();
    made(&CELL, || loose(&steady(0.3, 128.0, 256), 0.008))
}

/// 256 beats at 126 BPM, bars 33 to 48 without a kick.
pub fn breaking() -> &'static Fixture {
    static CELL: OnceLock<Fixture> = OnceLock::new();
    made(&CELL, || breakdown(&steady(0.2, 126.0, 256), 128, 192))
}

/// The tempo step of [`stepping`] with soft kicks on the beats and loud
/// open hats between them (bright noise bursts): a track whose strongest
/// onsets are off the beat.
pub fn off_beat_hats() -> &'static Fixture {
    static CELL: OnceLock<Fixture> = OnceLock::new();
    CELL.get_or_init(|| {
        let clicks = step(0.3, (124.0, 128), (128.0, 128));
        let mut signal: Vec<f32> = kicks(&clicks.onsets, clicks.seconds)
            .into_iter()
            .map(|v| 0.1 * v)
            .collect();
        let rate = f64::from(crate::signal::ANALYSIS_RATE);
        let mut seed = 11u32;
        for pair in clicks.onsets.windows(2) {
            let start = (f64::midpoint(pair[0], pair[1]) * rate).round() as usize;
            let mut last = 0.0f32;
            for i in 0..(0.08 * rate) as usize {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (f64::from(seed >> 8) / f64::from(1u32 << 24) - 0.5) as f32;
                let decay = (-(i as f64) / rate * 30.0).exp() as f32;
                if let Some(v) = signal.get_mut(start + i) {
                    // A first difference: the burst is bright, no bass.
                    *v += 8.0 * decay * (noise - last);
                }
                last = noise;
            }
        }
        let env = envelopes(&signal);
        Fixture { clicks, env }
    })
}

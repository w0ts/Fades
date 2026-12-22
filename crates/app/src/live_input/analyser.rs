//! What the screen makes of a live input's samples: levels with their
//! ballistics, a spectrum in bands on a log scale with peaks that hold and
//! fall, and the start of a scope trace that stands still. No drawing here.
//!
//! Time runs with the samples (frames received / sample rate), so the
//! ballistics are the same at any frame rate and the tests need no clock.

use fades_analysis::stft::Stft;

/// The meters' scale, as on the mixer: −48 dB to 0 dB.
pub const METER_FLOOR_DB: f32 = -48.0;
/// A sample at or above this is clipping.
pub const CLIP: f32 = 0.999;
/// How long the clip light stays on after the last clipped sample.
pub const CLIP_HOLD_S: f32 = 1.5;
/// How fast a meter's peak falls.
pub const PEAK_FALL_DB_S: f32 = 24.0;
/// The RMS meter's time constant.
pub const RMS_S: f32 = 0.3;
/// Points of the spectrum's FFT (Hann window).
pub const FFT_LEN: usize = 4096;
/// Mono samples kept for the spectrum and the scope: about 5 s at 48 kHz,
/// so a scope locked to a bar (`scope::BEATS`) works from about 90 BPM.
pub const HISTORY: usize = 1 << 18;
/// The spectrum's bars, 20 Hz to 20 kHz.
pub const BANDS: usize = 64;
pub const LOW_HZ: f32 = 20.0;
pub const HIGH_HZ: f32 = 20_000.0;
/// The spectrum's scale: this to 0 dB (a full-scale sine reads 0 dB).
pub const SPECTRUM_FLOOR_DB: f32 = -84.0;
/// How fast the spectrum's bars fall.
pub const BAR_FALL_DB_S: f32 = 60.0;
/// How long a band's peak holds before it falls, and how fast it falls.
pub const HOLD_S: f32 = 1.0;
pub const HOLD_FALL_DB_S: f32 = 15.0;
/// How far back the scope looks for its trigger: one period of 20 Hz.
pub const TRIGGER_S: f32 = 0.05;
/// Below this the input counts as silent.
pub const SILENT_DB: f32 = -45.0;

pub fn to_db(level: f32) -> f32 {
    20.0 * level.max(1e-9).log10()
}

pub fn gain_of_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Where `level` (linear) sits on the meter, 0 at −48 dB, 1 at 0 dB: the
/// mixer meters' mapping.
pub fn meter_fraction(level: f32) -> f32 {
    ((to_db(level) - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

/// Where `db` sits on the spectrum's scale, 0 at its floor, 1 at 0 dB.
pub fn spectrum_fraction(db: f32) -> f32 {
    ((db - SPECTRUM_FLOOR_DB) / -SPECTRUM_FLOOR_DB).clamp(0.0, 1.0)
}

/// Where `hz` sits across the spectrum, 0 at 20 Hz, 1 at 20 kHz.
pub fn frequency_fraction(hz: f32) -> f32 {
    ((hz / LOW_HZ).ln() / (HIGH_HZ / LOW_HZ).ln()).clamp(0.0, 1.0)
}

/// The lower edge of band `band` (`BANDS` is the top edge, 20 kHz).
pub fn band_edge_hz(band: usize) -> f32 {
    LOW_HZ * (HIGH_HZ / LOW_HZ).powf(band as f32 / BANDS as f32)
}

/// A value shown in dB that falls at `rate` dB/s and jumps up to anything
/// louder.
pub fn fall(shown_db: f32, new_db: f32, rate: f32, dt: f32) -> f32 {
    new_db.max(shown_db - rate * dt)
}

/// A peak that holds for `HOLD_S`, then falls at `HOLD_FALL_DB_S`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hold {
    pub db: f32,
    age: f32,
}

impl Default for Hold {
    fn default() -> Self {
        Self {
            db: SPECTRUM_FLOOR_DB,
            age: 0.0,
        }
    }
}

impl Hold {
    pub fn step(&mut self, db: f32, dt: f32) {
        if db >= self.db {
            self.db = db;
            self.age = 0.0;
            return;
        }
        self.age += dt;
        if self.age > HOLD_S {
            let falling = (self.age - HOLD_S).min(dt);
            self.db = (self.db - HOLD_FALL_DB_S * falling).max(db);
        }
    }
}

/// What the level meter shows: linear values per side.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shown {
    pub peak: [f32; 2],
    pub rms: [f32; 2],
    pub clip: bool,
}

impl Shown {
    pub fn silent(&self) -> bool {
        to_db(self.rms[0].max(self.rms[1])) < SILENT_DB
            && to_db(self.peak[0].max(self.peak[1])) < SILENT_DB
    }
}

/// The level meter's state, fed sample by sample and read once a frame.
#[derive(Debug, Clone)]
pub struct Levels {
    rms_coeff: f32,
    mean_square: [f32; 2],
    peak: [f32; 2],
    since_clip: f32,
    shown: Shown,
}

impl Levels {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            rms_coeff: 1.0 - (-1.0 / (RMS_S * sample_rate.max(1) as f32)).exp(),
            mean_square: [0.0; 2],
            peak: [0.0; 2],
            since_clip: f32::INFINITY,
            shown: Shown::default(),
        }
    }

    pub fn feed(&mut self, frame: [f32; 2]) {
        for (side, x) in frame.into_iter().enumerate() {
            let a = x.abs();
            self.peak[side] = self.peak[side].max(a);
            self.mean_square[side] += (x * x - self.mean_square[side]) * self.rms_coeff;
            if a >= CLIP {
                self.since_clip = 0.0;
            }
        }
    }

    /// The meter `dt` seconds after the last read.
    pub fn read(&mut self, dt: f32) -> Shown {
        self.since_clip += dt;
        for side in 0..2 {
            let db = fall(
                to_db(self.shown.peak[side]),
                to_db(self.peak[side]),
                PEAK_FALL_DB_S,
                dt,
            );
            self.shown.peak[side] = gain_of_db(db);
            self.shown.rms[side] = self.mean_square[side].sqrt();
        }
        self.peak = [0.0; 2];
        self.shown.clip = self.since_clip <= CLIP_HOLD_S;
        self.shown
    }
}

/// The last `HISTORY` mono samples, in a ring.
#[derive(Debug, Clone)]
pub struct History {
    samples: Vec<f32>,
    write: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            samples: vec![0.0; HISTORY],
            write: 0,
        }
    }
}

impl History {
    pub fn push(&mut self, x: f32) {
        self.samples[self.write] = x;
        self.write = (self.write + 1) % HISTORY;
    }

    /// The newest `out.len()` samples, oldest first.
    pub fn latest(&self, out: &mut [f32]) {
        let n = out.len().min(HISTORY);
        let start = (self.write + HISTORY - n) % HISTORY;
        let first = (HISTORY - start).min(n);
        out[..first].copy_from_slice(&self.samples[start..start + first]);
        out[first..n].copy_from_slice(&self.samples[..n - first]);
    }
}

/// Where a scope `window` samples wide starts in `samples` (the newest
/// last): on the latest rising zero crossing that leaves a whole window
/// after it, so a steady tone stands still. A crossing counts only once the
/// signal went clearly below zero before it (noise around zero does not
/// trigger). Without one, the newest window.
pub fn scope_start(samples: &[f32], window: usize) -> usize {
    let latest = samples.len().saturating_sub(window);
    let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak < 1e-4 {
        return latest;
    }
    let armed_below = -0.05 * peak;
    for i in (1..=latest).rev() {
        if samples[i - 1] < 0.0 && samples[i] >= 0.0 {
            let armed = samples[..i]
                .iter()
                .rev()
                .take_while(|&&x| x < 0.0)
                .any(|&x| x <= armed_below);
            if armed {
                return i;
            }
        }
    }
    latest
}

/// The bins band `band` takes the loudest of; for a band narrower than a
/// bin, the place between two bins its centre falls at.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Bins {
    Range(usize, usize),
    Between(f32),
}

fn band_bins(sample_rate: u32, band: usize) -> Bins {
    let per_bin = sample_rate as f32 / FFT_LEN as f32;
    let top = FFT_LEN / 2;
    let (lo, hi) = (band_edge_hz(band), band_edge_hz(band + 1));
    let first = (lo / per_bin).ceil() as usize;
    let last = ((hi / per_bin).ceil() as usize).min(top + 1);
    if first < last {
        Bins::Range(first.min(top), last)
    } else {
        Bins::Between(((lo * hi).sqrt() / per_bin).min(top as f32))
    }
}

/// The spectrum's bars and their held peaks, in dB.
#[derive(Debug)]
pub struct Spectrum {
    stft: Stft,
    frame: Vec<f32>,
    bins: [Bins; BANDS],
    pub bars: [f32; BANDS],
    pub holds: [Hold; BANDS],
}

impl Spectrum {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            stft: Stft::hann(FFT_LEN),
            frame: vec![0.0; FFT_LEN],
            bins: std::array::from_fn(|b| band_bins(sample_rate, b)),
            bars: [SPECTRUM_FLOOR_DB; BANDS],
            holds: [Hold::default(); BANDS],
        }
    }

    /// The newest `FFT_LEN` samples of `history`, `dt` seconds after the
    /// last update.
    pub fn update(&mut self, history: &History, dt: f32) {
        history.latest(&mut self.frame);
        let spectrum = self.stft.spectrum(&self.frame);
        // A full-scale sine peaks at FFT_LEN / 4 through the Hann window.
        let scale = 4.0 / FFT_LEN as f32;
        let magnitude = |k: usize| spectrum.get(k).map_or(0.0, |c| c.norm()) * scale;
        for (b, bins) in self.bins.iter().enumerate() {
            let level = match *bins {
                Bins::Range(first, last) => (first..last).map(magnitude).fold(0.0, f32::max),
                Bins::Between(at) => {
                    let k = at.floor() as usize;
                    let t = at - k as f32;
                    magnitude(k) * (1.0 - t) + magnitude(k + 1) * t
                }
            };
            let db = to_db(level).max(SPECTRUM_FLOOR_DB);
            self.bars[b] = fall(self.bars[b], db, BAR_FALL_DB_S, dt);
            self.holds[b].step(self.bars[b], dt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// The band `hz` falls in.
    fn band_of_hz(hz: f32) -> Option<usize> {
        if !(LOW_HZ..HIGH_HZ).contains(&hz) {
            return None;
        }
        Some(((frequency_fraction(hz) * BANDS as f32) as usize).min(BANDS - 1))
    }

    fn sine(hz: f32, amplitude: f32, n: usize, phase: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32 + phase).sin() * amplitude
            })
            .collect()
    }

    #[test]
    fn the_meter_maps_minus_48_to_0_db_like_the_mixer() {
        assert!((meter_fraction(1.0) - 1.0).abs() < 1e-6);
        assert!((meter_fraction(2.0) - 1.0).abs() < 1e-6, "clamped");
        assert!((meter_fraction(0.5) - (48.0 - 6.0206) / 48.0).abs() < 1e-3);
        assert!(meter_fraction(gain_of_db(-48.0)).abs() < 1e-4);
        assert_eq!(meter_fraction(0.0), 0.0);
        assert!((to_db(gain_of_db(-12.0)) + 12.0).abs() < 1e-4);
    }

    #[test]
    fn bands_run_from_20_hz_to_20_khz_on_a_log_scale() {
        assert!((band_edge_hz(0) - 20.0).abs() < 1e-3);
        assert!((band_edge_hz(BANDS) - 20_000.0).abs() < 0.5);
        assert!((frequency_fraction(632.5) - 0.5).abs() < 1e-3, "the middle");
        assert_eq!(band_of_hz(20.0), Some(0));
        assert_eq!(band_of_hz(19_999.0), Some(BANDS - 1));
        assert_eq!(band_of_hz(10.0), None);
        for b in 0..BANDS {
            let centre = (band_edge_hz(b) * band_edge_hz(b + 1)).sqrt();
            assert_eq!(band_of_hz(centre), Some(b));
        }
    }

    #[test]
    fn a_sine_lands_in_its_band_at_its_level() {
        for (hz, amplitude) in [(1_000.0, 1.0), (60.0, 0.5), (8_000.0, 0.25)] {
            let mut history = History::default();
            for x in sine(hz, amplitude, FFT_LEN, 0.3) {
                history.push(x);
            }
            let mut spectrum = Spectrum::new(RATE);
            spectrum.update(&history, 0.0);
            let band = band_of_hz(hz).unwrap();
            let loudest = (0..BANDS)
                .max_by(|&a, &b| spectrum.bars[a].total_cmp(&spectrum.bars[b]))
                .unwrap();
            assert!(
                loudest.abs_diff(band) <= 1,
                "{hz} Hz in band {loudest}, not {band}"
            );
            let level = spectrum.bars[band].max(spectrum.bars[loudest]);
            assert!(
                (level - to_db(amplitude)).abs() < 1.6,
                "{hz} Hz reads {level} dB"
            );
            // Far from the tone the window leaves the bands near the floor.
            for b in (0..BANDS).filter(|b| b.abs_diff(band) > 12) {
                assert!(
                    spectrum.bars[b] < level - 40.0,
                    "{hz} Hz leaks into band {b}"
                );
            }
        }
    }

    #[test]
    fn a_held_peak_waits_then_falls_and_bars_fall_at_their_rate() {
        let mut hold = Hold::default();
        hold.step(-10.0, 0.016);
        assert_eq!(hold.db, -10.0);
        hold.step(-60.0, 0.5);
        assert_eq!(hold.db, -10.0, "holds");
        hold.step(-60.0, 0.5);
        assert_eq!(hold.db, -10.0, "still within the hold time");
        hold.step(-60.0, 1.0);
        assert!(
            (hold.db - (-10.0 - HOLD_FALL_DB_S)).abs() < 1e-4,
            "{}",
            hold.db
        );
        hold.step(-60.0, 10.0);
        assert_eq!(hold.db, -60.0, "never under what is played");
        hold.step(-3.0, 0.016);
        assert_eq!(hold.db, -3.0, "jumps to a louder peak");
        assert!((fall(-10.0, -80.0, BAR_FALL_DB_S, 0.1) - (-16.0)).abs() < 1e-4);
        assert_eq!(fall(-10.0, -5.0, BAR_FALL_DB_S, 0.1), -5.0);
    }

    #[test]
    fn the_scope_starts_on_a_rising_zero_crossing_and_stands_still() {
        let window =
            super::super::scope::free_window(super::super::scope::DEFAULT_LENGTH, f64::from(RATE));
        let search = (RATE as f32 * TRIGGER_S) as usize;
        let mut firsts = Vec::new();
        for phase in [0.0, 1.0, 2.5, 4.0] {
            let samples = sine(220.0, 0.8, window + search, phase);
            let start = scope_start(&samples, window);
            assert!(start + window <= samples.len());
            assert!(samples[start - 1] < 0.0 && samples[start] >= 0.0);
            firsts.push(samples[start..start + 40].to_vec());
        }
        // Whatever the phase the block arrived with, the trace starts the
        // same way.
        for f in &firsts[1..] {
            for (a, b) in f.iter().zip(&firsts[0]) {
                assert!((a - b).abs() < 0.03, "{a} {b}");
            }
        }
    }

    #[test]
    fn the_scope_ignores_noise_around_zero_and_silence() {
        let silence = vec![0.0f32; 400];
        assert_eq!(scope_start(&silence, 100), 300);
        // A tone (period 100 samples) with a tiny dip below zero on its way
        // up, after its last whole crossing: the dip is not armed.
        let window = 150;
        let mut samples = sine(480.0, 0.5, 400, 0.1);
        samples[230] = -0.001;
        let start = scope_start(&samples, window);
        assert!(samples[start - 1] < 0.0 && samples[start] >= 0.0);
        assert_ne!(start, 231);
        assert!(start.abs_diff(199) <= 1, "{start}");
    }

    #[test]
    fn levels_show_peak_and_rms_and_hold_the_clip_light() {
        let mut levels = Levels::new(RATE);
        for x in sine(1_000.0, 0.5, 2 * RATE as usize, 0.0) {
            levels.feed([x, x * 0.5]);
        }
        let shown = levels.read(1.0);
        assert!((shown.peak[0] - 0.5).abs() < 1e-3);
        assert!(
            (shown.rms[0] - 0.5 / 2f32.sqrt()).abs() < 0.01,
            "{}",
            shown.rms[0]
        );
        assert!((shown.rms[1] - 0.25 / 2f32.sqrt()).abs() < 0.01);
        assert!(!shown.clip && !shown.silent());
        // Silence: the peak falls at its rate.
        let shown = levels.read(0.5);
        let fallen = to_db(shown.peak[0]);
        assert!(
            (fallen - (to_db(0.5) - PEAK_FALL_DB_S * 0.5)).abs() < 0.01,
            "{fallen}"
        );
        levels.feed([1.0, 0.0]);
        assert!(levels.read(0.016).clip);
        assert!(levels.read(1.0).clip, "held");
        assert!(!levels.read(1.0).clip, "then off");
    }

    #[test]
    fn the_history_hands_the_newest_samples_oldest_first() {
        let mut history = History::default();
        for i in 0..(HISTORY + 10) {
            history.push(i as f32);
        }
        let mut out = [0.0; 5];
        history.latest(&mut out);
        assert_eq!(
            out,
            [5.0, 6.0, 7.0, 8.0, 9.0].map(|x: f32| x + HISTORY as f32)
        );
    }
}

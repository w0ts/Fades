//! A track's spectrogram for its waveforms: per column of `hop` frames,
//! the level of [`BANDS`] log-spaced bands from [`LOW_HZ`] to [`HIGH_HZ`],
//! as a byte (0: at or below [`FLOOR_DB`], 255: full scale), and coarser
//! copies of it (each [`MIP`] columns of the one below into one, their
//! loudest) for views zoomed out.
//!
//! Each column is the spectrum of [`FFT_LEN`] frames (Hann window) centred
//! on the column's middle, of the middle of left and right. A band takes
//! the power of the FFT bins it overlaps, each in proportion to the
//! overlap, so a band narrower than a bin (the lowest ones) takes its
//! share. The levels lean [`SLOPE_DB`] per octave up around 1 kHz, so
//! music, whose highs are quieter, reads evenly from bass to treble.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::stft::Stft;

pub const BANDS: usize = 64;
pub const LOW_HZ: f32 = 30.0;
pub const HIGH_HZ: f32 = 16_000.0;
pub const FFT_LEN: usize = 2048;
/// A band this far below full scale (dB) or quieter is silent (level 0).
pub const FLOOR_DB: f32 = -72.0;
/// dB per octave added above 1 kHz (taken away below).
pub const SLOPE_DB: f32 = 3.0;
const PIVOT_HZ: f32 = 1_000.0;
/// Columns of a level that make one of the next, coarser level.
pub const MIP: usize = 4;
/// No coarser level is built over a level this short.
const LEAST_COLUMNS: usize = 16;
/// Columns worked out between two looks at the stop flag.
const CHECK_EVERY: usize = 256;

/// The level of each band of a column, bass first.
pub type Column = [u8; BANDS];

/// The band edges (Hz), `BANDS + 1` of them, evenly spaced on a log scale.
pub fn band_edges() -> [f32; BANDS + 1] {
    let ratio = HIGH_HZ / LOW_HZ;
    std::array::from_fn(|i| LOW_HZ * ratio.powf(i as f32 / BANDS as f32))
}

/// The band `hz` falls in; `None` outside the bands.
pub fn band_of(hz: f32) -> Option<usize> {
    band_edges()
        .windows(2)
        .position(|w| hz >= w[0] && hz < w[1])
}

/// A power (1: a full-scale sine) as a level: 0 at or below the floor.
pub fn level(power: f32) -> u8 {
    if power.is_nan() || power <= 0.0 {
        return 0;
    }
    let db = 10.0 * power.log10();
    (((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Which FFT bins each band takes, and how much of each.
#[derive(Debug, Clone, PartialEq)]
struct BandMap {
    weights: Vec<Vec<(usize, f32)>>,
}

impl BandMap {
    fn new(rate: u32, len: usize) -> Self {
        let df = rate as f32 / len as f32;
        let last_bin = len / 2;
        let edges = band_edges();
        // A full-scale sine at a bin's centre gives that bin a power of 1:
        // the Hann window's sum is len / 2, a sine's peak half of it.
        let norm = (4.0 / len as f32).powi(2);
        let weights = (0..BANDS)
            .map(|b| {
                let (lo, hi) = (edges[b], edges[b + 1]);
                let centre = (lo * hi).sqrt();
                let tilt = 10f32.powf(SLOPE_DB * (centre / PIVOT_HZ).log2() / 10.0);
                let first = (lo / df - 0.5).floor().max(0.0) as usize;
                let last = ((hi / df + 0.5).ceil() as usize).min(last_bin);
                (first..=last)
                    .filter_map(|k| {
                        let from = (k as f32 - 0.5) * df;
                        let to = (k as f32 + 0.5) * df;
                        let overlap = (to.min(hi) - from.max(lo)) / df;
                        (overlap > 0.0).then_some((k, overlap * norm * tilt))
                    })
                    .collect()
            })
            .collect();
        Self { weights }
    }

    fn levels(&self, spectrum: &[realfft::num_complex::Complex<f32>]) -> Column {
        std::array::from_fn(|b| {
            let power: f32 = self.weights[b]
                .iter()
                .map(|&(k, w)| w * spectrum[k].norm_sqr())
                .sum();
            level(power)
        })
    }
}

/// The mono window of `out.len()` frames of `stereo` (interleaved) from
/// frame `start`, silent outside the track.
fn mono_window(stereo: &[f32], start: isize, out: &mut [f32]) {
    let frames = (stereo.len() / 2) as isize;
    for (i, x) in out.iter_mut().enumerate() {
        let f = start + i as isize;
        *x = if (0..frames).contains(&f) {
            let f = f as usize;
            stereo[2 * f].midpoint(stereo[2 * f + 1])
        } else {
            0.0
        };
    }
}

/// Fills `out`, the columns from `first` on; `false` when `stop` was set.
fn fill(
    (stereo, hop): (&[f32], usize),
    first: usize,
    out: &mut [Column],
    map: &BandMap,
    stop: &AtomicBool,
) -> bool {
    let mut stft = Stft::hann(FFT_LEN);
    let mut window = vec![0.0f32; FFT_LEN];
    for (i, column) in out.iter_mut().enumerate() {
        if i % CHECK_EVERY == 0 && stop.load(Ordering::Relaxed) {
            return false;
        }
        let centre = (first + i) * hop + hop / 2;
        mono_window(
            stereo,
            centre as isize - (FFT_LEN / 2) as isize,
            &mut window,
        );
        *column = map.levels(stft.spectrum(&window));
    }
    true
}

/// One column for each `MIP` of `columns`: each band's loudest.
pub fn coarser(columns: &[Column]) -> Vec<Column> {
    columns
        .chunks(MIP)
        .map(|group| std::array::from_fn(|b| group.iter().map(|c| c[b]).max().unwrap_or(0)))
        .collect()
}

/// A track's spectrogram at every level, finest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spectrogram {
    levels: Vec<Vec<Column>>,
    /// The seconds of a finest column.
    column_s: f64,
}

impl Spectrogram {
    /// The spectrogram of `stereo` (interleaved, at `rate`), a column every
    /// `hop` frames, worked out on `threads` threads; `None` when `stop` is
    /// set before it is done.
    pub fn compute(
        stereo: &[f32],
        rate: u32,
        hop: usize,
        threads: usize,
        stop: &AtomicBool,
    ) -> Option<Self> {
        let hop = hop.max(1);
        let columns = (stereo.len() / 2).div_ceil(hop);
        let mut finest = vec![[0u8; BANDS]; columns];
        let map = BandMap::new(rate.max(1), FFT_LEN);
        let per = columns.div_ceil(threads.max(1)).max(1);
        let done = std::thread::scope(|scope| {
            let jobs: Vec<_> = finest
                .chunks_mut(per)
                .enumerate()
                .map(|(i, chunk)| {
                    let map = &map;
                    scope.spawn(move || fill((stereo, hop), i * per, chunk, map, stop))
                })
                .collect();
            jobs.into_iter().fold(true, |all, job| {
                let done = job.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
                all && done
            })
        });
        done.then(|| Self::from_columns(finest, hop as f64 / f64::from(rate.max(1))))
    }

    /// The spectrogram whose finest columns, `column_s` seconds each, are
    /// `finest`; the coarser levels are built from them.
    pub fn from_columns(finest: Vec<Column>, column_s: f64) -> Self {
        let mut levels = vec![finest];
        while let Some(last) = levels.last().filter(|l| l.len() > LEAST_COLUMNS) {
            let next = coarser(last);
            levels.push(next);
        }
        Self { levels, column_s }
    }

    /// The seconds of a finest column.
    pub fn column_s(&self) -> f64 {
        self.column_s
    }

    /// The levels, finest first.
    pub fn levels(&self) -> &[Vec<Column>] {
        &self.levels
    }

    /// The bytes its levels take.
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(|l| l.len() * BANDS).sum()
    }

    /// Each band's loudest between the two times, from the coarsest level
    /// whose columns are no longer than that; the column there when it is
    /// shorter than a column. `None` outside the track.
    pub fn bands(&self, from_s: f64, to_s: f64) -> Option<Column> {
        let span = to_s - from_s;
        if self.column_s <= 0.0 || span.is_nan() || to_s <= 0.0 {
            return None;
        }
        let mut level = 0;
        let mut column_s = self.column_s;
        while level + 1 < self.levels.len() && column_s * MIP as f64 <= span {
            level += 1;
            column_s *= MIP as f64;
        }
        let columns = &self.levels[level];
        let start = (from_s.max(0.0) / column_s) as usize;
        if start >= columns.len() {
            return None;
        }
        let end = ((to_s / column_s).ceil() as usize).clamp(start + 1, columns.len());
        Some(columns[start..end].iter().fold([0u8; BANDS], |acc, c| {
            std::array::from_fn(|b| acc[b].max(c[b]))
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    const RATE: u32 = 44_100;
    const HOP: usize = 256;

    fn stereo(mono: impl Iterator<Item = f32>) -> Vec<f32> {
        mono.flat_map(|s| [s, s]).collect()
    }

    fn tone(hz: f32, seconds: f32, amp: f32) -> Vec<f32> {
        let n = (RATE as f32 * seconds) as usize;
        stereo((0..n).map(|i| amp * (TAU * hz * i as f32 / RATE as f32).sin()))
    }

    fn compute(samples: &[f32], threads: usize) -> Spectrogram {
        Spectrogram::compute(samples, RATE, HOP, threads, &AtomicBool::new(false)).unwrap()
    }

    fn loudest(column: &Column) -> usize {
        (0..BANDS).max_by_key(|&b| column[b]).unwrap()
    }

    #[test]
    fn the_bands_rise_on_a_log_scale_from_low_to_high() {
        let edges = band_edges();
        assert!((edges[0] - LOW_HZ).abs() < 1e-3);
        assert!((edges[BANDS] - HIGH_HZ).abs() < 0.5);
        let ratios: Vec<f32> = edges.windows(2).map(|w| w[1] / w[0]).collect();
        assert!(ratios.iter().all(|r| (r - ratios[0]).abs() < 1e-3));
        assert_eq!(band_of(LOW_HZ), Some(0));
        assert_eq!(band_of(20.0), None);
        assert_eq!(band_of(20_000.0), None);
    }

    #[test]
    fn a_sine_lands_in_its_band() {
        for hz in [120.0, 440.0, 1_000.0, 3_000.0, 9_000.0] {
            let s = compute(&tone(hz, 1.0, 0.5), 1);
            let column = &s.levels()[0][s.levels()[0].len() / 2];
            let band = band_of(hz).unwrap();
            let top = loudest(column);
            assert!(top.abs_diff(band) <= 1, "{hz} Hz: band {top}, not {band}");
            assert!(column[band] > 180, "{hz} Hz: {}", column[band]);
            // Far from the tone, nothing.
            let far = if band > BANDS / 2 { 0 } else { BANDS - 1 };
            assert!(column[far] < 40, "{hz} Hz: band {far} at {}", column[far]);
        }
    }

    #[test]
    fn silence_is_the_floor() {
        let s = compute(&vec![0.0; 2 * RATE as usize], 2);
        assert!(s.levels().iter().flatten().flatten().all(|&l| l == 0));
        assert_eq!(level(0.0), 0);
        assert_eq!(level(10f32.powf(FLOOR_DB / 10.0) * 0.5), 0);
        assert_eq!(level(1.0), 255);
    }

    #[test]
    fn a_kick_shows_in_the_low_bands_only_where_it_is() {
        // Silence, then at 1 s a falling 90 to 45 Hz thump, gone in 0.15 s.
        let n = 2 * RATE as usize;
        let at = RATE as usize;
        let mut phase = 0.0f32;
        let kick = stereo((0..n).map(|i| {
            if i < at {
                return 0.0;
            }
            let t = (i - at) as f32 / RATE as f32;
            phase += TAU * (45.0 + 45.0 * (-t * 30.0).exp()) / RATE as f32;
            0.9 * phase.sin() * (-t * 20.0).exp()
        }));
        let s = compute(&kick, 2);
        let columns = &s.levels()[0];
        let column_at = |t: f64| &columns[(t / s.column_s()) as usize];
        let hit = column_at(1.03);
        let low = band_of(60.0).unwrap();
        assert!(hit[low] > 140, "{:?}", &hit[..12]);
        assert!(hit[band_of(5_000.0).unwrap()] < 30, "{hit:?}");
        assert!(column_at(0.5).iter().all(|&l| l == 0), "before it");
        assert!(column_at(1.9)[low] < hit[low] / 2, "after it");
    }

    #[test]
    fn the_output_is_the_same_on_any_number_of_threads() {
        let mut noise = 1u32;
        let samples = stereo((0..RATE as usize).map(|i| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (noise >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            n * 0.3 + 0.4 * (TAU * 200.0 * i as f32 / RATE as f32).sin()
        }));
        let one = compute(&samples, 1);
        assert_eq!(one, compute(&samples, 3));
        assert_eq!(one, compute(&samples, 1), "the same again");
        assert_eq!(one.levels()[0].len(), (RATE as usize).div_ceil(HOP));
    }

    #[test]
    fn a_stop_gives_nothing() {
        let samples = tone(440.0, 1.0, 0.5);
        assert!(Spectrogram::compute(&samples, RATE, HOP, 2, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn coarser_levels_keep_each_band_s_loudest() {
        let finest: Vec<Column> = (0..80u8)
            .map(|i| std::array::from_fn(|b| if b == 3 { i } else { 0 }))
            .collect();
        let s = Spectrogram::from_columns(finest, 0.01);
        let lengths: Vec<usize> = s.levels().iter().map(Vec::len).collect();
        assert_eq!(lengths, [80, 20, 5]);
        assert_eq!(s.levels()[1][0][3], 3);
        assert_eq!(s.levels()[2][4][3], 79);
        assert_eq!(s.bytes(), 105 * BANDS);
        // A span of 4 columns reads the second level; a short one, its column.
        assert_eq!(s.bands(0.0, 0.04).unwrap()[3], 3);
        assert_eq!(s.bands(0.105, 0.106).unwrap()[3], 10);
        assert_eq!(s.bands(0.0, 1.0).unwrap()[3], 79);
        assert!(s.bands(0.9, 1.0).is_none(), "past the end");
        assert!(s.bands(-0.2, -0.1).is_none(), "before the start");
    }

    /// The cost on a 6-minute stereo track at 44.1 kHz, in release:
    /// `cargo test -p fades-analysis --release --lib spectrogram::tests::cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, run on purpose"]
    fn cost_of_a_six_minute_track() {
        let seconds = 360.0;
        let n = (RATE as f32 * seconds) as usize;
        let mut noise = 7u32;
        let samples = stereo((0..n).map(|i| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (noise >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let t = i as f32 / RATE as f32;
            0.2 * n * (t * 8.0).fract() + 0.5 * (TAU * 55.0 * t).sin() * (1.0 - (t * 2.0).fract())
        }));
        for threads in [1, 2, 4] {
            let start = std::time::Instant::now();
            let s = compute(&samples, threads);
            println!(
                "{threads} thread(s): {:.3} s, {} columns, {} levels, {:.2} MB",
                start.elapsed().as_secs_f64(),
                s.levels()[0].len(),
                s.levels().len(),
                s.bytes() as f64 / 1e6
            );
        }
    }
}

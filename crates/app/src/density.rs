use std::f32::consts::TAU;

use eframe::egui::{Color32, ColorImage};
use fades_decode::Track;

use crate::waveform::{FRAMES_PER_BIN, WavePalette, spectral_color, vivid};

pub const ROWS: usize = 32;

#[derive(Debug, Clone)]
struct Splitter {
    f: [f32; 3],
    band: [f32; 3],
    low: [f32; 3],
    env: [f32; 3],
    attack: [f32; 3],
    release: [f32; 3],
}

const CUTOFF: [f32; 3] = [150.0, 671.0, 3000.0];
const ATTACK: [f32; 3] = [0.01, 0.005, 0.0025];
const RELEASE: [f32; 3] = [0.1, 0.035, 0.025];
const SCALE: [f32; 3] = [0.6, 1.0, 1.2];
const DAMPING: f32 = 2.0;

impl Splitter {
    fn new(rate: f32) -> Self {
        let coeff = |t: f32| (-1.0 / (rate * t)).exp();
        Self {
            f: CUTOFF.map(|hz| (TAU * hz / rate).min(1.0)),
            band: [0.0; 3],
            low: [0.0; 3],
            env: [0.0; 3],
            attack: ATTACK.map(coeff),
            release: RELEASE.map(coeff),
        }
    }

    fn split(&mut self, x: f32) -> [f32; 3] {
        let mut high = [0.0; 3];
        for i in 0..3 {
            high[i] = x - DAMPING * self.band[i] - self.low[i];
            self.band[i] += self.f[i] * high[i];
            self.low[i] += self.f[i] * self.band[i];
        }
        let signals = [self.low[0], self.band[1], high[2]];
        for i in 0..3 {
            let s = signals[i].abs();
            let c = if self.env[i] < s {
                self.attack[i]
            } else {
                self.release[i]
            };
            self.env[i] = self.env[i] * c + (1.0 - c) * s;
        }
        std::array::from_fn(|i| self.env[i] * SCALE[i])
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Cell {
    hits: u16,
    bands: [u8; 3],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Density {
    bins: Vec<[Cell; ROWS]>,
    bin_s: f64,
    /// Bins dropped from the front (a live recording's oldest): the first
    /// kept bin's number.
    origin: usize,
}

fn row_of(v: f32) -> usize {
    ((f32::midpoint(v.clamp(-1.0, 1.0), 1.0) * (ROWS - 1) as f32).round() as usize).min(ROWS - 1)
}

/// One bin of a density being worked out, frame by frame: each frame's
/// level (after `gain`) and its bands go to the rows it crosses from the
/// one before.
#[derive(Debug, Clone)]
pub(crate) struct Grow {
    splitter: Splitter,
    gain: f32,
    previous: usize,
    sums: [[f32; 3]; ROWS],
    hits: [u32; ROWS],
}

impl Grow {
    pub(crate) fn new(rate: f32, gain: f32) -> Self {
        Self {
            splitter: Splitter::new(rate),
            gain,
            previous: row_of(0.0),
            sums: [[0.0; 3]; ROWS],
            hits: [0; ROWS],
        }
    }

    pub(crate) fn frame(&mut self, l: f32, r: f32) {
        let v = l.midpoint(r) * self.gain;
        let levels = self.splitter.split(v);
        let row = row_of(v);
        for y in row.min(self.previous)..=row.max(self.previous) {
            self.hits[y] += 1;
            for (s, l) in self.sums[y].iter_mut().zip(levels) {
                *s += l;
            }
        }
        self.previous = row;
    }

    /// The bin so far, finished; the next one starts empty.
    pub(crate) fn finish(&mut self) -> [Cell; ROWS] {
        let bin = std::array::from_fn(|y| {
            let n = self.hits[y];
            Cell {
                hits: n.min(u32::from(u16::MAX)) as u16,
                bands: if n == 0 {
                    [0; 3]
                } else {
                    self.sums[y].map(|s| ((s / n as f32).clamp(0.0, 1.0) * 255.0) as u8)
                },
            }
        });
        self.sums = [[0.0; 3]; ROWS];
        self.hits = [0; ROWS];
        bin
    }
}

impl Density {
    pub fn compute(track: &Track) -> Self {
        let samples = track.samples();
        let peak = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[l, r]| l.midpoint(r).abs())
            .fold(0.0f32, f32::max);
        let gain = if peak > 1e-6 { 0.95 / peak } else { 1.0 };
        let mut grow = Grow::new(track.sample_rate() as f32, gain);
        let mut bins = Vec::with_capacity(track.frames() / FRAMES_PER_BIN + 1);
        for chunk in samples.chunks(FRAMES_PER_BIN * 2) {
            for &[l, r] in chunk.as_chunks::<2>().0 {
                grow.frame(l, r);
            }
            bins.push(grow.finish());
        }
        Self {
            bins,
            bin_s: FRAMES_PER_BIN as f64 / f64::from(track.sample_rate()),
            origin: 0,
        }
    }

    /// An empty density whose bins come later, one by one (`push`), room
    /// made for `capacity` of them; a bin lasts `bin_s`.
    pub(crate) fn growing(bin_s: f64, capacity: usize) -> Self {
        Self {
            bins: Vec::with_capacity(capacity),
            bin_s,
            origin: 0,
        }
    }

    /// The empty density with its first bin to come numbered `origin` (a
    /// recording that starts later than another it goes with).
    pub(crate) fn starting_at(self, origin: usize) -> Self {
        Self { origin, ..self }
    }

    pub(crate) fn push(&mut self, bin: [Cell; ROWS]) {
        self.bins.push(bin);
    }

    /// The oldest `count` bins dropped: the rest keep their times.
    pub(crate) fn drop_front(&mut self, count: usize) {
        let count = count.min(self.bins.len());
        self.bins.drain(..count);
        self.origin += count;
    }

    /// The kept bins from the bin at `from_s` to the one at `to_s` (as
    /// counted from the first bin ever, dropped ones included).
    fn kept(&self, from_s: f64, to_s: f64) -> std::ops::Range<usize> {
        let len = self.bins.len();
        let start = ((from_s.max(0.0) / self.bin_s) as usize)
            .saturating_sub(self.origin)
            .min(len);
        let end = ((to_s / self.bin_s).ceil() as usize)
            .saturating_sub(self.origin)
            .clamp(start, len);
        start..end
    }

    pub fn image(
        &self,
        (from_s, to_s): (f64, f64),
        width: usize,
        colors: [Color32; 3],
        direct: bool,
    ) -> ColorImage {
        let per_px = (to_s - from_s) / width as f64;
        self.render(
            width,
            per_px,
            |x| from_s + x as f64 * per_px,
            colors,
            direct,
        )
    }

    /// As [`Self::image`], for the pixel columns of a grid: column `x`
    /// covers the seconds `(first + x) * step` to the next. Whatever the
    /// window, a column covers the same stretch of the track, so a track
    /// that scrolls moves its columns by whole pixels instead of cutting
    /// them afresh each frame.
    pub fn image_on_grid(
        &self,
        (first, step): (i64, f64),
        width: usize,
        colors: [Color32; 3],
        direct: bool,
    ) -> ColorImage {
        self.render(
            width,
            step,
            |x| (first + x as i64) as f64 * step,
            colors,
            direct,
        )
    }

    fn render(
        &self,
        width: usize,
        per_px: f64,
        start_of: impl Fn(usize) -> f64,
        colors: [Color32; 3],
        direct: bool,
    ) -> ColorImage {
        let mut pixels = vec![Color32::TRANSPARENT; width * ROWS];
        if self.bins.is_empty() || width == 0 || self.bin_s <= 0.0 {
            return ColorImage::new([width.max(1), ROWS], pixels);
        }
        for x in 0..width {
            let t0 = start_of(x);
            let t1 = t0 + per_px;
            if t1 <= 0.0 {
                continue;
            }
            let std::ops::Range { start, end } = self.kept(t0, t1);
            if start >= end {
                continue;
            }
            let mut column = [None; ROWS];
            for (y, cell) in column.iter_mut().enumerate() {
                let mut n = 0u32;
                let mut sum = [0.0f32; 3];
                for bin in &self.bins[start..end] {
                    let cell = bin[y];
                    n += u32::from(cell.hits);
                    for (s, b) in sum.iter_mut().zip(cell.bands) {
                        *s += f32::from(b) * f32::from(cell.hits);
                    }
                }
                if n == 0 {
                    continue;
                }
                let bands = sum.map(|s| s / (n as f32 * 255.0));
                *cell = Some((band_colour(bands, colors, direct), n));
            }
            let densest = column.iter().flatten().map(|&(_, n)| n).max().unwrap_or(0);
            for (y, cell) in column.iter().enumerate() {
                let Some((colour, n)) = *cell else { continue };
                let [r, g, b, _] = colour.to_array();
                pixels[(ROWS - 1 - y) * width + x] =
                    Color32::from_rgba_unmultiplied(r, g, b, opacity(n, densest));
            }
        }
        ColorImage::new([width, ROWS], pixels)
    }
}

impl Density {
    pub fn mean_bands(&self, from_s: f64, to_s: f64) -> [f32; 3] {
        if self.bins.is_empty() || self.bin_s <= 0.0 || to_s <= 0.0 {
            return [0.0; 3];
        }
        let std::ops::Range { start, end } = self.kept(from_s, to_s);
        let mut n = 0u32;
        let mut sum = [0.0f32; 3];
        for cell in self.bins[start..end].iter().flatten() {
            n += u32::from(cell.hits);
            for (s, b) in sum.iter_mut().zip(cell.bands) {
                *s += f32::from(b) * f32::from(cell.hits);
            }
        }
        if n == 0 {
            return [0.0; 3];
        }
        sum.map(|s| s / (n as f32 * 255.0))
    }
}

pub fn band_colour(bands: [f32; 3], colors: [Color32; 3], direct: bool) -> Color32 {
    if direct {
        let top = bands.iter().copied().fold(1e-6f32, f32::max);
        let [r, g, b] = bands.map(|v| (v / top * 255.0) as u8);
        Color32::from_rgb(r, g, b)
    } else {
        vivid(spectral_color(colors, bands))
    }
}

/// The faintest a row the wave passes through is drawn.
const LEAST_OPACITY: f32 = 0.25;

/// A row's opacity from how often the wave passes through it (`hits`),
/// against the column's densest row: the densest is opaque, so every column
/// is bright whatever the track's level; the wave's height shows the level.
fn opacity(hits: u32, densest: u32) -> u8 {
    if hits == 0 || densest == 0 {
        return 0;
    }
    let share = (hits as f32 / densest as f32).sqrt();
    ((LEAST_OPACITY + (1.0 - LEAST_OPACITY) * share).min(1.0) * 255.0) as u8
}

pub fn is_direct(palette: WavePalette) -> bool {
    palette == WavePalette::Spectrum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, seconds: f32) -> Track {
        let n = (rate as f32 * seconds) as usize;
        let samples = (0..n)
            .flat_map(|i| {
                let s = (TAU * hz * i as f32 / rate as f32).sin() * 0.8;
                [s, s]
            })
            .collect();
        Track::from_stereo(rate, samples)
    }

    /// The bins as worked out before the loop moved into `Grow`, written
    /// out: the two must agree bit for bit.
    #[test]
    fn the_bins_are_as_before_bit_for_bit() {
        let rate = 44_100;
        let samples: Vec<f32> = (0..30_000)
            .flat_map(|i| {
                let t = i as f32 / rate as f32;
                [
                    0.7 * (TAU * 90.0 * t).sin(),
                    0.3 * (TAU * 5_000.0 * t).sin(),
                ]
            })
            .collect();
        let track = Track::from_stereo(rate, samples.clone());
        let peak = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[l, r]| l.midpoint(r).abs())
            .fold(0.0f32, f32::max);
        let gain = 0.95 / peak;
        let mut splitter = Splitter::new(rate as f32);
        let mut previous = row_of(0.0);
        let mut old = Vec::new();
        for chunk in samples.chunks(FRAMES_PER_BIN * 2) {
            let mut sums = [[0.0f32; 3]; ROWS];
            let mut hits = [0u32; ROWS];
            for &[l, r] in chunk.as_chunks::<2>().0 {
                let v = l.midpoint(r) * gain;
                let levels = splitter.split(v);
                let row = row_of(v);
                for y in row.min(previous)..=row.max(previous) {
                    hits[y] += 1;
                    for (s, l) in sums[y].iter_mut().zip(levels) {
                        *s += l;
                    }
                }
                previous = row;
            }
            old.push(std::array::from_fn::<_, ROWS, _>(|y| {
                let n = hits[y];
                Cell {
                    hits: n.min(u32::from(u16::MAX)) as u16,
                    bands: if n == 0 {
                        [0; 3]
                    } else {
                        sums[y].map(|s| ((s / n as f32).clamp(0.0, 1.0) * 255.0) as u8)
                    },
                }
            }));
        }
        assert_eq!(Density::compute(&track).bins, old);
    }

    #[test]
    fn splitter_puts_tones_in_their_band() {
        for (hz, band) in [(60.0, 0), (670.0, 1), (8000.0, 2)] {
            let mut s = Splitter::new(44_100.0);
            let mut levels = [0.0; 3];
            for i in 0..44_100 {
                levels = s.split((TAU * hz * i as f32 / 44_100.0).sin());
            }
            let top = (0..3)
                .max_by(|&a, &b| levels[a].total_cmp(&levels[b]))
                .unwrap();
            assert_eq!(top, band, "{hz} Hz: {levels:?}");
        }
    }

    #[test]
    fn a_sine_fills_rows_densest_at_its_peaks() {
        let d = Density::compute(&tone(60.0, 44_100, 1.0));
        let image = d.image((0.2, 0.8), 10, [Color32::RED; 3], true);
        let alpha = |y: usize| image.pixels[y * 10 + 5].a();
        assert_eq!(alpha(0), 0, "nothing above the peak");
        assert!(
            alpha(1) > alpha(ROWS / 2),
            "{} vs {}",
            alpha(1),
            alpha(ROWS / 2)
        );
        assert!(alpha(ROWS / 2) > 0, "it crosses the middle");
        let p = image.pixels[10 + 5];
        assert!(p.r() > p.g() && p.r() > p.b(), "{p:?}");
    }

    #[test]
    fn the_densest_row_is_opaque_and_a_rare_one_still_shows() {
        assert_eq!(opacity(40, 40), 255);
        let rare = opacity(1, 400);
        assert!(
            rare >= (LEAST_OPACITY * 255.0) as u8 && rare < 128,
            "{rare}"
        );
        assert_eq!(opacity(0, 40), 0);
        assert!(opacity(10, 40) < opacity(30, 40));
    }

    #[test]
    fn outside_the_track_is_transparent() {
        let d = Density::compute(&tone(440.0, 44_100, 0.5));
        let image = d.image((-2.0, -1.0), 4, [Color32::WHITE; 3], false);
        assert!(image.pixels.iter().all(|p| p.a() == 0));
    }
}

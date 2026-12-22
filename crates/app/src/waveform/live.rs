//! A waveform recorded as it plays (an Overbridge box's sound, and its
//! stems on a box that has them): the same [`Peaks`] a track and its stems
//! have, their bins worked out the same way frame by frame, growing as the
//! sound comes; the last [`KEEP_S`] seconds are kept, the room for them
//! made once.

use super::{BandSplit, FRAMES_PER_BIN, Peaks, glow};
use crate::density::{self, Density};
use fades_engine::STEMS;

/// The seconds a recording keeps.
pub const KEEP_S: f64 = 300.0;
/// Dropped at once from the front when the recording is full.
const DROP_S: f64 = 30.0;

/// One bin's sums as its frames come: the outline, the bands' sums and
/// peaks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct BinSum {
    lo: f32,
    hi: f32,
    energy: [f32; 3],
    peak: [f32; 3],
    frames: usize,
}

impl BinSum {
    /// One frame: `s` the middle of left and right, `split` its bands.
    pub(super) fn add(&mut self, s: f32, split: [f32; 3]) {
        self.lo = self.lo.min(s);
        self.hi = self.hi.max(s);
        for b in 0..3 {
            self.energy[b] += split[b];
            self.peak[b] = self.peak[b].max(split[b]);
        }
        self.frames += 1;
    }

    /// The bin: its outline, its bands' means and peaks; the next starts
    /// empty.
    pub(super) fn finish(&mut self) -> ((f32, f32), [f32; 3], [f32; 3]) {
        let n = self.frames.max(1) as f32;
        let bin = ((self.lo, self.hi), self.energy.map(|e| e / n), self.peak);
        *self = Self::default();
        bin
    }
}

/// What works a recording's bins out frame by frame: the bands, the
/// density and the bin's sums.
#[derive(Debug, Clone)]
struct Builder {
    split: BandSplit,
    density: density::Grow,
    sum: BinSum,
}

impl Builder {
    fn new(rate: u32) -> Self {
        Self {
            split: BandSplit::new(rate),
            // The sound as it is: a track's density is brought up to its
            // own peak, which a recording does not know yet.
            density: density::Grow::new(rate as f32, 1.0),
            sum: BinSum::default(),
        }
    }

    /// One frame (numbers only).
    fn frame(&mut self, l: f32, r: f32) {
        let s = l.midpoint(r);
        self.sum.add(s, self.split.split(s));
        self.density.frame(l, r);
    }

    /// The bin so far, added to `peaks`; the next starts empty.
    fn close(&mut self, peaks: &mut Peaks) {
        let (outline, mean, peak) = self.sum.finish();
        peaks.bins.push(outline);
        peaks.bands.push(mean);
        peaks.band_max.push(peak);
        peaks.glow = peaks.glow.louder(outline.1.max(-outline.0));
        peaks.density.push(self.density.finish());
    }
}

/// Empty peaks with room for `room` bins of `bin_s`, the first to come
/// numbered `origin`.
fn empty(bin_s: f64, room: usize, origin: usize) -> Peaks {
    let density = Density::growing(bin_s, room).starting_at(origin);
    Peaks {
        bins: Vec::with_capacity(room),
        bands: Vec::with_capacity(room),
        band_max: Vec::with_capacity(room),
        bin_s,
        glow: glow::Reference::default(),
        density,
        origin,
    }
}

/// Drops `peaks`' bins before bin number `origin`: the rest keep their
/// times.
fn drop_before(peaks: &mut Peaks, origin: usize) {
    let n = origin.saturating_sub(peaks.origin).min(peaks.bins.len());
    peaks.bins.drain(..n);
    peaks.bands.drain(..n);
    peaks.band_max.drain(..n);
    peaks.density.drop_front(n);
    peaks.origin += n;
}

/// The stems' recordings (an Overbridge deck's track groups), in step with
/// its sound's.
#[derive(Debug, Clone)]
struct Stems {
    peaks: [Peaks; STEMS],
    built: [Builder; STEMS],
}

#[derive(Debug, Clone)]
pub struct LivePeaks {
    peaks: Peaks,
    built: Builder,
    rate: u32,
    /// Bins kept at most, and dropped at once past it.
    keep: usize,
    drop: usize,
    stems: Option<Box<Stems>>,
}

impl LivePeaks {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1);
        let bin_s = FRAMES_PER_BIN as f64 / f64::from(rate);
        let keep = (KEEP_S / bin_s).ceil() as usize;
        let drop = ((DROP_S / bin_s).ceil() as usize).max(1);
        Self {
            peaks: empty(bin_s, keep + 1, 0),
            built: Builder::new(rate),
            rate,
            keep,
            drop,
            stems: None,
        }
    }

    /// Records the stems too from now on (`on`), each as a track's stem
    /// waveform, in step with the sound: their room is made at once. Off,
    /// their recordings are dropped.
    pub fn record_stems(&mut self, on: bool) {
        if !on {
            self.stems = None;
            return;
        }
        if self.stems.is_some() {
            return;
        }
        // They start with the sound's next bin; before it they are silent.
        let origin = self.peaks.origin + self.peaks.bins.len();
        let room = self.keep + 1;
        self.stems = Some(Box::new(Stems {
            peaks: std::array::from_fn(|_| empty(self.peaks.bin_s, room, origin)),
            built: std::array::from_fn(|_| Builder::new(self.rate)),
        }));
    }

    /// Stereo frames, oldest first. A sample that is not a number counts
    /// as silence.
    pub fn feed(&mut self, stereo: &[f32]) {
        self.feed_with_stems(stereo, [&[]; STEMS]);
    }

    /// Stereo frames of the sound and, frame for frame, of its stems
    /// (when they are recorded), oldest first. A stem shorter than the
    /// sound is silent past its end. A sample that is not a number counts
    /// as silence.
    pub fn feed_with_stems(&mut self, stereo: &[f32], stems: [&[f32]; STEMS]) {
        let stems = stems.map(|s| s.as_chunks::<2>().0);
        for (k, &[l, r]) in stereo.as_chunks::<2>().0.iter().enumerate() {
            self.built.frame(finite(l), finite(r));
            if let Some(recorded) = &mut self.stems {
                for (built, stem) in recorded.built.iter_mut().zip(stems) {
                    let [l, r] = stem.get(k).copied().unwrap_or_default();
                    built.frame(finite(l), finite(r));
                }
            }
            if self.built.sum.frames == FRAMES_PER_BIN {
                self.close_bin();
            }
        }
    }

    /// Closes the bin of the sound and of each stem together; when full,
    /// all drop their oldest bins together.
    fn close_bin(&mut self) {
        if self.peaks.bins.len() >= self.keep {
            let origin = self.peaks.origin + self.drop;
            drop_before(&mut self.peaks, origin);
            if let Some(stems) = &mut self.stems {
                for peaks in &mut stems.peaks {
                    drop_before(peaks, origin);
                }
            }
        }
        self.built.close(&mut self.peaks);
        if let Some(stems) = &mut self.stems {
            for (built, peaks) in stems.built.iter_mut().zip(&mut stems.peaks) {
                built.close(peaks);
            }
        }
    }

    /// What is recorded, its times counted from the start of the recording.
    pub fn peaks(&self) -> &Peaks {
        &self.peaks
    }

    /// Each stem's recording, its times as the sound's, while stems are
    /// recorded.
    pub fn stems(&self) -> Option<&[Peaks; STEMS]> {
        self.stems.as_deref().map(|s| &s.peaks)
    }

    /// Where the recording ends (seconds from its start): the newest
    /// finished bin's end.
    pub fn end_s(&self) -> f64 {
        (self.peaks.origin + self.peaks.bins.len()) as f64 * self.peaks.bin_s
    }

    /// Where the sound received so far ends (seconds from the start of the
    /// recording), the frames of the bin still filling included: the
    /// newest sound the engine has mixed.
    pub fn received_s(&self) -> f64 {
        self.end_s() + self.built.sum.frames as f64 / f64::from(self.rate)
    }

    /// Bins kept now.
    #[cfg(test)]
    fn kept(&self) -> usize {
        self.peaks.bins.len()
    }
}

fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_decode::Track;
    use std::f32::consts::TAU;

    fn tone(rate: u32, seconds: f32) -> Vec<f32> {
        let frames = (rate as f32 * seconds) as usize;
        (0..frames)
            .flat_map(|i| {
                let t = i as f32 / rate as f32;
                let s = 0.6 * (TAU * 80.0 * t).sin() + 0.2 * (TAU * 4_000.0 * t).sin();
                [s, s * 0.5]
            })
            .collect()
    }

    /// Fed in pieces of any size, a recording holds what a track of the
    /// same sound holds, bit for bit, apart from the density's level
    /// (a track's is brought up to its own peak).
    #[test]
    fn a_recording_holds_the_peaks_a_track_of_the_same_sound_has() {
        let rate = 48_000;
        let samples = tone(rate, 1.0);
        let whole = (samples.len() / 2 / FRAMES_PER_BIN) * FRAMES_PER_BIN * 2;
        let track = Peaks::compute(&Track::from_stereo(rate, samples[..whole].to_vec()));
        let mut live = LivePeaks::new(rate);
        for piece in samples.chunks(2 * 333) {
            live.feed(piece);
        }
        let p = live.peaks();
        assert_eq!(p.bins.len(), track.bins.len());
        assert_eq!(p.bins, track.bins);
        assert_eq!(p.bands, track.bands);
        assert_eq!(p.band_max, track.band_max);
        assert_eq!(p.bin_s.to_bits(), track.bin_s.to_bits());
        assert!((live.end_s() - whole as f64 / 2.0 / f64::from(rate)).abs() < 1e-9);
        let mean = p.density.mean_bands(0.2, 0.4);
        assert!(mean.iter().any(|&b| b > 0.0), "{mean:?}");
    }

    /// A track's outline as worked out before its loop moved into
    /// `BinSum`, written out: the two must agree bit for bit.
    #[test]
    fn a_track_s_outline_is_as_before_bit_for_bit() {
        let rate = 44_100;
        let samples = tone(rate, 0.7);
        let track = Peaks::compute(&Track::from_stereo(rate, samples.clone()));
        let mut split = BandSplit::new(rate);
        let (mut bins, mut bands, mut band_max) = (Vec::new(), Vec::new(), Vec::new());
        for chunk in samples.chunks(FRAMES_PER_BIN * 2) {
            let (mut lo, mut hi) = (0.0f32, 0.0f32);
            let mut energy = [0.0f32; 3];
            let mut peak = [0.0f32; 3];
            let frames = chunk.as_chunks::<2>().0;
            for &[l, r] in frames {
                let s = l.midpoint(r);
                lo = lo.min(s);
                hi = hi.max(s);
                let b = split.split(s);
                for k in 0..3 {
                    energy[k] += b[k];
                    peak[k] = peak[k].max(b[k]);
                }
            }
            let n = frames.len().max(1) as f32;
            bins.push((lo, hi));
            bands.push(energy.map(|e| e / n));
            band_max.push(peak);
        }
        let bits = |v: &[[f32; 3]]| v.iter().map(|b| b.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(track.bins, bins);
        assert_eq!(bits(&track.bands), bits(&bands));
        assert_eq!(bits(&track.band_max), bits(&band_max));
    }

    #[test]
    fn it_keeps_the_last_minutes_in_the_room_made_at_the_start() {
        let rate = 8_000;
        let mut live = LivePeaks::new(rate);
        let room = live.peaks.bins.capacity();
        let second = vec![0.25f32; 2 * rate as usize];
        for _ in 0..(KEEP_S as usize + 45) {
            live.feed(&second);
        }
        assert!(live.kept() <= live.keep, "{}", live.kept());
        assert_eq!(live.peaks.bins.capacity(), room, "no new room");
        let end = live.end_s();
        assert!((end - (KEEP_S + 45.0)).abs() < 0.1, "{end}");
        // The times stay where they were: the newest second is there, the
        // first is gone.
        assert!(live.peaks().amplitude(end - 1.0, end) > 0.2);
        assert_eq!(live.peaks().amplitude(0.0, 1.0), 0.0);
        let mean = live.peaks().density.mean_bands(end - 1.0, end);
        assert!(mean.iter().all(|b| b.is_finite()));
    }

    /// The stems recorded with the sound hold what a track's stems of the
    /// same sounds hold (each stem's `Peaks::compute`, as a track's stem
    /// waveforms are made), bit for bit apart from the density's level,
    /// fed in pieces whose stems' share of a read may end early.
    #[test]
    fn recorded_stems_hold_the_peaks_a_track_s_stems_have() {
        let rate = 48_000;
        let mix = tone(rate, 0.8);
        let whole = (mix.len() / 2 / FRAMES_PER_BIN) * FRAMES_PER_BIN * 2;
        let stems: [Vec<f32>; STEMS] = std::array::from_fn(|k| {
            mix.iter()
                .enumerate()
                .map(|(i, x)| x * (0.2 + 0.2 * k as f32) * (1.0 + (i % (k + 2)) as f32 * 0.01))
                .collect()
        });
        let mut live = LivePeaks::new(rate);
        live.record_stems(true);
        let piece = 2 * 333;
        for at in (0..mix.len()).step_by(piece) {
            let to = (at + piece).min(mix.len());
            live.feed_with_stems(&mix[at..to], std::array::from_fn(|k| &stems[k][at..to]));
        }
        let recorded = live.stems().expect("stems recorded");
        for (k, stem) in stems.iter().enumerate() {
            let track = Peaks::compute(&Track::from_stereo(rate, stem[..whole].to_vec()));
            let p = &recorded[k];
            assert_eq!(p.bins, track.bins, "stem {k}");
            assert_eq!(p.bands, track.bands, "stem {k}");
            assert_eq!(p.band_max, track.band_max, "stem {k}");
            assert_eq!(p.bin_s.to_bits(), track.bin_s.to_bits());
        }
        // A read whose stems came short: silent past their end.
        let mut short = LivePeaks::new(rate);
        short.record_stems(true);
        short.feed_with_stems(&mix[..2 * FRAMES_PER_BIN], [&mix[..FRAMES_PER_BIN]; STEMS]);
        let first = short.stems().unwrap()[0].bins[0];
        let half = Peaks::compute(&Track::from_stereo(rate, mix[..FRAMES_PER_BIN].to_vec()));
        assert_eq!(first, half.bins[0]);
    }

    #[test]
    fn the_sound_and_its_stems_are_trimmed_in_step_in_their_room() {
        let rate = 8_000;
        let mut live = LivePeaks::new(rate);
        let second = vec![0.25f32; 2 * rate as usize];
        live.feed(&second[..2 * 1_000]);
        // The stems come later than the sound: silent before.
        live.record_stems(true);
        let rooms = live.stems().unwrap().each_ref().map(|p| p.bins.capacity());
        for _ in 0..(KEEP_S as usize + 45) {
            live.feed_with_stems(&second, [&second; STEMS]);
        }
        let main = live.peaks();
        for (k, p) in live.stems().unwrap().iter().enumerate() {
            assert_eq!(p.origin, main.origin, "stem {k}");
            assert_eq!(p.bins.len(), main.bins.len(), "stem {k}");
            assert_eq!(p.density.mean_bands(0.0, 1.0), [0.0; 3]);
            assert_eq!(p.bins.capacity(), rooms[k], "no new room");
        }
        let end = live.end_s();
        let stem = &live.stems().unwrap()[0];
        assert!((stem.amplitude(end - 1.0, end) - main.amplitude(end - 1.0, end)).abs() < 1e-6);
        assert_eq!(stem.amplitude(0.0, 1.0), 0.0, "dropped");
        live.record_stems(false);
        assert!(live.stems().is_none());
    }

    #[test]
    fn stems_started_late_are_silent_before_and_in_step_after() {
        let rate = 8_000;
        let mut live = LivePeaks::new(rate);
        let tone = vec![0.5f32; 2 * FRAMES_PER_BIN * 3];
        live.feed(&tone[..2 * (FRAMES_PER_BIN * 2 + 10)]);
        live.record_stems(true);
        live.feed_with_stems(&tone, [&tone; STEMS]);
        let main = live.peaks();
        let stem = &live.stems().unwrap()[2];
        assert_eq!(stem.origin, 2, "from the sound's next bin");
        assert_eq!(stem.origin + stem.bins.len(), main.origin + main.bins.len());
        let bin = main.bin_s;
        assert_eq!(stem.amplitude(0.0, 2.0 * bin), 0.0);
        assert!(stem.amplitude(3.0 * bin, 4.0 * bin) > 0.4);
    }

    #[test]
    fn not_a_number_counts_as_silence() {
        let mut live = LivePeaks::new(1_000);
        live.feed(&vec![f32::NAN; 2 * FRAMES_PER_BIN]);
        assert_eq!(live.peaks().amplitude(0.0, 1.0), 0.0);
        assert!(live.peaks().bands.iter().flatten().all(|b| b.is_finite()));
    }
}

//! A waveform recorded as it plays (an Overbridge box's sound): the same
//! [`Peaks`] a track has, its bins worked out the same way frame by frame,
//! growing as the sound comes; the last [`KEEP_S`] seconds are kept, the
//! room for them made once.

use super::{BandSplit, FRAMES_PER_BIN, Peaks, glow};
use crate::density::{self, Density};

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

#[derive(Debug, Clone)]
pub struct LivePeaks {
    peaks: Peaks,
    split: BandSplit,
    density: density::Grow,
    sum: BinSum,
    /// Bins kept at most, and dropped at once past it.
    keep: usize,
    drop: usize,
}

impl LivePeaks {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(1);
        let bin_s = FRAMES_PER_BIN as f64 / f64::from(rate);
        let keep = (KEEP_S / bin_s).ceil() as usize;
        let drop = ((DROP_S / bin_s).ceil() as usize).max(1);
        Self {
            peaks: Peaks {
                bins: Vec::with_capacity(keep + 1),
                bands: Vec::with_capacity(keep + 1),
                band_max: Vec::with_capacity(keep + 1),
                bin_s,
                glow: glow::Reference::default(),
                density: Density::growing(bin_s, keep + 1),
                origin: 0,
            },
            split: BandSplit::new(rate),
            // The sound as it is: a track's density is brought up to its
            // own peak, which a recording does not know yet.
            density: density::Grow::new(rate as f32, 1.0),
            sum: BinSum::default(),
            keep,
            drop,
        }
    }

    /// Stereo frames, oldest first. A sample that is not a number counts
    /// as silence.
    pub fn feed(&mut self, stereo: &[f32]) {
        let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
        for &[l, r] in stereo.as_chunks::<2>().0 {
            let (l, r) = (finite(l), finite(r));
            let s = l.midpoint(r);
            self.sum.add(s, self.split.split(s));
            self.density.frame(l, r);
            if self.sum.frames == FRAMES_PER_BIN {
                self.close_bin();
            }
        }
    }

    fn close_bin(&mut self) {
        if self.peaks.bins.len() >= self.keep {
            let peaks = &mut self.peaks;
            let n = self.drop.min(peaks.bins.len());
            peaks.bins.drain(..n);
            peaks.bands.drain(..n);
            peaks.band_max.drain(..n);
            peaks.density.drop_front(n);
            peaks.origin += n;
        }
        let (outline, mean, peak) = self.sum.finish();
        let peaks = &mut self.peaks;
        peaks.bins.push(outline);
        peaks.bands.push(mean);
        peaks.band_max.push(peak);
        peaks.glow = peaks.glow.louder(outline.1.max(-outline.0));
        peaks.density.push(self.density.finish());
    }

    /// What is recorded, its times counted from the start of the recording.
    pub fn peaks(&self) -> &Peaks {
        &self.peaks
    }

    /// Where the recording ends (seconds from its start): the newest
    /// finished bin's end.
    pub fn end_s(&self) -> f64 {
        (self.peaks.origin + self.peaks.bins.len()) as f64 * self.peaks.bin_s
    }

    /// Bins kept now.
    #[cfg(test)]
    fn kept(&self) -> usize {
        self.peaks.bins.len()
    }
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

    #[test]
    fn not_a_number_counts_as_silence() {
        let mut live = LivePeaks::new(1_000);
        live.feed(&vec![f32::NAN; 2 * FRAMES_PER_BIN]);
        assert_eq!(live.peaks().amplitude(0.0, 1.0), 0.0);
        assert!(live.peaks().bands.iter().flatten().all(|b| b.is_finite()));
    }
}

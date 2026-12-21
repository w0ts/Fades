//! A scrolling waveform of what a deck plays: the louder side's peak in
//! short bins, the newest last, a few seconds of them. The view draws it
//! mirrored round a middle line, moving right to left.

use std::collections::VecDeque;

/// One bin's length.
pub const BIN_S: f32 = 0.01;
/// The bins kept: six seconds.
pub const BINS: usize = 600;

#[derive(Debug, Clone)]
pub struct Scroll {
    /// Frames per bin at the deck's rate.
    per_bin: usize,
    /// The bin being filled: its peak and its frames so far.
    peak: f32,
    frames: usize,
    bins: VecDeque<f32>,
}

impl Scroll {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            per_bin: ((sample_rate as f32 * BIN_S) as usize).max(1),
            peak: 0.0,
            frames: 0,
            bins: VecDeque::with_capacity(BINS),
        }
    }

    /// One stereo frame; a full bin goes in, the oldest out past `BINS`.
    /// A sample that is not a number counts as silence.
    pub fn push(&mut self, frame: [f32; 2]) {
        let level = |x: f32| if x.is_finite() { x.abs() } else { 0.0 };
        self.peak = self.peak.max(level(frame[0])).max(level(frame[1]));
        self.frames += 1;
        if self.frames < self.per_bin {
            return;
        }
        if self.bins.len() == BINS {
            self.bins.pop_front();
        }
        self.bins.push_back(self.peak.min(1.0));
        self.peak = 0.0;
        self.frames = 0;
    }

    /// The finished bins, oldest first, each 0 to 1.
    pub fn bins(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.bins.iter().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bin_holds_the_louder_side_s_peak() {
        let mut s = Scroll::new(1000);
        for i in 0..10 {
            let x = if i == 3 { -0.8 } else { 0.1 };
            s.push([0.2, x]);
        }
        assert_eq!(s.bins().collect::<Vec<_>>(), [0.8]);
        for _ in 0..9 {
            s.push([0.0, 0.0]);
        }
        assert_eq!(s.bins().len(), 1, "the second bin is not full yet");
    }

    #[test]
    fn it_keeps_the_newest_bins_only() {
        let mut s = Scroll::new(100);
        for b in 0..BINS + 5 {
            s.push([b as f32 / 1e4, 0.0]);
        }
        let bins: Vec<f32> = s.bins().collect();
        assert_eq!(bins.len(), BINS);
        assert_eq!(bins[0], 5.0 / 1e4);
        assert_eq!(bins[BINS - 1], (BINS + 4) as f32 / 1e4);
    }

    #[test]
    fn over_full_scale_and_not_a_number_stay_in_range() {
        let mut s = Scroll::new(100);
        s.push([3.0, f32::NAN]);
        s.push([f32::INFINITY, 0.0]);
        assert_eq!(s.bins().collect::<Vec<_>>(), [1.0, 0.0]);
    }
}

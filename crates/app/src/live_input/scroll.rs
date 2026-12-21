//! A scrolling waveform of what a deck plays, short bins, the newest
//! last, as many as the widest zoom shows. Each bin keeps what a track's waveform keeps of its
//! own bins (the outline of the middle of left and right, and the three
//! bands' means and peaks, split as a track's are: [`BandSplit`]), so the
//! view draws it in the decks' waveform look and colours, moving right to
//! left.

use std::collections::VecDeque;

use crate::waveform::BandSplit;

/// One bin's length.
pub const BIN_S: f32 = 0.01;
/// The bins kept: as many as the deck's waveform shows zoomed out the
/// furthest (its window is twice its half window).
pub const BINS: usize = (2.0 * crate::deck_view::MAX_ZOOM_S / BIN_S as f64) as usize;

/// One bin: the lowest and highest sample, and the three bands' means
/// and peaks (lows, mids, highs).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bin {
    pub lo: f32,
    pub hi: f32,
    pub means: [f32; 3],
    pub peaks: [f32; 3],
}

impl Bin {
    /// The two bins as one: the wider outline, the larger of each band.
    #[must_use]
    fn with(self, other: Self) -> Self {
        let max = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i].max(b[i]));
        Self {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            means: max(self.means, other.means),
            peaks: max(self.peaks, other.peaks),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Scroll {
    /// Frames per bin at the deck's rate.
    per_bin: usize,
    split: BandSplit,
    /// The bin being filled: its outline, band sums and peaks, frames.
    filling: Bin,
    frames: usize,
    bins: VecDeque<Bin>,
    /// Bins finished since the start: where the kept ones sit in time.
    done: u64,
}

impl Scroll {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            per_bin: ((sample_rate as f32 * BIN_S) as usize).max(1),
            split: BandSplit::new(sample_rate.max(1)),
            filling: Bin::default(),
            frames: 0,
            bins: VecDeque::with_capacity(BINS),
            done: 0,
        }
    }

    /// One stereo frame; a full bin goes in, the oldest out past `BINS`.
    /// A sample that is not a number counts as silence; the outline stays
    /// within full scale.
    pub fn push(&mut self, [l, r]: [f32; 2]) {
        let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
        let s = finite(l).midpoint(finite(r));
        let bands = self.split.split(s);
        let bin = &mut self.filling;
        bin.lo = bin.lo.min(s);
        bin.hi = bin.hi.max(s);
        for b in 0..3 {
            bin.means[b] += bands[b];
            bin.peaks[b] = bin.peaks[b].max(bands[b]);
        }
        self.frames += 1;
        if self.frames < self.per_bin {
            return;
        }
        if self.bins.len() == BINS {
            self.bins.pop_front();
        }
        let n = self.frames as f32;
        let bin = std::mem::take(&mut self.filling);
        self.bins.push_back(Bin {
            lo: bin.lo.max(-1.0),
            hi: bin.hi.min(1.0),
            means: bin.means.map(|e| e / n),
            peaks: bin.peaks,
        });
        self.frames = 0;
        self.done += 1;
    }

    /// The finished bins, oldest first.
    #[cfg(test)]
    pub fn bins(&self) -> impl ExactSizeIterator<Item = Bin> + '_ {
        self.bins.iter().copied()
    }

    /// The seconds a view `span_s` long shows, up to the newest bin's end
    /// (counted from the first bin): it moves on a bin at a time.
    pub fn window(&self, span_s: f64) -> (f64, f64) {
        let end = self.done as f64 * f64::from(BIN_S);
        (end - span_s, end)
    }

    /// The kept bins between the two times (of [`Self::window`]) as one;
    /// `None` where none is kept.
    pub fn column(&self, from_s: f64, to_s: f64) -> Option<Bin> {
        let bin_s = f64::from(BIN_S);
        let first = self.done - self.bins.len() as u64;
        let index = |t: f64| t.max(0.0) as u64;
        let start = index((from_s / bin_s).floor()).max(first);
        let end = index((to_s / bin_s).ceil())
            .max(index((from_s / bin_s).floor()) + 1)
            .min(self.done);
        (start < end).then(|| {
            let at = |i: u64| self.bins[(i - first) as usize];
            (start + 1..end).fold(at(start), |acc, i| acc.with(at(i)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bin_holds_the_outline_of_the_middle_of_both_sides() {
        let mut s = Scroll::new(1000);
        for i in 0..10 {
            let x = if i == 3 { -0.8 } else { 0.1 };
            s.push([0.2, x]);
        }
        let bins: Vec<Bin> = s.bins().collect();
        assert_eq!(bins.len(), 1);
        assert!((bins[0].lo - -0.3).abs() < 1e-6, "{:?}", bins[0]);
        assert!((bins[0].hi - 0.15).abs() < 1e-6, "{:?}", bins[0]);
        for _ in 0..9 {
            s.push([0.0, 0.0]);
        }
        assert_eq!(s.bins().len(), 1, "the second bin is not full yet");
    }

    #[test]
    fn a_bin_s_bands_are_split_as_a_track_s() {
        let rate = 48_000;
        let mut s = Scroll::new(rate);
        let mut split = BandSplit::new(rate);
        let per_bin = 480;
        let mut sums = [0.0f32; 3];
        let mut peaks = [0.0f32; 3];
        for i in 0..per_bin {
            let x = (i as f32 * 0.05).sin() * 0.5;
            s.push([x, x]);
            let b = split.split(x);
            for k in 0..3 {
                sums[k] += b[k];
                peaks[k] = peaks[k].max(b[k]);
            }
        }
        let bin = s.bins().next().unwrap();
        assert_eq!(bin.peaks, peaks);
        assert_eq!(bin.means, sums.map(|e| e / per_bin as f32));
    }

    #[test]
    fn it_keeps_the_newest_bins_only() {
        let mut s = Scroll::new(100);
        for b in 0..BINS + 5 {
            s.push([b as f32 / 1e4, b as f32 / 1e4]);
        }
        let bins: Vec<Bin> = s.bins().collect();
        assert_eq!(bins.len(), BINS);
        assert_eq!(bins[0].hi, 5.0 / 1e4);
        assert_eq!(bins[BINS - 1].hi, (BINS + 4) as f32 / 1e4);
    }

    #[test]
    fn over_full_scale_and_not_a_number_stay_in_range() {
        let mut s = Scroll::new(100);
        s.push([3.0, f32::NAN]);
        s.push([f32::INFINITY, 0.0]);
        s.push([-3.0, -3.0]);
        let his: Vec<f32> = s.bins().map(|b| b.hi).collect();
        let los: Vec<f32> = s.bins().map(|b| b.lo).collect();
        assert_eq!(his, [1.0, 0.0, 0.0]);
        assert_eq!(los, [0.0, 0.0, -1.0]);
        assert!(s.bins().all(|b| b.means.iter().all(|m| m.is_finite())));
    }

    #[test]
    fn the_window_ends_at_the_newest_bin_and_moves_a_bin_at_a_time() {
        let mut s = Scroll::new(100);
        assert_eq!(s.window(6.0).1, 0.0);
        for _ in 0..3 {
            s.push([0.1, 0.1]);
        }
        let (from, to) = s.window(6.0);
        assert!((to - 0.03).abs() < 1e-9);
        assert!((to - from - 6.0).abs() < 1e-6);
    }

    #[test]
    fn a_column_joins_the_bins_it_covers_and_nothing_outside() {
        let mut s = Scroll::new(100);
        for b in 0..BINS + 10 {
            let x = b as f32 / 1e4;
            s.push([x, x]);
        }
        let bin_s = f64::from(BIN_S);
        // Bins 10..BINS+10 are kept: bin 12 and 13 together.
        let c = s.column(12.0 * bin_s, 14.0 * bin_s - 1e-9).unwrap();
        // (An outline reaches the centre line, as a track's bins do.)
        assert_eq!((c.lo, c.hi), (0.0, 13.0 / 1e4));
        let c = s.column(11.0 * bin_s, 12.0 * bin_s - 1e-9).unwrap();
        assert_eq!(c.hi, 11.0 / 1e4, "one bin less");
        // Narrower than a bin: that bin alone.
        let c = s.column(20.2 * bin_s, 20.4 * bin_s).unwrap();
        assert_eq!(c.hi, 20.0 / 1e4);
        assert!(s.column(2.0 * bin_s, 4.0 * bin_s).is_none(), "dropped");
        let end = (BINS + 10) as f64 * bin_s;
        assert!(s.column(end + 0.001, end + 0.02).is_none(), "not there yet");
    }

    #[test]
    fn the_screen_columns_cover_every_kept_bin_without_a_gap() {
        // A strip as wide as, narrower and wider than the bins: every
        // column of the view finds a bin, so no column stays dark.
        let mut s = Scroll::new(100);
        for _ in 0..BINS + 37 {
            s.push([0.5, 0.5]);
        }
        let window = s.window(BINS as f64 * f64::from(BIN_S));
        for width in [600.0, 413.0, 977.0] {
            let rect = eframe::egui::Rect::from_min_size(
                eframe::egui::pos2(7.3, 0.0),
                eframe::egui::vec2(width, 40.0),
            );
            let columns: Vec<_> = crate::waveform::columns(rect, window, 2.0).collect();
            assert!(columns.len() >= width as usize);
            let dark = columns
                .iter()
                .filter(|&&(_, t0, t1)| s.column(t0, t1).is_none_or(|b| b.hi <= 0.0))
                .count();
            // Only the last column may reach past the newest bin.
            assert!(dark <= 1, "{dark} dark columns at width {width}");
        }
    }
}

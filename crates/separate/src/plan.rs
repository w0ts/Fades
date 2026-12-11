//! The windows of a progressive separation, by where each one starts.
//!
//! A separation starts on the fixed grid of its geometry (`Geometry::segments`:
//! windows a stride apart, neighbours sharing a quarter of a window). While
//! the separator is near its limit, the realtime jobs space the windows out
//! ([`Overlap::Reduced`]: neighbours share an eighth, so a window adds more
//! new audio and the same stretch needs about 14 % fewer windows), and go
//! back to the quarter once there is margin again.
//!
//! The model's window has a fixed length, so only the starts move:
//! - A window's weights fade in over what it shares with the window before
//!   and out over what it shares with the window after, linearly
//!   (`chunks::ramp_weight`). Two neighbours' fades over the samples they
//!   share are the same length, so the weights add up to one at every
//!   sample, wherever the spacing changes. The track's first window fades in
//!   and its last fades out over the geometry's quarter, as on the grid.
//! - Neighbours are at least half a window apart, so a sample is under one
//!   window or two, never three, and share at least an eighth of a window,
//!   so a seam is never shorter than one of the reduced spacing.
//! - A window's weights are read when it is added, so the starts of a
//!   window and of its neighbours must not change once it is taken. A
//!   change of spacing ([`Plan::replan_after`]) therefore moves only the
//!   windows after the first one past the last taken window, and that
//!   first one keeps its start (so its neighbour before, which may be
//!   taken, keeps its fade). The numbers of the taken windows stay too.
//! - Going back to the quarter, the windows rejoin the fixed grid within a
//!   window or two (each step between half a window and seven eighths), so
//!   from there on the windows, their weights and the stems are the very
//!   ones of a separation that never changed its spacing.
//!
//! On the fixed grid, every window, its weights and so the stems are the
//! same, bit for bit, as `Geometry`'s index-based ones.

use std::ops::Range;

use crate::chunks::{Geometry, ramp_weight};

/// How much neighbouring windows share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overlap {
    /// A quarter of a window: the geometry's own, as a whole-track
    /// separation has it.
    #[default]
    Normal,
    /// An eighth: fewer windows for the same audio, for while the separator
    /// can hardly keep up.
    Reduced,
}

impl Overlap {
    /// Samples two neighbours share at this spacing.
    pub const fn samples(self, geometry: Geometry) -> usize {
        match self {
            Self::Normal => geometry.overlap(),
            Self::Reduced => geometry.segment / 8,
        }
    }

    /// Samples between the starts of two neighbours.
    pub const fn stride(self, geometry: Geometry) -> usize {
        geometry.segment - self.samples(geometry)
    }
}

/// The windows over a track of `total` frames.
#[derive(Debug, Clone)]
pub struct Plan {
    geometry: Geometry,
    total: usize,
    /// Where each window starts, in order; each is `geometry.segment` long
    /// (cut at the end of the track).
    starts: Vec<usize>,
}

impl Plan {
    /// The fixed grid of `geometry` over `total` frames.
    pub fn new(geometry: Geometry, total: usize) -> Self {
        Self {
            geometry,
            total,
            starts: geometry.segments(total).iter().map(|s| s.start).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn start(&self, k: usize) -> usize {
        self.starts[k]
    }

    /// The frames of window `k`.
    pub fn window(&self, k: usize) -> Range<usize> {
        let start = self.starts[k];
        start..(start + self.geometry.segment).min(self.total)
    }

    /// What window `k` shares with the window before and the one after.
    fn fades(&self, k: usize) -> (usize, usize) {
        let segment = self.geometry.segment;
        let edge = self.geometry.overlap();
        let fade_in = k.checked_sub(1).map_or(edge, |before| {
            self.starts[before] + segment - self.starts[k]
        });
        let fade_out = self
            .starts
            .get(k + 1)
            .map_or(edge, |after| self.starts[k] + segment - after);
        (fade_in, fade_out)
    }

    /// The weights of window `k`, by its sample.
    pub fn weights(&self, k: usize) -> impl Fn(usize) -> f32 + use<> {
        let (fade_in, fade_out) = self.fades(k);
        let segment = self.geometry.segment;
        move |i| ramp_weight(segment, fade_in, fade_out, i)
    }

    /// The windows that cover `frame`: one, or two where they overlap (the
    /// last one past the end).
    pub fn covering(&self, frame: usize) -> Range<usize> {
        let segment = self.geometry.segment;
        let last = self
            .starts
            .partition_point(|&s| s <= frame)
            .saturating_sub(1);
        let first = self
            .starts
            .partition_point(|&s| s + segment <= frame)
            .min(last);
        first..last + 1
    }

    /// Whether every frame of `frames` is final: all windows over it are done.
    pub fn is_final(&self, done: &[bool], frames: Range<usize>) -> bool {
        if frames.is_empty() || done.is_empty() {
            return true;
        }
        let first = self.covering(frames.start).start;
        let last = self.covering(frames.end - 1).end;
        done[first..last].iter().all(|&d| d)
    }

    /// The window to separate next. With a playhead (in frames), the first
    /// window not done from the playhead on, so the stems at the playhead
    /// come first and the rest follows in order; the part before it last.
    /// Without a playhead, in order from the start.
    pub fn next_window(&self, done: &[bool], playhead: Option<usize>) -> Option<usize> {
        let from = playhead
            .map_or(0, |p| self.covering(p).start)
            .min(done.len());
        let missing = |range: Range<usize>| range.into_iter().find(|&k| !done[k]);
        missing(from..done.len()).or_else(|| missing(0..from))
    }

    /// The first frame from `from` on that is not final (the track's end
    /// when the rest is).
    pub fn first_unready(&self, done: &[bool], from: usize) -> usize {
        if from >= self.total {
            return self.total;
        }
        let first = self.covering(from).start;
        (first..done.len())
            .find(|&k| !done[k])
            .map_or(self.total, |k| self.starts[k].max(from))
    }

    /// Spaces the windows after window `k` at `overlap` (window `k` keeps
    /// its start): the caller makes sure none of them, nor `k`, is taken.
    pub fn replan_after(&mut self, k: usize, overlap: Overlap) {
        let from = self.starts[k];
        self.starts.truncate(k + 1);
        let g = self.geometry;
        let total = self.total;
        match overlap {
            Overlap::Reduced => {
                let stride = Overlap::Reduced.stride(g);
                self.starts
                    .extend((1..).map(|n| from + n * stride).take_while(|&s| s < total));
            }
            Overlap::Normal => {
                let (bridge, grid) = rejoin(g, from);
                let on_grid = (0..).map(|n| grid + n * g.stride());
                self.starts
                    .extend(bridge.chain(on_grid).take_while(|&s| s < total));
            }
        }
    }
}

/// The way from a window starting at `from` back to the fixed grid: the
/// starts of the windows in between and of the first window on the grid
/// (the windows after it follow the grid), each step between half a window
/// and the reduced stride, as few as can be and as even as can be.
fn rejoin(g: Geometry, from: usize) -> (impl Iterator<Item = usize>, usize) {
    let (shortest, longest) = (g.segment / 2, Overlap::Reduced.stride(g));
    let stride = g.stride();
    let mut grid = (from + shortest).div_ceil(stride) * stride;
    // Within two grid points: from about 1.2 windows on, some number of
    // steps between the two fits any distance.
    loop {
        let distance = grid - from;
        let steps = distance.div_ceil(longest);
        if steps * shortest <= distance {
            let between = (1..steps).map(move |n| from + distance * n / steps);
            return (between, grid);
        }
        grid += stride;
    }
}

#[cfg(test)]
mod tests;

//! A track's tempo map: beat numbers pinned to times, the tempo between two
//! pins given by them. Beat 0 (and every fourth beat from it) is the first
//! beat of a bar, so the downbeat is part of the map.
//!
//! Before the first pin and after the last, the neighbouring stretch's tempo
//! goes on; a map of one pin carries its tempo. Lookups search the pins
//! (no allocation), so a deck can ask them while it plays.

mod edit;
mod helpers;
mod json;

pub use helpers::{Helper, HelperKind};
pub use json::{FORMAT_VERSION, MapError};

/// How many pins the grids of earlier versions held: the grid and at most
/// seven tempo markers after it.
pub const LEGACY_ANCHORS: usize = 8;
/// The width of a tempo bin when the main tempo is chosen: 0.25 %.
pub const BIN: f64 = 0.0025;
/// The shortest stretch the old grid builder accepted a marker after, s.
const LEGACY_MARKER_GAP_S: f64 = 1e-6;

/// A beat number pinned to a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub time_s: f64,
    pub beat: i64,
}

/// Pins in time order (both times and beat numbers rise), and the tempo of a
/// map with a single pin.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    anchors: Vec<Anchor>,
    bpm: f64,
    /// The user's helpers (`helpers.rs`), in time order.
    helpers: Vec<Helper>,
}

/// What a beat grid answers: the deck's fixed grid and the tempo map share
/// it, and with it the derived lookups.
pub trait Beats {
    /// The beat number (with its fraction) at a time.
    fn beat_at(&self, t_s: f64) -> f64;
    /// The time of a beat number (with its fraction).
    fn time_of(&self, beat: f64) -> f64;
    /// The length of a beat at a time, s.
    fn period_at(&self, t_s: f64) -> f64;
    /// One tempo everywhere.
    fn is_constant(&self) -> bool;

    fn nearest_beat(&self, t_s: f64) -> f64 {
        self.time_of(self.beat_at(t_s).round())
    }

    fn offset_from_beat(&self, t_s: f64) -> f64 {
        t_s - self.nearest_beat(t_s)
    }

    /// The beats from `from_s` (never before zero) to `to_s`, each with
    /// whether it starts a bar.
    fn beats_in(&self, from_s: f64, to_s: f64) -> impl Iterator<Item = (f64, bool)> + '_ {
        let first = self.beat_at(from_s.max(0.0)).ceil();
        (0..)
            .map(move |n| first + f64::from(n))
            .map(|beat| (self.time_of(beat), is_bar_one(beat)))
            .take_while(move |&(t, _)| t < to_s)
    }

    /// How long `beats` beats last from `from_s`, counted where they are.
    /// One tempo: `beats` periods, as the grid always measured them.
    fn span_s(&self, from_s: f64, beats: f64) -> f64 {
        if self.is_constant() {
            beats * self.period_at(from_s)
        } else {
            self.time_of(self.beat_at(from_s) + beats) - from_s
        }
    }
}

/// Whether a beat number starts a bar (4/4: every fourth from beat 0).
pub fn is_bar_one(beat: f64) -> bool {
    beat.rem_euclid(4.0) == 0.0
}

impl TempoMap {
    /// One tempo from `anchor_s` (beat 0). `None` without a usable tempo.
    pub fn constant(bpm: f64, anchor_s: f64) -> Option<Self> {
        Self::new(
            vec![Anchor {
                time_s: anchor_s,
                beat: 0,
            }],
            bpm,
        )
    }

    /// A map of these pins; `bpm` is the tempo of a single pin. `None`
    /// unless the pins rise in time and in beats and the numbers are finite.
    pub fn new(anchors: Vec<Anchor>, bpm: f64) -> Option<Self> {
        let finite = anchors.iter().all(|a| a.time_s.is_finite());
        let rising = anchors
            .windows(2)
            .all(|w| w[1].time_s > w[0].time_s && w[1].beat > w[0].beat);
        let tempo = bpm.is_finite() && bpm > 0.0;
        (!anchors.is_empty() && finite && rising && tempo).then_some(Self {
            anchors,
            bpm,
            helpers: Vec::new(),
        })
    }

    /// The grid of earlier versions: a tempo and an anchor (beat 0), and
    /// tempo markers after it. Each stretch to the next marker holds the
    /// whole number of beats nearest its length at the beat before it; a
    /// marker less than a beat on is passed over, and at most seven count.
    /// Beat times come out exactly as that grid gave them.
    pub fn from_legacy(bpm: f64, anchor_s: f64, markers: &[f64]) -> Option<Self> {
        let mut times: Vec<f64> = markers
            .iter()
            .copied()
            .filter(|t| t.is_finite() && *t > anchor_s + LEGACY_MARKER_GAP_S)
            .collect();
        times.sort_by(f64::total_cmp);
        let mut anchors = vec![Anchor {
            time_s: anchor_s,
            beat: 0,
        }];
        let (mut t, mut beat, mut beat_len) = (anchor_s, 0.0, 60.0 / bpm);
        for next in times {
            if anchors.len() >= LEGACY_ANCHORS {
                break;
            }
            let stretch = next - t;
            let beats = (stretch / beat_len).round();
            if beats < 1.0 {
                continue;
            }
            beat_len = stretch / beats;
            t = next;
            beat += beats;
            anchors.push(Anchor {
                time_s: next,
                beat: beat as i64,
            });
        }
        Self::new(anchors, bpm)
    }

    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// The tempo given with the map: a single pin's tempo.
    pub fn bpm(&self) -> f64 {
        self.bpm
    }

    /// The pin whose stretch holds `t_s`: the last at or before it, else the
    /// first.
    pub fn anchor_index_at(&self, t_s: f64) -> usize {
        self.anchors
            .partition_point(|a| a.time_s <= t_s)
            .saturating_sub(1)
    }

    /// `anchor_index_at`, tried first at `hint` and the pin after it: a
    /// playhead moves on a little at a time, so it is mostly found there
    /// without a search. Any hint gives the same pin.
    pub fn anchor_index_near(&self, t_s: f64, hint: usize) -> usize {
        let holds = |i: usize| {
            self.anchors
                .get(i)
                .is_some_and(|a| i == 0 || a.time_s <= t_s)
                && self.anchors.get(i + 1).is_none_or(|b| b.time_s > t_s)
        };
        if holds(hint) {
            hint
        } else if holds(hint + 1) {
            hint + 1
        } else {
            self.anchor_index_at(t_s)
        }
    }

    /// The beat at `t_s`, counted from pin `i` (the pin whose stretch holds
    /// it: `anchor_index_at`).
    pub fn beat_from(&self, i: usize, t_s: f64) -> f64 {
        let a = self.anchors[i];
        a.beat as f64 + (t_s - a.time_s) / self.period_from(i)
    }

    fn anchor_index_of_beat(&self, beat: f64) -> usize {
        self.anchors
            .partition_point(|a| a.beat as f64 <= beat)
            .saturating_sub(1)
    }

    /// The stretch (between pins `i` and `i + 1`) that sets the tempo at
    /// pin `i`: after the last pin, the one before it.
    fn stretch_of(&self, i: usize) -> usize {
        i.min(self.anchors.len().saturating_sub(2))
    }

    /// The beat length from pin `i` on.
    pub fn period_from(&self, i: usize) -> f64 {
        if self.anchors.len() < 2 {
            return 60.0 / self.bpm;
        }
        let j = self.stretch_of(i);
        let (a, b) = (self.anchors[j], self.anchors[j + 1]);
        (b.time_s - a.time_s) / (b.beat - a.beat) as f64
    }

    /// The tempo at `t_s`: a single pin's own, else the stretch's.
    pub fn local_bpm(&self, t_s: f64) -> f64 {
        if self.is_constant() {
            self.bpm
        } else {
            60.0 / self.period_at(t_s)
        }
    }

    /// When the first bar starts: the first bar-one beat from the first pin.
    pub fn first_bar_s(&self) -> f64 {
        let first = self.anchors[0].beat;
        let bar = first + (4 - first.rem_euclid(4)) % 4;
        self.time_of(bar as f64)
    }

    /// Every stretch of the track and its tempo, the lead-in before the
    /// first pin and the run after the last (to `end_s`) included.
    fn pieces(&self, end_s: f64) -> Vec<(f64, f64)> {
        let n = self.anchors.len();
        let tempo = |i: usize| 60.0 / self.period_from(i);
        let mut pieces = vec![(self.anchors[0].time_s.max(0.0), tempo(0))];
        for i in 0..n - 1 {
            let span = self.anchors[i + 1].time_s - self.anchors[i].time_s;
            pieces.push((span, tempo(i)));
        }
        pieces.push(((end_s - self.anchors[n - 1].time_s).max(0.0), tempo(n - 1)));
        pieces
    }

    /// The tempo that covers the most playing time up to `end_s` (the
    /// track's length): durations summed in bins of 0.25 %, and of the
    /// winning bin the tempo of its longest stretch. A single pin's tempo
    /// as it is.
    pub fn main_bpm(&self, end_s: f64) -> f64 {
        if self.is_constant() {
            return self.bpm;
        }
        let pieces = self.pieces(end_s);
        let bin = |bpm: f64| (bpm.ln() / BIN.ln_1p()).floor() as i64;
        let mut totals: Vec<(i64, f64)> = Vec::new();
        for &(span, bpm) in &pieces {
            match totals.iter_mut().find(|(b, _)| *b == bin(bpm)) {
                Some((_, total)) => *total += span,
                None => totals.push((bin(bpm), span)),
            }
        }
        let Some(&(best, _)) = totals.iter().reduce(|a, b| if b.1 > a.1 { b } else { a }) else {
            return self.bpm;
        };
        pieces
            .iter()
            .filter(|(_, bpm)| bin(*bpm) == best)
            .reduce(|a, b| if b.0 > a.0 { b } else { a })
            .map_or(self.bpm, |&(_, bpm)| bpm)
    }

    /// Whether the tempo changes: some stretch lies more than a bin away
    /// from the main tempo.
    pub fn is_variable(&self, end_s: f64) -> bool {
        if self.is_constant() {
            return false;
        }
        let main = self.main_bpm(end_s);
        self.pieces(end_s)
            .iter()
            .any(|&(span, bpm)| span > 0.0 && (bpm / main - 1.0).abs() > BIN)
    }
}

impl Beats for TempoMap {
    fn beat_at(&self, t_s: f64) -> f64 {
        self.beat_from(self.anchor_index_at(t_s), t_s)
    }

    fn time_of(&self, beat: f64) -> f64 {
        let i = self.anchor_index_of_beat(beat);
        let a = self.anchors[i];
        a.time_s + (beat - a.beat as f64) * self.period_from(i)
    }

    fn period_at(&self, t_s: f64) -> f64 {
        self.period_from(self.anchor_index_at(t_s))
    }

    fn is_constant(&self) -> bool {
        self.anchors.len() == 1
    }
}

#[cfg(test)]
mod tests;

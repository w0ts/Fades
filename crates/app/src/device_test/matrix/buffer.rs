//! The stem buffer of a live scenario: how many seconds of ready stems each
//! deck has ahead of its playhead, and the least of it over the run once the
//! stems have started. Pure: the runner reads the decks, these decide what
//! counts.

use std::ops::Range;

/// How often the buffer is read, in seconds.
const SAMPLE_EVERY_S: f32 = 0.1;
/// How long after every deck has its first stems the readings still do not
/// count: the first windows are the cold start.
const SETTLE_S: f32 = 1.0;

/// The most a buffer counts for: a deck with this much ready, or with all
/// of the rest of its track ready, cannot starve, so it counts as this.
pub const SAFE_S: f32 = 10.0;

/// Seconds of stems ready from `playhead_s` on: up to the first block that
/// is not ready, at most [`SAFE_S`]; [`SAFE_S`] when every block from there
/// to the end of the track is ready (a finished or caught-up track cannot
/// starve, however little of it is left). `frames_of(b)` is the frames
/// block `b` holds, `ready(b)` whether its stems are there.
pub fn lead_s(
    count: usize,
    frames_of: &dyn Fn(usize) -> Range<usize>,
    ready: &dyn Fn(usize) -> bool,
    rate: u32,
    playhead_s: f64,
) -> f32 {
    let rate = f64::from(rate.max(1));
    let frame = (playhead_s.max(0.0) * rate) as usize;
    for b in 0..count {
        let span = frames_of(b);
        if span.end <= frame {
            continue;
        }
        if !ready(b) {
            return ((span.start.max(frame) - frame) as f32 / rate as f32).min(SAFE_S);
        }
    }
    SAFE_S
}

/// The least buffer seen, with the cold start left out.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferWatch {
    /// Each deck: its first stems have been ready.
    started: Vec<bool>,
    /// When the last deck got its first stems.
    steady_since: Option<f32>,
    last_read: Option<f32>,
    least: Option<f32>,
}

impl BufferWatch {
    pub fn new(decks: usize) -> Self {
        Self {
            started: vec![false; decks],
            steady_since: None,
            last_read: None,
            least: None,
        }
    }

    /// Whether a reading is due at `now_s` (seconds since the run began).
    pub fn due(&self, now_s: f32) -> bool {
        self.last_read.is_none_or(|t| now_s - t >= SAMPLE_EVERY_S)
    }

    /// Takes one reading: each deck's buffer in seconds, `None` for a deck
    /// with no job: before its first stems it has none, after them its job
    /// has finished and it cannot starve ([`SAFE_S`]). It counts once all
    /// the decks have had stems and [`SETTLE_S`] have passed since.
    pub fn read(&mut self, now_s: f32, buffers: &[Option<f32>]) {
        self.last_read = Some(now_s);
        let buffers: Vec<f32> = self
            .started
            .iter()
            .zip(buffers)
            .map(|(&started, b)| b.unwrap_or(if started { SAFE_S } else { 0.0 }))
            .collect();
        let buffers = buffers.as_slice();
        for (started, &b) in self.started.iter_mut().zip(buffers) {
            *started |= b > 0.0;
        }
        if self.started.is_empty()
            || buffers.len() < self.started.len()
            || !self.started.iter().all(|&s| s)
        {
            return;
        }
        let since = *self.steady_since.get_or_insert(now_s);
        if now_s - since < SETTLE_S {
            return;
        }
        let low = buffers.iter().copied().fold(f32::INFINITY, f32::min);
        self.least = Some(self.least.map_or(low, |l| l.min(low)));
    }

    /// The least buffer of any deck since the cold start; none when the run
    /// never got past it.
    pub fn least_s(&self) -> Option<f32> {
        self.least
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks of 100 frames, 5 of them (500 frames), ready as `ready` says.
    fn lead(ready: [bool; 5], playhead_s: f64) -> f32 {
        lead_s(
            5,
            &|b| b * 100..(b + 1) * 100,
            &|b| ready[b],
            100,
            playhead_s,
        )
    }

    #[test]
    fn the_lead_runs_to_the_first_block_that_is_not_ready() {
        assert!((lead([true, true, false, true, true], 0.5) - 1.5).abs() < 1e-6);
        assert!((lead([true, false, false, false, false], 0.0) - 1.0).abs() < 1e-6);
        assert!(lead([false; 5], 0.0).abs() < 1e-6, "nothing ready");
        assert!(lead([true, false, true, true, true], 1.5).abs() < 1e-6);
    }

    #[test]
    fn a_finished_track_cannot_starve_however_little_is_left() {
        assert_eq!(lead([true; 5], 1.0), SAFE_S);
        assert_eq!(lead([true; 5], 4.9), SAFE_S, "the last tenth of a second");
        assert_eq!(lead([true; 5], 9.0), SAFE_S, "past the end");
        // Ready to the end from where it plays, only earlier blocks missing.
        assert_eq!(lead([false, false, true, true, true], 2.5), SAFE_S);
    }

    #[test]
    fn a_long_ready_stretch_counts_at_most_the_safe_figure() {
        // 40 blocks of 1 s, all ready except the last.
        let l = lead_s(40, &|b| b * 100..(b + 1) * 100, &|b| b < 39, 100, 0.0);
        assert_eq!(l, SAFE_S);
    }

    #[test]
    fn nothing_counts_until_every_deck_has_stems_and_a_second_has_passed() {
        let mut w = BufferWatch::new(2);
        w.read(0.0, &[Some(0.0), Some(0.0)]);
        w.read(0.1, &[Some(3.0), Some(0.0)]);
        assert_eq!(w.least_s(), None, "one deck is still waiting");
        w.read(0.2, &[Some(3.0), Some(0.5)]);
        w.read(1.1, &[Some(2.0), Some(0.2)]);
        assert_eq!(
            w.least_s(),
            None,
            "a second after the cold start is left out"
        );
        w.read(1.2, &[Some(2.0), Some(1.5)]);
        assert_eq!(w.least_s(), Some(1.5), "the least of the decks");
        w.read(1.3, &[Some(4.0), Some(3.0)]);
        assert_eq!(w.least_s(), Some(1.5), "never goes up");
        w.read(1.4, &[Some(0.0), Some(3.0)]);
        assert_eq!(w.least_s(), Some(0.0), "a deck that ran dry counts");
    }

    #[test]
    fn a_deck_whose_job_finished_is_safe_but_one_that_never_started_is_not() {
        let mut w = BufferWatch::new(2);
        // Deck 1 has no job yet: nothing counts.
        w.read(0.0, &[Some(3.0), None]);
        w.read(2.0, &[Some(3.0), None]);
        assert_eq!(w.least_s(), None, "a deck without stems blocks the count");
        // Deck 1 gets stems, then its job ends and the worker drops it.
        w.read(2.1, &[Some(3.0), Some(2.0)]);
        w.read(3.2, &[Some(3.0), None]);
        assert_eq!(w.least_s(), Some(3.0), "the finished deck counts as safe");
        w.read(3.3, &[Some(1.5), None]);
        assert_eq!(w.least_s(), Some(1.5));
    }

    #[test]
    fn readings_are_due_every_tenth_of_a_second() {
        let mut w = BufferWatch::new(1);
        assert!(w.due(0.0));
        w.read(0.0, &[Some(1.0)]);
        assert!(!w.due(0.05) && w.due(0.1));
    }

    #[test]
    fn a_run_that_never_gets_stems_has_no_reading() {
        let mut w = BufferWatch::new(2);
        for i in 0..50 {
            w.read(i as f32 * 0.1, &[Some(2.0), Some(0.0)]);
        }
        assert_eq!(w.least_s(), None);
        let mut none = BufferWatch::new(0);
        none.read(5.0, &[]);
        assert_eq!(none.least_s(), None);
    }
}

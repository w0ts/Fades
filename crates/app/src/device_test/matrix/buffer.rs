//! The stem buffer of a live scenario: how many seconds of ready stems each
//! deck has ahead of its playhead, the least of it once each deck's stems
//! run steadily, and how long the slowest deck waited for its first stems.
//! Pure: the runner reads the decks, these decide what counts.
//!
//! A deck counts from its second window on. Before that it is starting: the
//! decks of a row press play together while the separation starts with no
//! lead, so a deck waits for the others' first windows and its buffer runs
//! down just before its second window lands, a dip a deck started on its
//! own does not have. That wait is reported on its own (time to first
//! stems); the buffer is what the stems keep up with once they run.

use std::ops::Range;

/// How often the buffer is read, in seconds.
const SAMPLE_EVERY_S: f32 = 0.1;

/// The windows a deck has landed before its buffer counts: from the second
/// one on, its stems run steadily.
const STEADY_AFTER: u32 = 2;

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

/// One deck at one reading: its stems ready ahead of the playhead and the
/// blocks of its track ready in all (a rise is a window landed).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckReading {
    pub lead_s: f32,
    pub ready_blocks: usize,
}

/// What the watch knows of one deck.
#[derive(Debug, Clone, Default, PartialEq)]
struct Deck {
    /// When its stems first stood under the playhead.
    first_stems_s: Option<f32>,
    /// The blocks ready at the last reading, and the rises seen so far.
    ready_blocks: usize,
    landed: u32,
    /// Its job finished: the whole track is ready.
    finished: bool,
    /// The least buffer since its first stems, before it ran steadily.
    least_starting: Option<f32>,
    /// The least buffer once it ran steadily.
    least_steady: Option<f32>,
}

impl Deck {
    fn steady(&self) -> bool {
        self.finished || self.landed >= STEADY_AFTER
    }

    /// Takes one reading at `now_s`; `None`: the deck has no job. The lead
    /// it counted, once its stems came.
    fn read(&mut self, now_s: f32, reading: Option<DeckReading>) -> Option<f32> {
        let lead = match reading {
            Some(r) => {
                if r.ready_blocks > self.ready_blocks {
                    self.landed += 1;
                }
                self.ready_blocks = self.ready_blocks.max(r.ready_blocks);
                r.lead_s
            }
            // No job after its stems came: it finished and cannot starve.
            None if self.first_stems_s.is_some() => {
                self.finished = true;
                SAFE_S
            }
            None => 0.0,
        };
        if self.first_stems_s.is_none() && lead > 0.0 {
            self.first_stems_s = Some(now_s);
        }
        self.first_stems_s?;
        let least = if self.steady() {
            &mut self.least_steady
        } else {
            &mut self.least_starting
        };
        *least = Some(least.map_or(lead, |l| l.min(lead)));
        Some(lead)
    }

    /// Its least buffer: once steady; a deck that never got steady shows
    /// what it had since its first stems (it never caught up).
    fn least(&self) -> Option<f32> {
        self.least_steady.or(self.least_starting)
    }
}

/// Each deck's buffer over a run, its start left out, and the wait for the
/// first stems.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferWatch {
    decks: Vec<Deck>,
    last_read: Option<f32>,
    /// The least buffer counted since the last [`BufferWatch::take_span_least`].
    span_least: Option<f32>,
}

impl BufferWatch {
    pub fn new(decks: usize) -> Self {
        Self {
            decks: vec![Deck::default(); decks],
            last_read: None,
            span_least: None,
        }
    }

    /// Whether a reading is due at `now_s` (seconds since the decks began
    /// to play).
    pub fn due(&self, now_s: f32) -> bool {
        self.last_read.is_none_or(|t| now_s - t >= SAMPLE_EVERY_S)
    }

    /// Takes one reading: each deck's, `None` for a deck with no job (before
    /// its first stems it has none, after them its job has finished and it
    /// cannot starve: [`SAFE_S`]). A deck's buffer counts from its second
    /// window on.
    pub fn read(&mut self, now_s: f32, decks: &[Option<DeckReading>]) {
        self.last_read = Some(now_s);
        for (i, deck) in self.decks.iter_mut().enumerate() {
            if let Some(lead) = deck.read(now_s, decks.get(i).copied().flatten()) {
                self.span_least = Some(self.span_least.map_or(lead, |l| l.min(lead)));
            }
        }
    }

    /// The least buffer any deck had since the last call, counted from each
    /// deck's first stems (the long row's spans); none when none had stems.
    pub fn take_span_least(&mut self) -> Option<f32> {
        self.span_least.take()
    }

    /// The least buffer of any deck once its stems ran; none when a deck
    /// never got stems (the row has none to judge).
    pub fn least_s(&self) -> Option<f32> {
        self.decks
            .iter()
            .map(Deck::least)
            .try_fold(None, |low: Option<f32>, l| {
                l.map(|l| Some(low.map_or(l, |low| low.min(l))))
            })
            .flatten()
    }

    /// How long the slowest deck waited from play to its first stems; none
    /// when a deck never got them.
    pub fn first_stems_s(&self) -> Option<f32> {
        self.decks
            .iter()
            .map(|d| d.first_stems_s)
            .try_fold(None, |slow: Option<f32>, t| {
                t.map(|t| Some(slow.map_or(t, |s| s.max(t))))
            })
            .flatten()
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

    fn at(lead_s: f32, ready_blocks: usize) -> DeckReading {
        DeckReading {
            lead_s,
            ready_blocks,
        }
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

    /// A row's timeline: every `tick` seconds (one window's time) each deck
    /// plays on, and the worker lands the next window of the deck `serve`
    /// picks from the tick and the decks' leads (`hop_s` of stems, 3 blocks a
    /// window). Returns the watch at the end.
    fn timeline(
        decks: usize,
        (tick, ticks, hop_s): (f32, usize, f32),
        serve: &dyn Fn(usize, &[f32]) -> Option<usize>,
    ) -> BufferWatch {
        let mut watch = BufferWatch::new(decks);
        let mut windows = vec![0u32; decks];
        let leads = |windows: &[u32], now: f32| -> Vec<f32> {
            windows
                .iter()
                .map(|&w| (w as f32 * hop_s - now).max(0.0))
                .collect()
        };
        for i in 0..=ticks {
            let now = i as f32 * tick;
            if i > 0
                && let Some(d) = serve(i, &leads(&windows, now))
            {
                windows[d] += 1;
            }
            let readings: Vec<_> = leads(&windows, now)
                .into_iter()
                .zip(&windows)
                .map(|(l, &w)| Some(at(l, w as usize * 3)))
                .collect();
            watch.read(now, &readings);
        }
        watch
    }

    #[test]
    fn two_decks_that_stay_ahead_after_the_start_pass() {
        // The iPad's row: a window takes 0.7 s, a hop is 2.9 s. The worker
        // serves the deck with the least ready, idling once both are 6 s
        // ahead. Deck B waits for A's first window; then both run ahead.
        let serve = |_: usize, leads: &[f32]| -> Option<usize> {
            let (d, &low) = leads.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1))?;
            (low < 6.0).then_some(d)
        };
        let w = timeline(2, (0.7, 40, 2.9), &serve);
        let least = w.least_s().expect("both decks ran");
        assert!(
            least >= fades_capability::score::MIN_STEM_BUFFER_S,
            "steady buffer {least}"
        );
        assert!(
            (w.first_stems_s().unwrap() - 1.4).abs() < 1e-4,
            "deck B waited for A's first window"
        );
    }

    #[test]
    fn the_start_of_a_row_is_left_out_but_was_counted_before() {
        // Deck B ran down to 0.2 s before its second window: the old count
        // (from a second after both had stems) would have failed the row.
        let mut w = BufferWatch::new(2);
        w.read(0.0, &[Some(at(0.0, 0)), Some(at(0.0, 0))]);
        w.read(0.7, &[Some(at(2.2, 3)), Some(at(0.0, 0))]);
        w.read(1.4, &[Some(at(1.5, 3)), Some(at(1.5, 3))]);
        w.read(2.1, &[Some(at(3.7, 6)), Some(at(0.8, 3))]);
        w.read(2.7, &[Some(at(3.1, 6)), Some(at(0.2, 3))]);
        assert_eq!(
            w.least_s(),
            Some(0.2),
            "B never got steady: its start counts"
        );
        w.read(2.8, &[Some(at(3.0, 6)), Some(at(3.0, 6))]);
        w.read(3.5, &[Some(at(2.3, 6)), Some(at(2.3, 6))]);
        assert_eq!(w.least_s(), Some(2.3), "both steady: only that counts");
        assert_eq!(w.first_stems_s(), Some(1.4));
        w.read(3.6, &[Some(at(0.0, 9)), Some(at(2.2, 6))]);
        assert_eq!(w.least_s(), Some(0.0), "a steady deck that ran dry counts");
    }

    #[test]
    fn four_decks_that_never_get_ahead_fail_all_row() {
        // The separator takes about its whole time: each deck gets a window
        // just as it runs out, all row long.
        let serve = |i: usize, _: &[f32]| -> Option<usize> { Some((i + 3) % 4) };
        let w = timeline(4, (0.72, 40, 2.9), &serve);
        let least = w.least_s().expect("every deck had stems");
        assert!(
            least < fades_capability::score::MIN_STEM_BUFFER_S,
            "near zero all row: {least}"
        );
        assert!(w.first_stems_s().unwrap() > 2.0, "the fourth deck waited");
    }

    #[test]
    fn a_deck_whose_job_finished_is_safe_but_one_that_never_started_is_not() {
        let mut w = BufferWatch::new(2);
        w.read(0.0, &[Some(at(3.0, 3)), None]);
        w.read(0.1, &[Some(at(3.0, 6)), None]);
        w.read(2.0, &[Some(at(3.0, 6)), None]);
        assert_eq!(w.least_s(), None, "a deck without stems leaves no figure");
        assert_eq!(w.first_stems_s(), None, "nor a wait");
        // Deck 1 gets stems, then its job ends and the worker drops it.
        w.read(2.1, &[Some(at(3.0, 6)), Some(at(2.0, 3))]);
        w.read(3.2, &[Some(at(3.0, 6)), None]);
        assert_eq!(
            w.least_s(),
            Some(3.0),
            "finished: it cannot starve, and its start is left out"
        );
        assert_eq!(w.first_stems_s(), Some(2.1));
        w.read(3.3, &[Some(at(1.5, 6)), None]);
        assert_eq!(w.least_s(), Some(1.5));
    }

    #[test]
    fn each_span_has_the_least_buffer_since_the_last_one() {
        let mut w = BufferWatch::new(2);
        w.read(0.0, &[Some(at(0.0, 0)), Some(at(0.0, 0))]);
        assert_eq!(w.take_span_least(), None, "no stems yet");
        w.read(0.7, &[Some(at(2.2, 3)), Some(at(0.0, 0))]);
        w.read(1.4, &[Some(at(1.5, 3)), Some(at(1.8, 3))]);
        assert_eq!(w.take_span_least(), Some(1.5));
        w.read(2.1, &[Some(at(3.7, 6)), Some(at(2.9, 6))]);
        assert_eq!(w.take_span_least(), Some(2.9), "only this span's");
        assert_eq!(w.take_span_least(), None, "taken");
        assert_eq!(
            w.least_s(),
            Some(2.9),
            "the row's figure keeps its steady rule"
        );
    }

    #[test]
    fn readings_are_due_every_tenth_of_a_second() {
        let mut w = BufferWatch::new(1);
        assert!(w.due(0.0));
        w.read(0.0, &[Some(at(1.0, 1))]);
        assert!(!w.due(0.05) && w.due(0.1));
    }

    #[test]
    fn a_run_that_never_gets_stems_has_no_reading() {
        let mut w = BufferWatch::new(2);
        for i in 0..50 {
            w.read(i as f32 * 0.1, &[Some(at(2.0, 3 + i)), Some(at(0.0, 0))]);
        }
        assert_eq!((w.least_s(), w.first_stems_s()), (None, None));
        let mut none = BufferWatch::new(0);
        none.read(5.0, &[]);
        assert_eq!((none.least_s(), none.first_stems_s()), (None, None));
    }
}

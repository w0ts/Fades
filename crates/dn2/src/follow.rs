// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Where the music is, as `Segment`s for the box's stream: which frame of the DN2's
//! audio is heard at which beat. The stream locks the DN2's sequencer to it:
//! tempo, phase, start and stop. Real-time safe.
//!
//! A start begins the DN2's pattern at step 1 on a bar line, the first one
//! still reachable (the DN2 needs its sound to travel back). A loop's jump
//! is announced ahead, with the run number the jump will carry, so it comes
//! in on time.

/// From `frame` on the music runs like this, until the next segment. The
/// same words the stream reads from its sync region.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Segment {
    /// Ring frame, with its fraction.
    pub frame: f64,
    /// Quarter notes from the music's start at `frame`.
    pub beats: f64,
    pub beats_per_frame: f64,
    /// BPM × 120. 0 lets the DN2 go.
    pub tempo120: u16,
    /// 0 = stopped. Every start and every jump gets a number of its own.
    pub run: u64,
    /// Where the DN2's pattern begins in this run: a bar line.
    pub start_beat: f64,
    pub bar_beats: f64,
}

/// What the stream says back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Report {
    /// The stream may drive the DN2 at all.
    pub allowed: bool,
    /// Frames from a USB frame sent to the DN2 to the same moment in the
    /// audio that comes back; 0 = not known yet.
    pub round_trip: u32,
    /// Measured with the DN2's own pulse, else estimated.
    pub measured: bool,
    pub playing: bool,
    /// Starts that came too late and waited for the next bar.
    pub late_starts: u32,
}

/// Where segments go: the stream's sync region, or a fake in tests.
pub trait SyncSink {
    /// The audio thread; one writer at a time.
    fn push(&self, s: &Segment);
    fn report(&self) -> Report;
    /// Ring frames a start may come late and still keep its bar line
    /// (tight starts); 0 = the stream's own small allowance.
    fn set_reach(&self, frames: u32) {
        let _ = frames;
    }
}

/// Tight starts: how late (ms) a start may come and still keep its bar
/// line, the DN2 catching up with the next phase; the deck counts it in
/// its latency.
pub const TIGHT_LEAD_MS: f64 = 36.0;

/// How far ahead (ring frames, 200 ms) a loop's jump is announced.
pub const LOOP_AHEAD_FRAMES: f64 = 9_600.0;
/// Two places this near (quarter notes) are the same.
const SAME: f64 = 1e-3;
const BAR_SAME: f64 = 1e-6;
/// A step of the clock this small (quarter notes; 31 ms at 120 BPM) is a
/// correction of the same run, as an outside clock's phase nudges are:
/// the stream moves the box's phase within its run (forward at once; back
/// by holding it that long). Larger steps start the pattern again.
pub const NUDGE_BEATS: f64 = 1.0 / 16.0;
/// A step of whole bars (a loop's wrap, a jump of bars) within this much
/// (quarter notes; 8 ms at 120 BPM) keeps the bar phase: the run goes on.
pub const BARS_SLACK: f64 = 1.0 / 64.0;
/// The DN2 takes tempos from 30 to 300 BPM.
const TEMPO120_MIN: f64 = 3_600.0;
const TEMPO120_MAX: f64 = 36_000.0;

/// The deck's music at the first frame of a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Time {
    pub playing: bool,
    pub bpm: f64,
    /// Quarter notes from the music's start.
    pub beats: f64,
    /// Where a bar begins, in quarter notes; `None` = at 0.
    pub bar_start: Option<f64>,
    /// Quarter notes per bar.
    pub bar_beats: f64,
    /// The deck's active loop (start, end), quarter notes.
    pub loop_beats: Option<(f64, f64)>,
}

/// A loop's jump announced before it happens.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Predicted {
    loop_start: f64,
    run: u64,
}

/// A resync planned: the pattern starts again from the top at `beat`, a
/// bar line, with run `run`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Restart {
    beat: f64,
    run: u64,
}

/// What the last playing block did to the run, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Step {
    /// Stopped, or nothing told yet.
    #[default]
    Stopped,
    /// Where it should be: the run goes on.
    Steady,
    /// A step within `NUDGE_BEATS`: a correction of the same run.
    Nudge,
    /// A step of whole bars (within `BARS_SLACK`): the run goes on.
    Bars,
    /// A planned resync reached its bar line: a new run (`Clock::restart`).
    Resync,
    /// The first playing block after a stop or a lost place: a new run.
    Start,
    /// An announced loop's jump: its run, as announced.
    Loop,
    /// Any other step of the clock: a new run on a bar line.
    Jump,
}

impl Step {
    /// A number for an atomic, and back.
    pub fn code(self) -> u64 {
        self as u64
    }

    pub fn from_code(code: u64) -> Self {
        [
            Self::Stopped,
            Self::Steady,
            Self::Nudge,
            Self::Bars,
            Self::Resync,
            Self::Start,
            Self::Loop,
            Self::Jump,
        ]
        .get(usize::try_from(code).unwrap_or(usize::MAX))
        .copied()
        .unwrap_or_default()
    }

    /// The word the log uses.
    pub fn word(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Steady => "steady",
            Self::Nudge => "nudge",
            Self::Bars => "bars",
            Self::Resync => "resync",
            Self::Start => "start",
            Self::Loop => "loop",
            Self::Jump => "jump",
        }
    }
}

#[derive(Debug, Default)]
pub struct Clock {
    run: u64,
    /// What the last block did, and its gap (quarter notes from where it
    /// should have begun; NaN without one).
    step: Step,
    gap: f64,
    /// Where the next block should begin if nothing jumps.
    next: Option<f64>,
    start_beat: f64,
    predicted: Option<Predicted>,
    /// A resync asked for, planned at the next playing block.
    restart_wanted: bool,
    restart: Option<Restart>,
    /// The music's beats minus the box's: whole bars the music jumped by
    /// within one run (`carried`). Segments are in the box's beats.
    offset: f64,
}

/// What a step of `gap` quarter notes from where the block should begin
/// does to the run: `Some(bars)` = it goes on, the box's beats moving by
/// `bars` (whole bars; 0 for a small nudge); `None` = a new run.
pub fn carried(gap: f64, bar: f64) -> Option<f64> {
    if !gap.is_finite() {
        return None;
    }
    if gap.abs() <= NUDGE_BEATS {
        return Some(0.0);
    }
    let bars = (gap / bar).round() * bar;
    ((gap - bars).abs() <= BARS_SLACK).then_some(bars)
}

fn tempo120(bpm: f64) -> u16 {
    (bpm * 120.0).round().clamp(TEMPO120_MIN, TEMPO120_MAX) as u16
}

fn bar_of(t: &Time) -> f64 {
    if t.bar_beats.is_finite() {
        t.bar_beats.max(0.25)
    } else {
        4.0
    }
}

impl Clock {
    /// Runs are numbered from `first` (a time stamp), so that a new clock
    /// never repeats an old one's number.
    pub fn new(first: u64) -> Self {
        Self {
            run: first,
            ..Self::default()
        }
    }

    /// The block of `frames` at `t`, whose first frame is heard with ring
    /// frame `frame`; `ratio` = ring frames per output frame.
    pub fn block(
        &mut self,
        t: &Time,
        frames: usize,
        frame: f64,
        ratio: f64,
        out_rate: f64,
    ) -> Segment {
        let sane = t.bpm.is_finite() && t.bpm > 0.0 && t.beats.is_finite();
        let t = &if sane {
            *t
        } else {
            Time {
                playing: false,
                bpm: 120.0,
                beats: 0.0,
                ..*t
            }
        };
        let per_frame = t.bpm / 60.0 / out_rate;
        let bar = bar_of(t);
        let long = frames as f64 * per_frame;
        if t.playing {
            let ahead = LOOP_AHEAD_FRAMES * per_frame / ratio;
            let gap = self.next.map(|n| t.beats - n);
            self.gap = gap.unwrap_or(f64::NAN);
            let run = self.run;
            self.step = match gap {
                Some(g) if g.abs() <= SAME => {
                    self.plan_restart(t, bar, ahead);
                    Step::Steady
                }
                Some(g) if self.predicted.is_none() && carried(g, bar).is_some() => {
                    // a nudge or whole bars: the box plays on in its run
                    let bars = carried(g, bar).unwrap_or(0.0);
                    self.offset += bars;
                    if let Some(r) = &mut self.restart {
                        r.beat += bars;
                    }
                    self.plan_restart(t, bar, ahead);
                    if bars == 0.0 { Step::Nudge } else { Step::Bars }
                }
                _ => {
                    // a start or a jump is a fresh start already
                    let start = self.next.is_none();
                    self.drop_restart();
                    let kept = self.begin_run(t, bar, long);
                    match (start, kept) {
                        (true, _) => Step::Start,
                        (false, true) => Step::Loop,
                        (false, false) => Step::Jump,
                    }
                }
            };
            if self.run != run && matches!(self.step, Step::Steady | Step::Nudge | Step::Bars) {
                self.step = Step::Resync;
            }
            self.next = Some(t.beats + long);
        } else {
            self.next = None;
            self.drop_prediction();
            self.drop_restart();
            (self.step, self.gap) = (Step::Stopped, f64::NAN);
        }
        Segment {
            frame,
            beats: t.beats - self.offset,
            beats_per_frame: per_frame / ratio,
            tempo120: tempo120(t.bpm),
            run: if t.playing { self.run } else { 0 },
            start_beat: self.start_beat,
            bar_beats: bar,
        }
    }

    /// What the last block did to the run, and its gap (quarter notes
    /// from where it should have begun; NaN without one).
    pub fn step(&self) -> (Step, f64) {
        (self.step, self.gap)
    }

    /// The music's beats minus the box's: the whole bars carried within
    /// this run.
    pub fn carried_beats(&self) -> f64 {
        self.offset
    }

    /// Forgets where the next block should begin: the next playing block
    /// starts a run (the box was let go meanwhile).
    pub fn lose_place(&mut self) {
        self.next = None;
    }

    /// Starts the pattern again from the top (a resync): on the first bar
    /// line at least `LOOP_AHEAD_FRAMES` ahead, announced as a loop's jump
    /// is (`restart_ahead`), so the box plays on until then and comes in on
    /// time. Nothing while stopped.
    pub fn restart(&mut self) {
        self.restart_wanted = true;
    }

    /// A resync asked for gets its bar line (`ahead`: the quarter notes of
    /// `LOOP_AHEAD_FRAMES`); a planned one takes over once its bar line is
    /// reached.
    fn plan_restart(&mut self, t: &Time, bar: f64, ahead: f64) {
        if std::mem::take(&mut self.restart_wanted) && self.restart.is_none() {
            let zero = t.bar_start.unwrap_or(0.0);
            let beat = zero + ((t.beats + ahead - zero) / bar).ceil() * bar;
            let run = self.predicted.map_or(self.run, |p| p.run.max(self.run)) + 1;
            self.restart = Some(Restart { beat, run });
        }
        if let Some(r) = self.restart.filter(|r| t.beats + SAME >= r.beat) {
            (self.run, self.start_beat, self.restart) = (r.run, r.beat - self.offset, None);
        }
    }

    /// A resync no longer wanted: its run number is never used again.
    fn drop_restart(&mut self) {
        self.restart_wanted = false;
        if let Some(r) = self.restart.take() {
            self.run = self.run.max(r.run);
        }
    }

    /// The segment of a planned resync, pushed after the block's own
    /// segment every block until its bar line (`block`'s arguments, after
    /// `block`): the pattern's top at that bar line, with its run.
    pub fn restart_ahead(
        &self,
        t: &Time,
        frame: f64,
        ratio: f64,
        out_rate: f64,
    ) -> Option<Segment> {
        let r = self.restart.filter(|r| t.playing && t.beats < r.beat)?;
        let per_frame = t.bpm / 60.0 / out_rate;
        Some(Segment {
            frame: frame + (r.beat - t.beats) / per_frame * ratio,
            beats: r.beat - self.offset,
            beats_per_frame: per_frame / ratio,
            tempo120: tempo120(t.bpm),
            run: r.run,
            start_beat: r.beat - self.offset,
            bar_beats: bar_of(t),
        })
    }

    /// A start or a jump: the announced loop jump keeps its run, anything
    /// else gets a new one and starts on a bar line. True = the announced
    /// loop's jump.
    fn begin_run(&mut self, t: &Time, bar: f64, long: f64) -> bool {
        match self.predicted.take() {
            Some(p) if self.next.is_some() && (t.beats - p.loop_start).abs() <= long + SAME => {
                (self.run, self.start_beat) = (p.run, p.loop_start - self.offset);
                true
            }
            p => {
                self.offset = 0.0;
                self.run = p.map_or(self.run, |p| p.run) + 1;
                let zero = t.bar_start.unwrap_or(0.0);
                let last = zero + ((t.beats + BAR_SAME - zero) / bar).floor() * bar;
                // A jump inside the block before this one: its bar line is
                // just behind, and still to be heard.
                self.start_beat = if t.beats - last <= long + SAME {
                    last
                } else {
                    last + bar
                };
                false
            }
        }
    }

    /// A prediction no longer wanted: its run number is never used again.
    fn drop_prediction(&mut self) {
        if let Some(p) = self.predicted.take() {
            self.run = self.run.max(p.run);
        }
    }

    /// The segment of the loop's jump, when it comes within
    /// `LOOP_AHEAD_FRAMES` of this block (`block`'s arguments, after
    /// `block`). Pushed after the block's own segment, every block until the
    /// jump. Only for a loop that starts on a bar line; any other jump comes
    /// in on the next bar.
    pub fn loop_ahead(
        &mut self,
        t: &Time,
        frame: f64,
        ratio: f64,
        out_rate: f64,
    ) -> Option<Segment> {
        let sane = t.playing && t.bpm.is_finite() && t.bpm > 0.0 && t.beats.is_finite();
        let per_frame = t.bpm / 60.0 / out_rate;
        let bar = bar_of(t);
        let zero = t.bar_start.unwrap_or(0.0);
        let wanted = t.loop_beats.filter(|(s, e)| {
            let phase = (s - zero) / bar;
            let on_bar = (phase - phase.round()).abs() * bar <= SAME;
            sane && e - s > SAME
                && on_bar
                && *e > t.beats
                && (e - t.beats) / per_frame * ratio <= LOOP_AHEAD_FRAMES
        });
        let Some((s, e)) = wanted else {
            if !t.playing || t.loop_beats.is_none() {
                self.drop_prediction();
            }
            return None;
        };
        if self
            .predicted
            .is_some_and(|p| (p.loop_start - s).abs() > SAME)
        {
            self.drop_prediction();
        }
        let next_run = self.run + 1;
        let run = self
            .predicted
            .get_or_insert(Predicted {
                loop_start: s,
                run: next_run,
            })
            .run;
        Some(Segment {
            frame: frame + (e - t.beats) / per_frame * ratio,
            beats: s - self.offset,
            beats_per_frame: per_frame / ratio,
            tempo120: tempo120(t.bpm),
            run,
            start_beat: s - self.offset,
            bar_beats: bar,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(beats: f64) -> Time {
        Time {
            playing: true,
            bpm: 120.0,
            beats,
            bar_start: None,
            bar_beats: 4.0,
            loop_beats: None,
        }
    }

    /// 480 frames at 120 BPM and 48 kHz = 0.02 quarter notes.
    fn give(c: &mut Clock, t: Time) -> Segment {
        c.block(&t, 480, 1_000.5, 1.0, 48_000.0)
    }

    #[test]
    fn one_run_as_long_as_nothing_jumps() {
        let mut c = Clock::new(10);
        assert_eq!(
            give(
                &mut c,
                Time {
                    playing: false,
                    ..at(3.0)
                }
            )
            .run,
            0
        );
        let a = give(&mut c, at(4.0));
        assert_eq!(
            (a.run, a.start_beat, a.tempo120, a.frame),
            (11, 4.0, 14_400, 1_000.5)
        );
        assert_eq!(give(&mut c, at(4.02)).run, 11);
        assert_eq!(give(&mut c, at(4.040_000_1)).run, 11, "rounding is no jump");
        let j = give(&mut c, at(8.01));
        assert_eq!((j.run, j.start_beat), (12, 8.0), "the bar line just passed");
        let stop = Time {
            playing: false,
            ..at(8.03)
        };
        assert_eq!(give(&mut c, stop).run, 0);
        assert_eq!(give(&mut c, at(8.03)).run, 13, "started again");
    }

    #[test]
    fn a_restart_is_announced_and_the_pattern_starts_again_on_its_bar_line() {
        let mut c = Clock::new(10);
        let a = give(&mut c, at(4.0));
        give(&mut c, at(4.02));
        c.restart();
        // 9,600 frames = 0.4 quarter notes ahead: from 5.3, bar 8
        c.next = Some(5.3);
        let r = give(&mut c, at(5.3));
        assert_eq!((r.run, r.start_beat), (a.run, 4.0), "the box plays on");
        let ahead = c.restart_ahead(&at(5.3), 1_000.5, 1.0, 48_000.0).unwrap();
        assert_eq!(
            (ahead.run, ahead.beats, ahead.start_beat),
            (a.run + 1, 8.0, 8.0)
        );
        assert!((ahead.frame - (1_000.5 + 2.7 * 24_000.0)).abs() < 1e-6);
        c.next = Some(7.99);
        give(&mut c, at(7.99));
        assert!(c.restart_ahead(&at(7.99), 0.0, 1.0, 48_000.0).is_some());
        let top = give(&mut c, at(8.01));
        assert_eq!((top.run, top.start_beat), (a.run + 1, 8.0), "taken over");
        assert_eq!(c.restart_ahead(&at(8.01), 0.0, 1.0, 48_000.0), None);
        assert_eq!(give(&mut c, at(8.03)).run, top.run, "one restart only");
        // too near a bar line: the next one
        c.restart();
        c.next = Some(11.8);
        give(&mut c, at(11.8));
        let far = c.restart_ahead(&at(11.8), 0.0, 1.0, 48_000.0).unwrap();
        assert_eq!(far.beats, 16.0);
        // a stop drops it, and its number is never used again
        let stopped = Time {
            playing: false,
            ..at(12.0)
        };
        assert_eq!(give(&mut c, stopped).run, 0);
        assert_eq!(c.restart_ahead(&at(12.0), 0.0, 1.0, 48_000.0), None);
        c.restart();
        assert_eq!(give(&mut c, stopped).run, 0, "stopped: nothing starts");
        let again = give(&mut c, at(12.0));
        assert_eq!(again.run, far.run + 1);
        assert_eq!(
            c.restart_ahead(&at(12.0), 0.0, 1.0, 48_000.0),
            None,
            "a start is fresh already"
        );
    }

    #[test]
    fn each_block_says_what_it_did_to_the_run() {
        let mut c = Clock::new(10);
        give(&mut c, at(4.0));
        assert_eq!(c.step().0, Step::Start);
        give(&mut c, at(4.02));
        assert_eq!(c.step(), (Step::Steady, 0.0));
        give(&mut c, at(4.05));
        let (step, gap) = c.step();
        assert_eq!(step, Step::Nudge);
        assert!((gap - 0.01).abs() < 1e-9, "{gap}");
        give(&mut c, at(4.07 - 16.0));
        assert_eq!(c.step().0, Step::Bars);
        assert!((c.carried_beats() + 16.0).abs() < 1e-9);
        give(&mut c, at(-11.91 + 2.0));
        assert_eq!(c.step().0, Step::Jump);
        // a resync: steady blocks until its bar line, then a resync
        c.restart();
        let mut beat = -9.89;
        let run = give(&mut c, at(beat)).run;
        while c.step().0 == Step::Steady {
            beat += 0.02;
            give(&mut c, at(beat));
        }
        assert_eq!(c.step(), (Step::Resync, c.step().1));
        assert!(c.step().1.abs() < 1e-9, "no gap: {}", c.step().1);
        assert_ne!(give(&mut c, at(beat + 0.02)).run, run);
        give(
            &mut c,
            Time {
                playing: false,
                ..at(0.0)
            },
        );
        assert_eq!(c.step().0, Step::Stopped);
        assert!((0..9).all(|k| Step::from_code(Step::from_code(k).code()) == Step::from_code(k)));
        assert_eq!(Step::from_code(99), Step::Stopped);
    }

    #[test]
    fn music_without_a_tempo_does_not_play() {
        for t in [
            Time {
                bpm: 0.0,
                ..at(4.0)
            },
            Time {
                bpm: -3.0,
                ..at(4.0)
            },
            Time {
                bpm: f64::NAN,
                ..at(4.0)
            },
            at(f64::NAN),
        ] {
            let s = give(&mut Clock::new(0), t);
            assert!(
                s.run == 0 && s.tempo120 == 14_400 && s.beats_per_frame > 0.0,
                "{s:?}"
            );
        }
    }

    #[test]
    fn a_pattern_starts_on_a_bar_line() {
        let start = |t: Time| give(&mut Clock::new(0), t).start_beat;
        assert_eq!(start(at(0.0)), 0.0);
        assert_eq!(start(at(3.999_999_9)), 4.0);
        assert_eq!(start(at(2.5)), 4.0);
        assert_eq!(start(at(-0.5)), 0.0, "a count-in");
        assert_eq!(
            start(Time {
                bar_beats: 3.0,
                bar_start: Some(6.0),
                ..at(7.0)
            }),
            9.0
        );
    }

    #[test]
    fn a_loop_jump_is_announced_ahead_and_keeps_its_run() {
        let mut c = Clock::new(0);
        let lp = |b: f64| Time {
            loop_beats: Some((4.0, 8.0)),
            ..at(b)
        };
        let a = give(&mut c, lp(7.0));
        assert_eq!(
            c.loop_ahead(&lp(7.0), 1_000.0, 1.0, 48_000.0),
            None,
            "not yet"
        );
        // 0.18 quarter notes = 4,320 frames before the loop's end.
        let s = c.loop_ahead(&lp(7.82), 1_000.0, 1.0, 48_000.0).unwrap();
        assert_eq!(
            (s.frame.round(), s.beats, s.start_beat, s.run),
            (5_320.0, 4.0, 4.0, a.run + 1)
        );
        c.next = Some(7.86);
        let j = give(&mut c, lp(4.0));
        assert_eq!((j.run, j.start_beat), (a.run + 1, 4.0), "the run announced");
        let other = give(&mut c, lp(1.0));
        assert_eq!(
            (other.run, other.start_beat),
            (a.run + 2, 4.0),
            "a new run, the next bar"
        );
    }

    #[test]
    fn a_nudge_or_whole_bars_carry_the_run_and_anything_else_starts_one() {
        assert_eq!(carried(0.05, 4.0), Some(0.0), "a nudge");
        assert_eq!(carried(-NUDGE_BEATS, 4.0), Some(0.0));
        assert_eq!(carried(-16.003, 4.0), Some(-16.0), "a loop's wrap");
        assert_eq!(carried(8.01, 4.0), Some(8.0));
        assert_eq!(carried(0.07, 4.0), None, "more than a nudge");
        assert_eq!(carried(2.0, 4.0), None, "half a bar");
        assert_eq!(carried(3.95, 4.0), None, "a bar, but off its line");
        assert_eq!(carried(1.0, 4.0), None, "a beat");
        assert_eq!(carried(f64::NAN, 4.0), None);
    }

    #[test]
    fn a_nudge_keeps_the_run_and_its_beats_as_the_clock_has_them() {
        let mut c = Clock::new(10);
        let a = give(&mut c, at(4.0));
        let n = give(&mut c, at(4.07));
        assert_eq!((n.run, n.start_beat, n.beats), (a.run, 4.0, 4.07));
        let m = give(&mut c, at(4.06));
        assert_eq!((m.run, m.beats), (a.run, 4.06), "back 0.03");
    }

    #[test]
    fn whole_bars_keep_the_run_and_the_box_s_beats_go_on() {
        let mut c = Clock::new(10);
        let first = give(&mut c, at(16.0));
        give(&mut c, at(16.02));
        // back four bars, as a loop's wrap
        let wrap = give(&mut c, at(0.04));
        assert_eq!((wrap.run, wrap.start_beat), (first.run, 16.0));
        assert!((wrap.beats - 16.04).abs() < 1e-9, "{}", wrap.beats);
        // a resync after it: the bar line in the box's beats
        c.restart();
        let resync = give(&mut c, at(0.06));
        assert_eq!(resync.run, first.run);
        let ahead = c.restart_ahead(&at(0.06), 0.0, 1.0, 48_000.0).unwrap();
        assert_eq!(
            (ahead.run, ahead.beats, ahead.start_beat),
            (first.run + 1, 20.0, 20.0)
        );
        assert!((ahead.frame - 3.94 * 24_000.0).abs() < 1e-6);
        c.next = Some(4.0);
        let top = give(&mut c, at(4.0));
        assert_eq!(
            (top.run, top.start_beat, top.beats),
            (first.run + 1, 20.0, 20.0)
        );
        // a jump of half a bar: a new run, in the clock's beats again
        c.next = Some(5.0);
        let half = give(&mut c, at(7.0));
        assert_eq!(
            (half.run, half.start_beat, half.beats),
            (first.run + 2, 8.0, 7.0)
        );
    }

    #[test]
    fn the_tempo_is_kept_within_what_the_dn2_takes() {
        assert_eq!(tempo120(10.0), 3_600);
        assert_eq!(tempo120(500.0), 36_000);
        assert_eq!(tempo120(174.0), 20_880);
    }
}

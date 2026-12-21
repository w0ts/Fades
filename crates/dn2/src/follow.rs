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

#[derive(Debug, Default)]
pub struct Clock {
    run: u64,
    /// Where the next block should begin if nothing jumps.
    next: Option<f64>,
    start_beat: f64,
    predicted: Option<Predicted>,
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
            if self.next.is_none_or(|n| (n - t.beats).abs() > SAME) {
                self.begin_run(t, bar, long);
            }
            self.next = Some(t.beats + long);
        } else {
            self.next = None;
            self.drop_prediction();
        }
        Segment {
            frame,
            beats: t.beats,
            beats_per_frame: per_frame / ratio,
            tempo120: tempo120(t.bpm),
            run: if t.playing { self.run } else { 0 },
            start_beat: self.start_beat,
            bar_beats: bar,
        }
    }

    /// A start or a jump: the announced loop jump keeps its run, anything
    /// else gets a new one and starts on a bar line.
    fn begin_run(&mut self, t: &Time, bar: f64, long: f64) {
        match self.predicted.take() {
            Some(p) if self.next.is_some() && (t.beats - p.loop_start).abs() <= long + SAME => {
                (self.run, self.start_beat) = (p.run, p.loop_start);
            }
            p => {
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
            beats: s,
            beats_per_frame: per_frame / ratio,
            tempo120: tempo120(t.bpm),
            run,
            start_beat: s,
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
    fn the_tempo_is_kept_within_what_the_dn2_takes() {
        assert_eq!(tempo120(10.0), 3_600);
        assert_eq!(tempo120(500.0), 36_000);
        assert_eq!(tempo120(174.0), 20_880);
    }
}

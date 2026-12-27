//! The master clock as an FM-1 takes it: MIDI clock ticks, starts and
//! stops, made from the segments a box deck tells its follower
//! (`fades_dn2::follow`). A start comes one tick ahead of its bar line, so
//! the box is on time; what the box is told is counted in the frames of its
//! own sound.

use fades_dn2::follow::Segment;

const TICK: u8 = 0xF8;
const START: u8 = 0xFA;
const CONTINUE: u8 = 0xFB;
const STOP: u8 = 0xFC;
const POSITION: u8 = 0xF2;
/// Ticks per quarter note.
const PER_BEAT: f64 = 24.0;
/// Ticks per step of a song position (a sixteenth).
const PER_POSITION: i64 = 6;
/// Ticks the box needs before a song position: it reads one only from a
/// clock it follows, and follows one after a few even ticks.
const BEFORE_POSITION: i64 = 8;
/// Two moments this near (ticks) are the same.
const SAME: f64 = 1e-3;

/// Where the box comes in: at this tick, at this song position (0 = the
/// top).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    tick: i64,
    position: i64,
}

#[derive(Debug, Default)]
pub struct Ticker {
    /// The run the ticks follow; `None` = stopped.
    now: Option<Segment>,
    /// A run that takes over at its frame.
    next: Option<Segment>,
    /// The last tick sent, or passed by, of `now`.
    last: i64,
    entry: Option<Entry>,
    /// The start of `entry` (or of `next`) was sent.
    armed: bool,
    running: bool,
    late_starts: u32,
}

fn tick_at(s: &Segment, frame: f64) -> f64 {
    (s.beats + (frame - s.frame) * s.beats_per_frame) * PER_BEAT
}

fn frame_of(s: &Segment, tick: i64) -> f64 {
    s.frame + (tick as f64 / PER_BEAT - s.beats) / s.beats_per_frame
}

fn ticks(beats: f64) -> i64 {
    (beats * PER_BEAT).round() as i64
}

impl Ticker {
    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn late_starts(&self) -> u32 {
        self.late_starts
    }

    /// What the deck told; `poll` sends what comes of it.
    pub fn told(&mut self, s: Segment, send: &mut impl FnMut(&[u8])) {
        let sane = s.beats_per_frame.is_finite() && s.beats_per_frame > 0.0 && s.beats.is_finite();
        if s.run == 0 || !sane {
            self.stop(send);
        } else if self.now.is_some_and(|n| n.run > s.run) {
            // The box is a little ahead of the deck: it is in the next run
            // while the deck still tells the one before.
        } else if self.now.is_some_and(|n| n.run == s.run) {
            self.now = Some(s);
        } else {
            self.next = Some(s);
        }
    }

    /// The box stops, and nothing is followed until the next segment.
    pub fn stop(&mut self, send: &mut impl FnMut(&[u8])) {
        self.halt(send);
        (self.now, self.next) = (None, None);
    }

    fn halt(&mut self, send: &mut impl FnMut(&[u8])) {
        if self.running || self.armed {
            send(&[STOP]);
        }
        (self.running, self.armed, self.entry) = (false, false, None);
    }

    /// Sends what is due once ring frame `frame` is the one a message sent
    /// now is heard at. `tight`: a start that comes late joins at the next
    /// sixteenth, in its place; else it waits for the next bar. The frame
    /// the next message is due at, if any.
    pub fn poll(&mut self, frame: f64, tight: bool, send: &mut impl FnMut(&[u8])) -> Option<f64> {
        loop {
            let over = self.next.filter(|n| n.frame <= frame);
            // What the old run still owes goes first.
            let until = over.map_or(frame, |n| n.frame);
            self.send_ticks(until, send);
            let Some(next) = over else {
                break;
            };
            self.next = None;
            self.take_over(next, frame, tight, send);
        }
        let next = self.next.map(|n| n.frame);
        // A tick at the next run's first is that run's: it waits for it.
        let tick = self
            .now
            .map(|s| frame_of(&s, self.last + 1))
            .filter(|t| *t > frame);
        match (tick, next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn send_ticks(&mut self, until: f64, send: &mut impl FnMut(&[u8])) {
        let Some(now) = self.now else {
            return;
        };
        // The next run's first tick is its own.
        let end = self
            .next
            .map_or(f64::INFINITY, |n| tick_at(&now, n.frame) - 0.5);
        let due = (tick_at(&now, until) + SAME).floor() as i64;
        while self.last < due && ((self.last + 1) as f64) < end {
            self.last += 1;
            send(&[TICK]);
            if self.entry.is_some_and(|e| e.tick == self.last) {
                (self.entry, self.armed, self.running) = (None, false, true);
            }
            self.arm(send);
            // The next run begins with the next tick: its start goes now.
            if self.running && !self.armed && (self.last + 1) as f64 >= end {
                send(&[START]);
                self.armed = true;
            }
        }
    }

    /// The start goes out once its tick is the next one.
    fn arm(&mut self, send: &mut impl FnMut(&[u8])) {
        let Some(e) = self.entry.filter(|e| e.tick == self.last + 1) else {
            return;
        };
        if e.position == 0 {
            send(&[START]);
        } else {
            let p = e.position;
            send(&[POSITION, (p & 0x7F) as u8, (p >> 7 & 0x7F) as u8]);
            send(&[CONTINUE]);
        }
        self.armed = true;
    }

    fn take_over(&mut self, s: Segment, frame: f64, tight: bool, send: &mut impl FnMut(&[u8])) {
        let top = ticks(s.start_beat);
        let before = self.now.replace(s);
        // One tick from the old run's last to the new one's first.
        let joins = before.is_some_and(|b| {
            let gap = (frame_of(&s, top) - frame_of(&b, self.last)) * s.beats_per_frame;
            (0.4..1.6).contains(&(gap * PER_BEAT))
        });
        if self.running && self.armed && joins {
            // Its start went out a tick ago: it goes on without a stop.
            self.last = top - 1;
            self.entry = Some(Entry {
                tick: top,
                position: 0,
            });
            self.send_ticks(frame, send);
            return;
        }
        self.halt(send);
        self.last = (tick_at(&s, frame) + SAME).floor() as i64;
        self.entry = Some(self.entry_at(top, ticks(s.bar_beats).max(1), tight));
        self.arm(send);
    }

    fn entry_at(&mut self, top: i64, bar: i64, tight: bool) -> Entry {
        if top > self.last {
            return Entry {
                tick: top,
                position: 0,
            };
        }
        // Steps of `of` ticks from the top to the first at least `ahead` on.
        let steps = |of: i64, ahead: i64| (self.last + ahead - top + of - 1).div_euclid(of);
        if tight {
            let position = steps(PER_POSITION, BEFORE_POSITION);
            return Entry {
                tick: top + position * PER_POSITION,
                position,
            };
        }
        let tick = top + steps(bar, 1) * bar;
        self.late_starts += 1;
        Entry { tick, position: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 120 BPM at 44.1 kHz: 22,050 frames a beat, 918.75 a tick.
    const BEAT: f64 = 22_050.0;

    fn seg(run: u64, beats: f64, start_beat: f64) -> Segment {
        Segment {
            frame: beats * BEAT,
            beats,
            beats_per_frame: 1.0 / BEAT,
            tempo120: 14_400,
            run,
            start_beat,
            bar_beats: 4.0,
        }
    }

    /// Runs the ticker over `beats` (its music and frames line up), polled
    /// every 40 frames; each message with the beat it went out at.
    fn run(t: &mut Ticker, from: f64, to: f64, tight: bool) -> Vec<(f64, Vec<u8>)> {
        let mut out = Vec::new();
        let mut frame = from * BEAT;
        while frame < to * BEAT {
            t.poll(frame, tight, &mut |m| out.push((frame / BEAT, m.to_vec())));
            frame += 40.0;
        }
        out
    }

    fn tell(t: &mut Ticker, s: Segment) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        t.told(s, &mut |m| out.push(m.to_vec()));
        out
    }

    fn at_of(out: &[(f64, Vec<u8>)], status: u8) -> Vec<f64> {
        out.iter()
            .filter(|(_, m)| m[0] == status)
            .map(|(at, _)| *at)
            .collect()
    }

    #[test]
    fn a_start_comes_a_tick_before_its_bar_line_and_ticks_are_even() {
        let mut t = Ticker::default();
        tell(&mut t, seg(5, 2.5, 4.0));
        let out = run(&mut t, 2.5, 6.0, false);
        let starts = at_of(&out, START);
        assert_eq!(starts.len(), 1);
        assert!((starts[0] - (4.0 - 1.0 / 24.0)).abs() < 0.003, "{starts:?}");
        // the first tick after the start is the bar line's
        let after = out.iter().position(|(_, m)| m[0] == START).unwrap() + 1;
        assert_eq!(out[after].1, [TICK]);
        assert!((out[after].0 - 4.0).abs() < 0.003);
        let beats = at_of(&out, TICK);
        assert_eq!(beats.len(), 83, "ticks 61 to 143");
        for pair in beats.windows(2) {
            assert!((pair[1] - pair[0] - 1.0 / 24.0).abs() < 0.003);
        }
        assert!(t.is_running());
    }

    #[test]
    fn a_stop_goes_out_once() {
        let mut t = Ticker::default();
        tell(&mut t, seg(5, 3.9, 4.0));
        run(&mut t, 3.9, 5.0, false);
        assert_eq!(tell(&mut t, Segment::default()), [[STOP]]);
        assert_eq!(tell(&mut t, Segment::default()).len(), 0);
        assert!(run(&mut t, 5.0, 6.0, false).is_empty(), "silent");
    }

    #[test]
    fn a_late_start_waits_for_the_next_bar_or_joins_in_its_place() {
        let mut t = Ticker::default();
        tell(&mut t, seg(5, 4.1, 4.0));
        let out = run(&mut t, 4.1, 8.5, false);
        assert!((at_of(&out, START)[0] - (8.0 - 1.0 / 24.0)).abs() < 0.003);
        assert_eq!(t.late_starts(), 1);

        let mut t = Ticker::default();
        tell(&mut t, seg(5, 4.1, 4.0));
        let out = run(&mut t, 4.1, 5.0, true);
        assert_eq!(at_of(&out, START).len(), 0);
        let at = out.iter().position(|(_, m)| m[0] == POSITION).unwrap();
        assert_eq!(out[at].1, [POSITION, 2, 0], "the third sixteenth");
        assert!(at >= 7, "enough ticks to be followed: {at}");
        assert_eq!(out[at + 1].1, [CONTINUE]);
        assert_eq!(out[at + 2].1, [TICK]);
        assert!((out[at + 2].0 - 4.5).abs() < 0.003);
    }

    #[test]
    fn a_resync_starts_again_at_its_bar_line_without_a_gap_in_the_ticks() {
        let mut t = Ticker::default();
        tell(&mut t, seg(5, 3.9, 4.0));
        let mut out = run(&mut t, 3.9, 6.0, false);
        // As a deck tells it: every block the run it plays, 40 ms behind
        // the box, and the next one's top until it is there itself.
        let mut beat = 6.0;
        while beat < 9.0 {
            let heard = beat - 0.08;
            if heard < 8.0 {
                tell(&mut t, seg(5, heard, 4.0));
                tell(&mut t, seg(6, 8.0, 8.0));
            } else {
                tell(&mut t, seg(6, heard, 8.0));
            }
            out.extend(run(&mut t, beat, beat + 0.02, false));
            beat += 0.02;
        }
        assert_eq!(at_of(&out, START).len(), 2);
        assert_eq!(at_of(&out, STOP).len(), 0);
        for pair in at_of(&out, TICK).windows(2) {
            assert!((pair[1] - pair[0] - 1.0 / 24.0).abs() < 0.003, "{pair:?}");
        }
        let second = out.iter().rposition(|(_, m)| m[0] == START).unwrap();
        assert!((out[second + 1].0 - 8.0).abs() < 0.003);
    }

    #[test]
    fn a_jump_stops_the_box_and_starts_it_on_the_next_bar_line() {
        let mut t = Ticker::default();
        tell(&mut t, seg(5, 3.9, 4.0));
        run(&mut t, 3.9, 5.0, false);
        // at frame 5 beats the music is at 10.3 now
        let jumped = Segment {
            frame: 5.0 * BEAT,
            ..seg(6, 10.3, 12.0)
        };
        tell(&mut t, jumped);
        let out = run(&mut t, 5.0, 7.0, false);
        assert_eq!(out[0].1, [STOP]);
        let first = out.iter().position(|(_, m)| m[0] == START).unwrap() + 1;
        assert!((out[first].0 - 6.7).abs() < 0.003, "{}", out[first].0);
    }

    #[test]
    fn a_small_correction_sends_every_tick_once() {
        let mut t = Ticker::default();
        tell(&mut t, seg(5, 3.9, 4.0));
        let mut n = at_of(&run(&mut t, 3.9, 5.0, false), TICK).len();
        // forward by a sixteenth of a beat, then back by it
        for beats in [5.0625, 6.0] {
            let frame = if beats > 5.5 { 6.0 } else { 5.0 };
            let moved = Segment {
                frame: frame * BEAT,
                ..seg(5, beats, 4.0)
            };
            tell(&mut t, moved);
            n += at_of(&run(&mut t, frame, frame + 1.0, false), TICK).len();
        }
        // from tick 93 (3.9 beats) to just before 7 beats
        assert_eq!(n, 7 * 24 - 1 - 93);
    }
}

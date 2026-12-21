// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The Digitone II follows the deck: the sync messages in the private bytes
//! of the audio blocks sent to it. The facts this follows:
//! - Every OUT block (7 frames) has 28 private bytes, 4 for each frame. Its
//!   second byte is ff, or 4 × the frame on which a message starts. A
//!   message is 20 words of 4 bytes, one a frame, running on into the next
//!   blocks. A new one may start only in a block that begins after the one
//!   before has ended.
//! - The message's moment is its first frame + 32. Bytes: `ec | flags | u16
//!   BPM × 120 (0 = leave it alone) | ff ff ff ff | u32 phase | i8 frames to
//!   add to the moment | state | u16 count`, then notes (not used here).
//! - Flag 20 = tempo, phase and state are valid. State 1: follow, 2: stop,
//!   3: start the pattern at the moment. State 3 again is no new start:
//!   another state must come between. The phase counts only in state 3.
//! - The phase is how far the music went from the marker before to this
//!   one: 21,600,000 a quarter note. The DN2 corrects itself to it exactly,
//!   so it never drifts.
//! - Flag 40: 35 frames after the moment all channels of the DN2's USB
//!   audio are full scale for 32 frames, then silent for 992. That measures
//!   the round trip.
//! - 100 periods of 32 frames without a message: the DN2 goes back to its
//!   own clock and plays on. State 3 after that is a new start.
//! - In states 2 and 3 the DN2's own PLAY and STOP do nothing, also after
//!   the USB audio has ended: state 0 lets go of it. In state 1 they work.
//!
//! Within these limits, which are kept here: flags 20 (and 40 for the
//! pulse), 30..300 BPM, no offset, messages three periods apart. A tempo
//! sent is written into the DN2's open project in memory: a SAVE there
//! keeps it.

use super::blocks::{FRAMES_PER_BLOCK, IN_CHANNELS, PRIVATE_LEN};
use super::sync_region::SyncRegion;
use crate::follow::{Report, Segment};
use crate::hostsync::SEGMENTS;

/// A quarter note in the DN2's phase.
pub const QUARTER: f64 = 21_600_000.0;
const WORDS: usize = 20;
/// From a message's first frame to its moment.
const MOMENT: i64 = 32;
const PULSE_AFTER: i64 = 35;
const PULSE_FRAMES: u32 = 32 + 992;
/// A message at least every 20 ms; the DN2 gives up after 67 ms.
const EVERY: u64 = 960;
/// Messages nearer than three periods were never tried.
const SPACE: u64 = 96;
/// A restart needs two messages before it: one that may just have gone out, and one of another state.
const LOOK: i64 = 2 * SPACE as i64 + 4 * FRAMES_PER_BLOCK as i64;
/// The old pattern's clock is held back by this many frames just before a restart. Both would tick at the same moment, on the
/// bar, and the DN2 can trip over that: a tick that is still being worked on when the start arrives goes on with the
/// start's cleared counters, and the new pattern runs 1/24 quarter early from its second step on.
/// Measured on the DN2: 7 of 296 restarts wrong without it, 0 of 592 with 24 or 60. The DN2 takes
/// back at most 32 at once.
const HOLD_BACK: f64 = 24.0;
/// The OUT queue was empty this long: with `EVERY` on top, the DN2 may have given up.
const GAVE_UP: u64 = 1_440;
/// Frames of an OUT transfer.
const TRANSFER: u64 = 168;
/// No pulse after this many frames (200 ms, ten round trips): try again, at most `PULSE_TRIES` times, then estimate. The
/// DN2 is silent for that long.
const PULSE_WAIT: u64 = 9_600;
const PULSE_TRIES: u32 = 2;
/// Without the pulse: 3 OUT transfers still queued, the DN2's 16 blocks, half an IN transfer, two periods. Good to a few
/// ms only, and it may differ from one stream to the next.
const ESTIMATED: i64 = 764;
/// No message before this frame of a stream (100 ms): the OUT queue runs evenly by then, and a DN2 that an ended stream held in
/// state 2 or 3 has given up. Then state 0 is sent once if there is no host.
const SETTLED: u64 = 4_800;
/// The deck is gone when its newest segment is this old.
const STALE: f64 = 24_000.0;
/// 30 and 300 BPM.
const SLOWEST: u16 = 3_600;
const FASTEST: u16 = 36_000;
/// A start later than this is reported (1 ms).
const LATE: i64 = 48;
/// How far behind the earliest moment the DN2 can still take a start's bar line may be, and still be the one it
/// starts on (else the next bar): a little lateness is caught up by the next phase. Tight starts reach further.
const REACH: i64 = 128;
/// From the sequencer's step to the first frame of its sound, on top of [`ESTIMATED`]. Measured on the DN2
/// (an FM sound without attack): 2.69..3.02 ms late over six streams without it, 2.92 ms on average.
pub(crate) const SOUND_AFTER: i64 = 140;

/// What the stream may send. `Song` was tried on the DN2, the pulse never.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Allow {
    #[default]
    Off,
    /// Tempo, phase, start and stop.
    Song,
    /// The full-scale pulse that measures the round trip as well. It is in the USB audio until `pulse` takes it out.
    SongAndPulse,
}

/// What an earlier stream left it in.
const UNKNOWN: u8 = 0xff;
const LET_GO: u8 = 0;
const FOLLOW: u8 = 1;
const STOP: u8 = 2;
const START: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// The DN2 is not held to the song (it may still play, see `running`).
    Idle,
    /// `back`: its clock was held back for the start that comes next; nothing corrects it any more.
    Playing {
        run: u64,
        start_beat: f64,
        sent: i64,
        back: bool,
    },
}

#[derive(Debug)]
pub struct Follow {
    allow: Allow,
    segs: [Segment; SEGMENTS],
    /// The ring frame from which each one holds. A jump in the middle of a host block is told at the next block: such a run
    /// holds from its bar line, which is already past there but not yet played.
    from: [f64; SEGMENTS],
    /// Segments taken from the shared memory (the newest is `taken - 1`).
    taken: u64,
    kept_from: u64,
    state: State,
    /// The DN2 plays because we started it. Only then is it stopped: a DN2 playing by itself is left alone.
    running: bool,
    /// It plays `over`'s song, but a stall broke the count: it keeps the tempo until the host starts or jumps again.
    loose: bool,
    /// The state and tempo it was told last.
    held: u8,
    tempo: u16,
    /// The stream is about to end.
    gone: bool,
    /// Runs already stopped or given up.
    over: u64,
    /// First frame of the next OUT block.
    out: u64,
    message: [u8; 4 * WORDS],
    word: usize,
    last: Option<u64>,
    count: u16,
    /// IN ring frame minus OUT frame of the same moment.
    trip: Option<i64>,
    asked: Option<(i64, u64)>,
    tries: u32,
    pulse_left: u32,
    /// See [`REACH`]; the deck's tight starts set more.
    reach: i64,
    report: Report,
}

impl Follow {
    fn empty(allow: Allow) -> Follow {
        Follow {
            allow,
            segs: [Segment::default(); SEGMENTS],
            from: [0.0; SEGMENTS],
            taken: 0,
            kept_from: 0,
            state: State::Idle,
            running: false,
            loose: false,
            held: UNKNOWN,
            tempo: 0,
            gone: false,
            over: 0,
            out: 0,
            message: [0; 4 * WORDS],
            word: WORDS,
            last: None,
            count: 0,
            trip: None,
            asked: None,
            tries: 0,
            pulse_left: 0,
            reach: REACH,
            report: Report {
                allowed: allow != Allow::Off,
                ..Report::default()
            },
        }
    }
}

impl Follow {
    /// Skip what a deck wrote before this stream.
    pub fn new(shm: &SyncRegion, allow: Allow) -> Follow {
        let n = shm.written();
        Follow {
            taken: n,
            kept_from: n,
            ..Follow::empty(allow)
        }
    }

    pub fn report(&self) -> Report {
        self.report
    }

    /// Before the blocks of a transfer.
    pub fn take(&mut self, shm: &SyncRegion) {
        let n = shm.written();
        self.taken = self.taken.max(n.saturating_sub(SEGMENTS as u64 / 2));
        while self.taken < n {
            if let Some(s) = shm.segment(self.taken) {
                self.push(s);
            } else {
                // overwritten meanwhile: what is older is not complete any more
                self.taken += 1;
                self.kept_from = self.taken;
            }
        }
        shm.set_report(&self.report);
        self.set_reach(shm.reach());
    }

    /// Ring frames a start may come late and still keep its bar line (the deck's tight starts); never less than
    /// [`REACH`].
    pub fn set_reach(&mut self, frames: u32) {
        self.reach = i64::from(frames).max(REACH);
    }

    fn push(&mut self, s: Segment) {
        let sane = s.beats_per_frame.is_finite()
            && s.beats_per_frame > 0.0
            && s.frame.is_finite()
            && s.beats.is_finite();
        let s = if sane || s.tempo120 == 0 {
            s
        } else {
            Segment { run: 0, ..s }
        };
        let k = self.taken as usize % SEGMENTS;
        let before = self.at(f64::MAX).map_or(0, |b| b.run);
        self.segs[k] = s;
        let early = s.run != 0 && s.run != before && s.start_beat < s.beats;
        self.from[k] = if early {
            s.frame - (s.beats - s.start_beat) / s.beats_per_frame
        } else {
            s.frame
        };
        self.taken += 1;
        self.kept_from = self
            .kept_from
            .max(self.taken.saturating_sub(SEGMENTS as u64));
    }

    /// The segment that holds at ring frame `f`: the newest one that has begun, else the oldest kept.
    fn at(&self, f: f64) -> Option<Segment> {
        let all = || {
            (self.kept_from..self.taken)
                .rev()
                .map(|n| n as usize % SEGMENTS)
        };
        all()
            .find(|k| self.from[*k] <= f)
            .or_else(|| all().next_back())
            .map(|k| self.segs[k])
    }

    /// The IN stream lost blocks: the ring's frames moved against the DN2's.
    pub fn lost(&mut self, frames: u64) {
        self.trip = self.trip.map(|t| t - frames as i64);
    }

    /// The OUT queue was empty for `frames`: the DN2 filled a gap, so the round trip is another one. Measured again when
    /// nothing plays; until then the old value is the best one there is. After a long gap the DN2 may have given up, and
    /// "start" would start its pattern anew in the middle of the song: only the tempo is kept then.
    pub fn starved(&mut self, frames: u64) {
        if let State::Playing { run, .. } = self.state {
            if frames < GAVE_UP {
                return;
            }
            (self.state, self.over, self.loose) = (State::Idle, run, true);
        }
        (self.trip, self.asked, self.tries) = (None, None, 0);
    }

    /// The stream ends soon. True = the DN2 has to be let go of first: keep sending for a while.
    pub fn leave(&mut self) -> bool {
        self.gone = true;
        matches!(self.held, FOLLOW | STOP | START)
    }

    /// One frame of the DN2's audio at ring frame `n`. True = it must not be heard: a pulse is on its way or there.
    pub fn pulse(&mut self, n: u64, frame: &[f32]) -> bool {
        if self.pulse_left > 0 {
            self.pulse_left -= 1;
            return true;
        }
        if self.allow < Allow::SongAndPulse {
            return false;
        }
        if frame.len() < IN_CHANNELS || frame.iter().any(|v| *v < 0.999_999) {
            return self.asked.is_some();
        }
        // every channel at full scale is a pulse, also one that comes after we gave up on it: never let it through
        self.pulse_left = PULSE_FRAMES - 1;
        if let Some((moment, _)) = self.asked.take() {
            self.trip = Some(n as i64 - moment - PULSE_AFTER + SOUND_AFTER);
            self.report.measured = true;
        }
        true
    }

    /// The next OUT block's private bytes; returns the header's second byte. `newest` = the ring's newest frame.
    pub fn block(&mut self, newest: u64, private: &mut [u8; PRIVATE_LEN]) -> u8 {
        let m = self.out;
        self.out += FRAMES_PER_BLOCK as u64;
        private.fill(0);
        if self.allow == Allow::Off {
            return 0xff;
        }
        let mut mark = 0xff;
        let mut k = 0;
        if self.word >= WORDS {
            let Some(at) = self.decide(m, newest) else {
                return mark;
            };
            (self.word, self.last, k) = (0, Some(m + at as u64), at);
            self.report.playing = self.running;
            mark = (at as u8) << 2;
        }
        while k < FRAMES_PER_BLOCK && self.word < WORDS {
            private[4 * k..4 * k + 4]
                .copy_from_slice(&self.message[4 * self.word..4 * self.word + 4]);
            (self.word, k) = (self.word + 1, k + 1);
        }
        mark
    }

    /// Is there a message to start in the block at OUT frame `m`, and on which of its frames?
    fn decide(&mut self, m: u64, newest: u64) -> Option<usize> {
        if m < SETTLED || self.last.is_some_and(|l| m < l + SPACE) {
            return None;
        }
        let seg = self
            .at(f64::MAX)
            .filter(|s| !self.gone && s.tempo120 > 0 && newest as f64 - s.frame < STALE);
        let Some(seg) = seg else { return self.let_go() };
        let Some(trip) = self.round_trip(m, newest) else {
            return self.before_the_round_trip(m, newest, &seg);
        };
        self.report.round_trip = (m as i64 + trip - newest as i64).max(0) as u32;
        // the ring frame of this block's first possible moment
        let first = m as i64 + MOMENT + trip;
        let now = self.at((first + FRAMES_PER_BLOCK as i64 - 1) as f64)?;
        let tempo = now.tempo120;
        let before = if let State::Playing { run, .. } = self.state {
            run
        } else {
            self.over
        };
        // another run about to start: (its segment, ring frame, beat)
        let coming = |look: i64| {
            let s = self
                .at((first + look) as f64)
                .filter(|s| s.run != 0 && s.run != before)?;
            Some((s, Self::bar(&s, first, self.reach))).filter(|(_, (at, _))| *at <= first + look)
        };
        let (soon, coming) = (
            coming(LOOK + SPACE as i64 + FRAMES_PER_BLOCK as i64).is_some(),
            coming(LOOK),
        );
        match (self.state, coming) {
            (State::Playing { back: true, .. }, None) if soon => None,
            (
                State::Playing {
                    run,
                    start_beat,
                    sent,
                    ..
                },
                None,
            ) if now.run == run => self.correct(m, first, &now, (run, start_beat, sent), soon),
            (State::Playing { run, .. }, None) => {
                self.over = run;
                Some(self.stop(tempo))
            }
            // a new start needs a message of another state before it; the DN2 plays on until then
            (State::Playing { run, .. }, Some(_)) => {
                (self.state, self.over) = (State::Idle, run);
                Some(self.write(0x20, tempo, 0, FOLLOW))
            }
            (State::Idle, Some(_)) if self.held == START => {
                Some(self.write(0x20, tempo, 0, FOLLOW))
            }
            (State::Idle, Some((s, (at, beat)))) => self.start(m, (first, tempo), &s, at, beat),
            (State::Idle, None) if self.running && !(self.loose && now.run == self.over) => {
                Some(self.stop(tempo))
            }
            // not "stop" again and again: the DN2's own PLAY works while the host stands still
            (State::Idle, None) => self
                .due(m, tempo)
                .then(|| self.write(0x20, tempo, 0, FOLLOW)),
        }
    }

    /// No round trip known yet: stop a DN2 we started that the deck
    /// stopped, ask for the pulse, or keep it following.
    fn before_the_round_trip(&mut self, m: u64, newest: u64, seg: &Segment) -> Option<usize> {
        if self.running && seg.run == 0 {
            return Some(self.stop(seg.tempo120));
        }
        // the question itself, then nothing but "follow" until the answer
        if self.asked.is_none() && self.tries < PULSE_TRIES && self.allow == Allow::SongAndPulse {
            self.asked = Some((m as i64 + MOMENT, newest));
            self.tries += 1;
            return Some(self.write(0x60, seg.tempo120, 0, FOLLOW));
        }
        self.due(m, seg.tempo120)
            .then(|| self.write(0x20, seg.tempo120, 0, FOLLOW))
    }

    /// The run the DN2 plays goes on: its phase, held back before a
    /// restart (`back`).
    fn correct(
        &mut self,
        m: u64,
        first: i64,
        now: &Segment,
        (run, start_beat, sent): (u64, f64, i64),
        back: bool,
    ) -> Option<usize> {
        let tempo = now.tempo120;
        if !back && !self.due(m, tempo) {
            return None;
        }
        let here = now.beats + (first as f64 - now.frame) * now.beats_per_frame;
        let phase = ((here - start_beat) * QUARTER).round() as i64;
        let less = if back {
            (HOLD_BACK * now.beats_per_frame * QUARTER) as i64
        } else {
            0
        };
        let step = (phase - sent - less).clamp(i64::from(back), i64::from(i32::MAX));
        self.state = State::Playing {
            run,
            start_beat,
            sent: sent + step,
            back,
        };
        Some(self.write(0x20, tempo, step as u32, START))
    }

    /// A new run starts at ring frame `at`, on `beat`; `tempo` is the
    /// one that holds at the block's first moment `first`.
    fn start(
        &mut self,
        m: u64,
        (first, tempo): (i64, u16),
        s: &Segment,
        at: i64,
        beat: f64,
    ) -> Option<usize> {
        if at >= first + FRAMES_PER_BLOCK as i64 {
            // a message now would be too near the start
            let free = at >= first + (SPACE + FRAMES_PER_BLOCK as u64) as i64;
            return (free && self.due(m, tempo)).then(|| self.write(0x20, tempo, 0, FOLLOW));
        }
        // a little too late is caught up by the next phase; a start on
        // another bar than asked is late too (the two beats are equal
        // exactly when no bar was skipped)
        if (beat - s.start_beat).abs() > 0.0 || at < first - LATE {
            self.report.late_starts += 1;
        }
        let k = (at - first).max(0) as usize;
        self.state = State::Playing {
            run: s.run,
            start_beat: beat,
            sent: 0,
            back: false,
        };
        (self.running, self.loose) = (true, false);
        Some(self.write(0x20, s.tempo120, 0, START) + k)
    }

    fn stop(&mut self, tempo120: u16) -> usize {
        (self.state, self.running, self.loose) = (State::Idle, false, false);
        self.write(0x20, tempo120, 0, STOP)
    }

    /// No host any more. Gone in the middle of a song: the DN2 stops first. Switched off by the person: it plays on by itself.
    fn let_go(&mut self) -> Option<usize> {
        let switched_off = !self.gone && self.at(f64::MAX).is_some_and(|s| s.tempo120 == 0);
        if self.running && !switched_off {
            return Some(self.stop(self.tempo));
        }
        (self.state, self.running, self.loose) = (State::Idle, false, false);
        (self.held != LET_GO).then(|| self.write(0x20, 0, 0, LET_GO))
    }

    fn due(&self, m: u64, tempo120: u16) -> bool {
        self.last.is_none_or(|l| m >= l + EVERY) || tempo120.clamp(SLOWEST, FASTEST) != self.tempo
    }

    /// `None` while the pulse is awaited.
    fn round_trip(&mut self, m: u64, newest: u64) -> Option<i64> {
        if self.trip.is_none() {
            if let Some((_, since)) = self.asked {
                if newest - since < PULSE_WAIT {
                    return None;
                }
                self.asked = None;
            }
            let no_pulse = self.tries >= PULSE_TRIES || self.allow < Allow::SongAndPulse;
            if no_pulse && m.is_multiple_of(TRANSFER) {
                self.report.measured = false;
                self.trip = Some(newest as i64 - m as i64 + ESTIMATED + SOUND_AFTER);
            }
        }
        self.trip
    }

    /// The bar line this run starts on: the first one that can still be reached, `reach` late at most. (ring frame,
    /// beat)
    fn bar(s: &Segment, first: i64, reach: i64) -> (i64, f64) {
        let frame = |beat: f64| (s.frame + (beat - s.beats) / s.beats_per_frame).round() as i64;
        let mut beat = s.start_beat;
        if frame(beat) < first - reach {
            let here = s.beats + (first as f64 - s.frame) * s.beats_per_frame;
            let bar = s.bar_beats.max(0.25);
            beat += ((here - beat) / bar).ceil() * bar;
        }
        (frame(beat), beat)
    }

    /// Make the message; it starts on the block's frame 0 unless the caller adds to it.
    fn write(&mut self, flags: u8, tempo120: u16, phase: u32, state: u8) -> usize {
        (self.held, self.tempo) = (
            state,
            if tempo120 == 0 {
                0
            } else {
                tempo120.clamp(SLOWEST, FASTEST)
            },
        );
        self.count = self.count.wrapping_add(1);
        let m = &mut self.message;
        m.fill(0);
        (m[0], m[1]) = (0xec, flags);
        m[2..4].copy_from_slice(&self.tempo.to_be_bytes());
        m[4..8].fill(0xff);
        m[8..12].copy_from_slice(&phase.to_be_bytes());
        m[13] = state;
        m[14..16].copy_from_slice(&self.count.to_be_bytes());
        0
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake_sync::FakeSync;
    use super::*;

    const A: f64 = 1_728.0;

    /// `Follow` against the fake DN2 without any clock: a transfer in, a transfer out, again and again.
    struct Bench {
        f: Follow,
        dn2: FakeSync,
        ring: u64,
        made: Vec<f32>,
        /// Ring frames with a click.
        clicks: Vec<u64>,
        loud: usize,
    }

    impl Bench {
        fn new() -> Bench {
            Bench::with(Allow::SongAndPulse)
        }

        fn with(allow: Allow) -> Bench {
            let mut b = Bench {
                f: Follow::empty(allow),
                dn2: FakeSync::new(16),
                ring: 5_000,
                made: vec![],
                clicks: vec![],
                loud: 0,
            };
            (0..4).for_each(|_| b.send());
            b
        }

        fn send(&mut self) {
            for _ in 0..24 {
                let mut p = [0; PRIVATE_LEN];
                let mark = self.f.block(self.ring, &mut p);
                self.dn2.feed(mark, p);
            }
        }

        /// The DN2 runs on while we send nothing; then the OUT queue is filled again.
        fn stall(&mut self, frames: u64) {
            let mut made = vec![];
            while made.len() < frames as usize * IN_CHANNELS {
                self.dn2.period(&mut made);
            }
            for f in made.as_chunks::<IN_CHANNELS>().0 {
                self.f.pulse(self.ring, f);
                self.ring += 1;
            }
            self.f.starved(frames.saturating_sub(4 * 168));
            (0..(frames / 168).min(4)).for_each(|_| self.send());
        }

        /// `song(newest)` = the segment a deck would give now.
        fn run(&mut self, transfers: usize, mut song: impl FnMut(u64) -> Segment) {
            self.run_all(transfers, |n| [Some(song(n)), None]);
        }

        /// As `run`, with the segments a deck pushes in one block (its own, then one announced ahead).
        fn run_all(&mut self, transfers: usize, mut song: impl FnMut(u64) -> [Option<Segment>; 2]) {
            for _ in 0..transfers {
                while self.made.len() < 168 * IN_CHANNELS {
                    self.dn2.period(&mut self.made);
                }
                for f in self
                    .made
                    .drain(..168 * IN_CHANNELS)
                    .collect::<Vec<_>>()
                    .as_chunks::<IN_CHANNELS>()
                    .0
                {
                    if self.f.pulse(self.ring, f) {
                        self.ring += 1;
                        continue;
                    }
                    if f[0] == super::super::fake_sync::CLICK {
                        self.clicks.push(self.ring);
                    }
                    self.loud += usize::from(f[0] > 0.9);
                    self.ring += 1;
                }
                for s in song(self.ring).into_iter().flatten() {
                    self.f.push(s);
                }
                self.send();
            }
        }
    }

    /// A song that plays from `beats` at ring frame `from`.
    fn song(newest: u64, run: u64, from: f64, beats: f64, bpm: f64) -> Segment {
        let frame = newest as f64 + A;
        let per = bpm / 60.0 / 48_000.0;
        let b = beats + (frame - from) * per;
        Segment {
            frame,
            beats: b,
            beats_per_frame: per,
            tempo120: (bpm * 120.0).round() as u16,
            run,
            start_beat: (beats / 4.0).ceil() * 4.0,
            bar_beats: 4.0,
        }
    }

    fn stopped(newest: u64, bpm: f64) -> Segment {
        Segment {
            run: 0,
            ..song(newest, 0, 0.0, 0.0, bpm)
        }
    }

    fn near(clicks: &[u64], want: impl Iterator<Item = f64>) {
        assert_ne!(clicks, []);
        for (c, w) in clicks.iter().zip(want) {
            assert!((*c as f64 - w).abs() <= 1.5, "click at {c}, wanted {w}");
        }
    }

    #[test]
    fn the_first_beat_and_every_other_one_is_on_its_frame() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        assert!(
            b.f.report().measured && b.loud == 0,
            "{:?}, {} loud frames",
            b.f.report(),
            b.loud
        );
        assert_eq!(b.clicks, [] as [u64; 0]);
        let from = b.ring as f64 + A + 40.3;
        // ten minutes, at a tempo that fits neither the frames nor the DN2's steps
        let bpm = 127.3;
        b.run(600 * 48_000 / 168, |n| {
            if n as f64 + A < from {
                stopped(n, bpm)
            } else {
                song(n, 1, from, 0.0, bpm)
            }
        });
        assert!(b.clicks.len() > 1_270);
        near(
            &b.clicks,
            (0..).map(|k| from + f64::from(k) * 60.0 / bpm * 48_000.0),
        );
        assert_eq!(
            (b.dn2.bad, b.dn2.starts, b.f.report().late_starts),
            (0, 1, 0)
        );
        b.clicks.clear();
        b.run(20, |n| stopped(n, bpm));
        b.clicks.clear();
        b.run(600, |n| stopped(n, bpm));
        assert!(b.clicks.is_empty(), "stopped");
        assert_eq!(
            (b.dn2.state, b.dn2.bad),
            (1, 0),
            "its own PLAY works while the host stands still"
        );
    }

    #[test]
    fn switched_off_it_sends_nothing_and_without_the_pulse_it_estimates() {
        let mut b = Bench::with(Allow::Off);
        b.run(400, |n| song(n, 1, 8_000.0, 0.0, 120.0));
        assert_eq!(
            (b.dn2.messages, b.clicks.len(), b.loud, b.f.report().allowed),
            (0, 0, 0, false)
        );
        let mut b = Bench::with(Allow::Song);
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 + A;
        b.run(1_200, |n| song(n, 1, from, 0.0, 120.0));
        assert!(b.loud == 0 && !b.f.report().measured && b.dn2.starts == 1);
        let off: Vec<f64> = b
            .clicks
            .iter()
            .enumerate()
            .map(|(k, c)| *c as f64 - from - k as f64 * 24_000.0)
            .collect();
        // this bench hands blocks over without any transfer time (616 frames in all), so
        // the offset only has to stay within the 5 ms that an estimate is good for; what counts is that it never moves
        assert!(
            off.len() > 6
                && off
                    .iter()
                    .all(|o| o.abs() < 240.0 && (o - off[0]).abs() <= 1.5),
            "one steady offset: {off:?}"
        );
    }

    #[test]
    fn a_pulse_is_never_heard_not_even_one_that_comes_too_late() {
        let (full, music) = ([1.0; IN_CHANNELS], [0.3; IN_CHANNELS]);
        let mut f = Follow::empty(Allow::SongAndPulse);
        assert!(!f.pulse(0, &music));
        f.push(stopped(0, 120.0));
        let ask = |f: &mut Follow, newest: u64| {
            let mut p = [0; PRIVATE_LEN];
            (0..720).for_each(|_| _ = f.block(newest, &mut p));
        };
        ask(&mut f, 0);
        assert!(
            f.asked.is_some() && f.pulse(1, &music),
            "silent while the pulse is awaited"
        );
        for k in 1..=u64::from(PULSE_TRIES) {
            f.push(stopped(k * PULSE_WAIT, 120.0));
            ask(&mut f, k * PULSE_WAIT);
        }
        assert!(
            f.asked.is_none() && !f.pulse(20_000, &music),
            "given up: the DN2 is heard again"
        );
        assert!(
            (0..u64::from(PULSE_FRAMES))
                .all(|k| f.pulse(20_001 + k, if k < 32 { &full } else { &music }))
        );
        assert!(!f.pulse(30_000, &music) && !f.report.measured);
    }

    #[test]
    fn a_start_between_two_bars_waits_for_the_bar() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 + A;
        b.run(1_200, |n| song(n, 1, from, 2.5, 120.0)); // bar 2 is beat 4: 1.5 beats later
        near(
            &b.clicks,
            (0..).map(|k| from + (1.5 + f64::from(k)) * 24_000.0),
        );
    }

    #[test]
    fn a_loop_starts_the_pattern_again_on_its_bar() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 + A;
        let bar = 96_000.0;
        // two bars, over and over
        b.run(4 * 96_000 * 2 / 168, |n| {
            let k = ((n as f64 + A - from) / (2.0 * bar)).floor();
            song(n, 1 + k as u64, from + k * 2.0 * bar, 8.0, 120.0)
        });
        assert!(
            b.dn2.starts >= 3 && b.dn2.bad == 0,
            "{} starts, {} bad",
            b.dn2.starts,
            b.dn2.bad
        );
        near(&b.clicks, (0..).map(|k| from + f64::from(k) * 24_000.0));
        // the old clock's tick comes after the restart, never with it
        assert_eq!(b.dn2.old_clock.len() as u64, b.dn2.starts - 1);
        assert!(
            b.dn2
                .old_clock
                .iter()
                .all(|late| (HOLD_BACK as i64 - 2..=HOLD_BACK as i64 + 2).contains(late)),
            "{:?}",
            b.dn2.old_clock
        );
    }

    #[test]
    fn a_tempo_change_is_followed_without_losing_a_frame() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 + A;
        let turn = from + 8.0 * 24_000.0;
        b.run(2_400, |n| {
            if n as f64 + A < turn {
                song(n, 1, from, 0.0, 120.0)
            } else {
                Segment {
                    start_beat: 0.0,
                    ..song(n, 1, turn, 8.0, 90.0)
                }
            }
        });
        assert!(b.clicks.len() > 14);
        // the DN2 hears of the new tempo with the next message: the beat at the jump itself may be SPACE x 1/4 late
        let at_turn = b.clicks.remove(8) as f64 - turn;
        assert!(at_turn.abs() <= SPACE as f64 / 4.0 + 1.5, "{at_turn}");
        near(
            &b.clicks,
            (0..).map(|k| {
                if k < 8 {
                    from + f64::from(k) * 24_000.0
                } else {
                    turn + f64::from(k - 7) * 32_000.0
                }
            }),
        );
    }

    #[test]
    fn a_host_that_is_gone_stops_the_dn2_and_one_that_lets_go_does_not() {
        for (release, plays_on) in [(false, false), (true, true)] {
            let mut b = Bench::new();
            b.run(60, |n| stopped(n, 120.0));
            let from = b.ring as f64 + A;
            b.run(600, |n| song(n, 1, from, 0.0, 120.0));
            let last = song(b.ring, 1, from, 0.0, 120.0);
            let end = if release {
                Segment {
                    tempo120: 0,
                    ..last
                }
            } else {
                last
            };
            b.run(400, |_| end);
            b.clicks.clear();
            let sent = b.dn2.messages;
            b.run(600, |_| end);
            assert_eq!(b.dn2.messages, sent, "nothing more is sent");
            assert_eq!(!b.clicks.is_empty(), plays_on);
            assert_eq!(
                (b.dn2.state, b.dn2.bad),
                (0, 0),
                "its own PLAY and STOP work again"
            );
        }
    }

    #[test]
    fn the_end_of_the_stream_lets_go_of_the_dn2() {
        for playing in [true, false] {
            let mut b = Bench::new();
            b.run(60, |n| stopped(n, 120.0));
            let from = b.ring as f64 + A;
            b.run(600, |n| {
                if playing {
                    song(n, 1, from, 0.0, 120.0)
                } else {
                    stopped(n, 120.0)
                }
            });
            assert_eq!(b.dn2.state, if playing { 3 } else { 1 });
            assert!(b.f.leave());
            // the pipe goes on for 60 ms, and the host is still there
            b.run(17, |n| song(n, 1, from, 0.0, 120.0));
            assert_eq!((b.dn2.state, b.dn2.bad, b.f.running), (0, 0, false));
            b.clicks.clear();
            b.run(600, |n| song(n, 1, from, 0.0, 120.0));
            assert_eq!(b.clicks, [] as [u64; 0]);
        }
        assert!(
            !Follow::empty(Allow::SongAndPulse).leave(),
            "never held: nothing to wait for"
        );
    }

    #[test]
    fn after_a_long_stall_the_pattern_is_not_started_again_in_the_middle() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 + A;
        b.run(600, |n| song(n, 1, from, 0.0, 120.0));
        b.stall(9_600);
        b.clicks.clear();
        b.run(1_200, |n| song(n, 1, from, 0.0, 120.0));
        assert_eq!((b.dn2.starts, b.dn2.bad, b.dn2.state), (1, 0, 1));
        assert!(b.clicks.len() > 6, "it plays on");
        // the next start is exact again
        b.run(60, |n| stopped(n, 120.0));
        b.clicks.clear();
        b.run(60, |n| stopped(n, 120.0));
        assert!(b.clicks.is_empty(), "and stops with the host");
        let again = b.ring as f64 + A;
        b.run(1_200, |n| song(n, 2, again, 0.0, 120.0));
        near(&b.clicks, (0..).map(|k| again + f64::from(k) * 24_000.0));
    }

    /// Whatever the host does, no message leaves what was run on the DN2's real code.
    #[test]
    fn a_wild_host_never_gets_past_the_limits() {
        let mut b = Bench::new();
        let mut r = 1u64;
        let mut s = stopped(0, 120.0);
        for k in 0..6_000u64 {
            r = r
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let pick = (r >> 33) % 100;
            b.run(1 + (r >> 50) as usize % 4, |n| {
                let frame = n as f64 + A;
                let beats = s.beats + (frame - s.frame) * s.beats_per_frame;
                s = match pick {
                    0..5 => Segment {
                        run: k + 1,
                        start_beat: ((r >> 40) % 64) as f64,
                        beats: ((r >> 40) % 64) as f64 + 0.01,
                        frame,
                        ..s
                    },
                    5..8 => Segment {
                        run: 0,
                        frame,
                        beats,
                        ..s
                    },
                    8..16 => Segment {
                        tempo120: (r >> 20) as u16,
                        beats_per_frame: f64::from(((r >> 20) as u16).max(1))
                            / 120.0
                            / 60.0
                            / 48_000.0,
                        frame,
                        beats,
                        ..s
                    },
                    _ => Segment { frame, beats, ..s },
                };
                s
            });
            if pick == 99 {
                b.stall(168 * (1 + (r >> 45) % 40));
            }
        }
        assert!(
            b.dn2.messages > 3_000 && b.dn2.starts > 20,
            "{} messages, {} starts",
            b.dn2.messages,
            b.dn2.starts
        );
        assert_eq!(b.dn2.bad, 0);
    }

    #[test]
    fn a_start_that_comes_too_late_waits_for_the_next_bar() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 - 2_000.0;
        b.run(1_500, |n| song(n, 1, from, 0.0, 120.0));
        near(
            &b.clicks,
            (0..).map(|k| from + (4.0 + f64::from(k)) * 24_000.0),
        );
        assert_eq!(b.f.report().late_starts, 1);
    }

    #[test]
    fn with_tight_starts_a_start_a_little_late_keeps_its_bar() {
        let mut b = Bench::new();
        b.run(60, |n| stopped(n, 120.0));
        let mut plain = Bench::new();
        plain.run(60, |n| stopped(n, 120.0));
        let late = plain.ring as f64 + A - 1_000.0;
        plain.run(1_500, |n| song(n, 1, late, 0.0, 120.0));
        assert!(
            plain.clicks[0] as f64 > late + 3.5 * 24_000.0,
            "without them it waits for the next bar"
        );
        b.f.set_reach(tight_reach());
        // 1,000 frames (21 ms) behind the first moment the DN2 can take.
        let from = b.ring as f64 + A - 1_000.0;
        b.run(1_500, |n| song(n, 1, from, 0.0, 120.0));
        let first = b.clicks[0] as f64;
        assert!(
            first < from + 2.0 * 24_000.0,
            "bar 0 kept, not the next: {first}"
        );
        assert_eq!(b.f.report().late_starts, 1, "it came late");
        // From the next phase on the DN2 is back on the grid.
        near(
            &b.clicks[4..],
            (4..).map(|k| from + f64::from(k) * 24_000.0),
        );
    }

    /// The bench's ring frame of the fake DN2's own frame `t`.
    const FAKE_TO_RING: i64 = 5_000;

    /// A song from `from` as a deck's clock gives it, resynced once when the heard beat passes `press`: the
    /// bench, the ring frames of the pattern's tops, `from`.
    fn resynced(reach: Option<u32>, press: f64) -> (Bench, Vec<f64>, f64) {
        let mut b = Bench::new();
        if let Some(r) = reach {
            b.f.set_reach(r);
        }
        b.run(60, |n| stopped(n, 120.0));
        let from = b.ring as f64 + A;
        let mut clock = crate::follow::Clock::new(0);
        let mut pressed = false;
        b.run_all(3_200, |n| {
            let frame = n as f64 + A;
            let t = crate::follow::Time {
                playing: true,
                bpm: 120.0,
                beats: (frame - from) / 24_000.0,
                bar_start: None,
                bar_beats: 4.0,
                loop_beats: None,
            };
            if !pressed && t.beats >= press {
                pressed = true;
                clock.restart();
            }
            let own = clock.block(&t, 168, frame, 1.0, 48_000.0);
            [Some(own), clock.restart_ahead(&t, frame, 1.0, 48_000.0)]
        });
        let tops = b
            .dn2
            .tops
            .iter()
            .map(|t| (t + FAKE_TO_RING) as f64)
            .collect();
        (b, tops, from)
    }

    #[test]
    fn a_resync_starts_the_pattern_again_exactly_on_the_next_bar_and_the_box_plays_on_until_then() {
        // pressed in the middle of bar 2 (beat 9.3); pressed 100 ms before bar 3: too near, bar 4
        for (press, top) in [(9.3, 12.0), (11.8, 16.0)] {
            for reach in [None, Some(tight_reach())] {
                let (b, tops, from) = resynced(reach, press);
                let want = from + top * 24_000.0;
                assert_eq!(tops.len(), 2, "{reach:?}: {tops:?}");
                assert!((tops[0] - from).abs() <= 1.5, "{reach:?}: {tops:?}");
                assert!(
                    (tops[1] - want).abs() <= 1.5,
                    "{reach:?}: the top at {}, wanted {want}",
                    tops[1]
                );
                assert_eq!(
                    (b.dn2.starts, b.dn2.bad, b.f.report().late_starts),
                    (2, 0, 0),
                    "{reach:?}"
                );
                // no beat lost or added around it
                near(&b.clicks, (0..).map(|k| from + f64::from(k) * 24_000.0));
                assert!(b.clicks.len() > 20, "{}", b.clicks.len());
            }
        }
    }

    /// 36 ms of ring frames.
    fn tight_reach() -> u32 {
        (crate::follow::TIGHT_LEAD_MS / 1000.0 * 48_000.0) as u32
    }
}

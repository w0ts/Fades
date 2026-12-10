use super::BAR_BEATS;

pub const TICK: u8 = 0xF8;
pub const START: u8 = 0xFA;
pub const STOP: u8 = 0xFC;

const TICKS_PER_BEAT: f64 = 24.0;
/// A bar's downbeat passed by no more than this still starts the gear on
/// that bar (a deck started on the downbeat).
const DOWNBEAT_SLACK_S: f64 = 0.005;

/// Where a restarted clock sends its START.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StartAt {
    NextBeat,
    /// The next bar; or at once, on a downbeat. The value is the whole
    /// beats to add to the block's beat to count bars from the track's.
    NextBar(f64),
}

#[derive(Debug, Clone, Default)]
pub struct ClockSender {
    send: bool,
    running: bool,
    pending: bool,
    /// The pending START waits for a bar ([`StartAt::NextBar`]'s beats);
    /// `None`: the next beat.
    bar: Option<f64>,
    offset_ms: f64,
    frame: f64,
    start_at: f64,
}

impl ClockSender {
    pub fn set_offset_ms(&mut self, ms: f64) {
        self.offset_ms = ms;
    }

    pub fn set_send(&mut self, on: bool, emit: impl FnMut(f64, u8)) {
        self.send = on;
        if on {
            self.pending = !self.running;
        } else {
            self.stop(emit);
        }
    }

    pub fn resync(&mut self, emit: impl FnMut(f64, u8)) {
        self.stop(emit);
        self.pending = self.send;
    }

    /// Playback starts after silence: STOP now, and the clock on with its
    /// START at `at`.
    pub fn restart(&mut self, at: StartAt, mut emit: impl FnMut(f64, u8)) {
        emit(0.0, STOP);
        self.send = true;
        self.running = false;
        self.pending = true;
        self.bar = match at {
            StartAt::NextBeat => None,
            StartAt::NextBar(shift) => Some(shift),
        };
    }

    fn stop(&mut self, mut emit: impl FnMut(f64, u8)) {
        if self.running {
            emit(0.0, STOP);
        }
        self.running = false;
        self.pending = false;
        self.bar = None;
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn block(
        &mut self,
        bpm: f64,
        beat: f64,
        frames: usize,
        rate: u32,
        mut emit: impl FnMut(f64, u8),
    ) {
        let len = frames as f64;
        if bpm > 0.0 && rate > 0 {
            let rate = f64::from(rate);
            let beat_len = 60.0 * rate / bpm;
            let tick = beat_len / TICKS_PER_BEAT;
            let offset = self.offset_ms * rate / 1000.0;
            let into = beat * beat_len;
            if self.pending {
                match self.bar {
                    None => {
                        let s = (-offset - into).rem_euclid(beat_len);
                        if s > len && s < 3.0 * len {
                            self.begin(s - len, s, &mut emit);
                        }
                    }
                    Some(shift) => {
                        let bar_len = BAR_BEATS * beat_len;
                        // How long ago the bar's first tick was due.
                        let late = (into + shift * beat_len + offset).rem_euclid(bar_len);
                        let s = (bar_len - late).rem_euclid(bar_len);
                        if late <= offset.max(0.0) + DOWNBEAT_SLACK_S * rate {
                            // On the downbeat: START now, with every tick
                            // due since, so the gear counts from it.
                            self.begin(0.0, 1.0, &mut emit);
                            let mut due = 0.0;
                            while due <= late {
                                emit(0.0, TICK);
                                due += tick;
                            }
                        } else if s < 2.0 * len {
                            self.begin((s - len).max(0.0), s, &mut emit);
                        }
                    }
                }
            }
            if self.running {
                let mut at = (-offset - into).rem_euclid(tick);
                while at < len {
                    if self.frame + at >= self.start_at - 0.5 {
                        emit(at, TICK);
                    }
                    at += tick;
                }
            }
        }
        self.frame += len;
    }

    /// START at `at`; the ticks run from `first_tick` (both in this
    /// block's frames).
    fn begin(&mut self, at: f64, first_tick: f64, emit: &mut impl FnMut(f64, u8)) {
        emit(at, START);
        self.running = true;
        self.pending = false;
        self.bar = None;
        self.start_at = self.frame + first_tick;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const BPM: f64 = 120.0;
    const NONE: [(f64, u8); 0] = [];

    fn run(s: &mut ClockSender, beat: f64, frames: usize) -> Vec<(f64, u8)> {
        let mut out = Vec::new();
        s.block(BPM, beat, frames, RATE, |at, b| {
            out.push(((at * 1e3).round() / 1e3, b));
        });
        out
    }

    fn running() -> ClockSender {
        let mut s = ClockSender::default();
        s.set_send(true, |_, _| {});
        let beat = -1_500.0 / 24_000.0;
        assert_eq!(run(&mut s, beat, 1_000), [(500.0, START)]);
        assert_eq!(
            run(&mut s, beat + 1_000.0 / 24_000.0, 1_000),
            [(500.0, TICK)]
        );
        s
    }

    #[test]
    fn start_goes_one_block_ahead_of_the_next_beat() {
        let mut s = ClockSender::default();
        s.set_send(true, |_, _| {});
        let beat = -1_500.0 / 24_000.0;
        assert_eq!(run(&mut s, beat, 1_000), [(500.0, START)]);
        assert!(s.running());
        let next = beat + 1_000.0 / 24_000.0;
        assert_eq!(run(&mut s, next, 1_000), [(500.0, TICK)]);
    }

    #[test]
    fn no_start_when_the_beat_is_too_close_or_far() {
        let mut s = ClockSender::default();
        s.set_send(true, |_, _| {});
        assert_eq!(run(&mut s, -500.0 / 24_000.0, 1_000), NONE);
        assert_eq!(run(&mut s, -5_000.0 / 24_000.0, 1_000), NONE);
        assert!(!s.running());
    }

    #[test]
    fn every_tick_of_the_block_goes_out() {
        let mut s = running();
        let out = run(&mut s, 3.0, 2_500);
        assert_eq!(out, [(0.0, TICK), (1_000.0, TICK), (2_000.0, TICK)]);
        let out = run(&mut s, 3.0 + 0.5 / 24.0, 1_000);
        assert_eq!(out, [(500.0, TICK)]);
    }

    #[test]
    fn a_positive_offset_sends_earlier() {
        let mut s = running();
        s.set_offset_ms(5.0);
        let out = run(&mut s, 3.0, 1_000);
        assert_eq!(out, [(760.0, TICK)]);
    }

    #[test]
    fn off_stops_at_once_and_resync_starts_again() {
        let mut s = running();
        let mut out = Vec::new();
        s.resync(|at, b| out.push((at, b)));
        assert_eq!(out, [(0.0, STOP)]);
        assert_eq!(run(&mut s, 3.0, 1_000), NONE, "waits for a beat");
        assert_eq!(
            run(&mut s, 4.0 - 1_500.0 / 24_000.0, 1_000),
            [(500.0, START)]
        );
        let mut out = Vec::new();
        s.set_send(false, |at, b| out.push((at, b)));
        assert_eq!(out, [(0.0, STOP)]);
        assert_eq!(run(&mut s, 5.0, 1_000), NONE);
    }

    /// Runs `blocks` blocks of 1000 frames from `beat`; what went out, at
    /// frames counted from the first block.
    fn play(s: &mut ClockSender, beat: f64, blocks: u32) -> Vec<(f64, u8)> {
        let mut out = Vec::new();
        for k in 0..blocks {
            let from = f64::from(k) * 1_000.0;
            out.extend(
                run(s, beat + from / 24_000.0, 1_000)
                    .into_iter()
                    .map(|(at, b)| (from + at, b)),
            );
        }
        out
    }

    fn restarted(s: &mut ClockSender, start: StartAt) {
        let mut out = Vec::new();
        s.restart(start, |at, b| out.push((at, b)));
        assert_eq!(out, [(0.0, STOP)]);
    }

    #[test]
    fn a_restart_stops_then_starts_one_block_ahead_of_the_next_bar() {
        let mut s = running();
        restarted(&mut s, StartAt::NextBar(0.0));
        assert!(!s.running());
        // A beat and a half into a bar: its end is 2.5 beats away.
        let out = play(&mut s, 5.5, 63);
        assert_eq!(
            out,
            [
                (59_000.0, START),
                (60_000.0, TICK),
                (61_000.0, TICK),
                (62_000.0, TICK)
            ]
        );
    }

    #[test]
    fn a_restart_on_a_downbeat_starts_at_once() {
        for beat in [8.0, 8.0 + 1e-9, 8.0 - 1e-9] {
            let mut s = ClockSender::default();
            restarted(&mut s, StartAt::NextBar(0.0));
            let out = play(&mut s, beat, 3);
            // A tick a hair before a block's end counts in that block.
            assert_eq!(
                out[..4],
                [(0.0, START), (0.0, TICK), (1_000.0, TICK), (2_000.0, TICK)],
                "{beat}"
            );
        }
    }

    #[test]
    fn a_downbeat_just_missed_by_the_offset_sends_the_ticks_due_since() {
        let mut s = ClockSender::default();
        s.set_offset_ms(30.0);
        restarted(&mut s, StartAt::NextBar(0.0));
        // 1440 frames early: the downbeat's tick and the next are due.
        let out = play(&mut s, 8.0, 3);
        assert_eq!(
            out,
            [
                (0.0, START),
                (0.0, TICK),
                (0.0, TICK),
                (560.0, TICK),
                (1_560.0, TICK),
                (2_560.0, TICK)
            ]
        );
    }

    #[test]
    fn the_bar_is_counted_from_the_tracks_beats() {
        let mut s = ClockSender::default();
        // The track is a beat ahead of the clock: its bar starts where the
        // clock counts 7.
        restarted(&mut s, StartAt::NextBar(1.0));
        let out = play(&mut s, 6.5, 13);
        assert_eq!(out, [(11_000.0, START), (12_000.0, TICK)]);
    }

    #[test]
    fn without_a_bar_a_restart_takes_the_next_beat() {
        let mut s = running();
        restarted(&mut s, StartAt::NextBeat);
        let out = play(&mut s, 5.5, 13);
        assert_eq!(out, [(11_000.0, START), (12_000.0, TICK)]);
    }

    #[test]
    fn on_keeps_a_waiting_bar_and_off_drops_it() {
        let mut s = ClockSender::default();
        restarted(&mut s, StartAt::NextBar(0.0));
        s.set_send(true, |_, _| {});
        assert_eq!(play(&mut s, 5.5, 13), NONE, "still waits for the bar");
        s.set_send(false, |_, _| panic!("nothing to stop"));
        assert_eq!(play(&mut s, 7.5, 13), NONE);
        s.set_send(true, |_, _| {});
        assert_eq!(play(&mut s, 5.5, 13), [(11_000.0, START), (12_000.0, TICK)]);
    }

    #[test]
    fn nothing_without_a_tempo() {
        let mut s = running();
        let mut out = Vec::new();
        s.block(0.0, 3.0, 1_000, RATE, |at, b| out.push((at, b)));
        assert_eq!(out, NONE);
    }
}

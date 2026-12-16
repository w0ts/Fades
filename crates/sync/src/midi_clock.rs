use super::BAR_BEATS;

pub const TICK: u8 = 0xF8;
pub const START: u8 = 0xFA;
pub const STOP: u8 = 0xFC;

const TICKS_PER_BEAT: f64 = 24.0;
/// A bar's downbeat passed by no more than this still starts the gear on
/// that bar (a deck started on the downbeat).
const DOWNBEAT_SLACK_S: f64 = 0.005;
/// The most the ticks run faster or slower than the tempo, as a share of
/// it, while they slide to where they belong. Gear follows that; it does
/// not follow a tick too many or too few.
pub const MAX_SLIDE: f64 = 0.05;
/// How fast the ticks close in on the beat they are off.
const SLIDE_TIME_S: f64 = 0.05;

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
    /// The offset asked for, and the one the ticks are at.
    offset_ms: f64,
    offset_now_ms: f64,
    /// Ticks from the block's start to the next one due. Counted on from
    /// block to block, so that rounding or a beat that steps aside never
    /// loses a tick nor sends one twice.
    until: f64,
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
        if bpm <= 0.0 || rate == 0 {
            return;
        }
        let len = frames as f64;
        let rate = f64::from(rate);
        let beat_len = 60.0 * rate / bpm;
        let tick = beat_len / TICKS_PER_BEAT;
        if !self.running {
            self.offset_now_ms = self.offset_ms;
        }
        let offset = self.offset_now_ms * rate / 1000.0;
        let into = beat * beat_len;
        if self.pending {
            match self.bar {
                None => {
                    let s = (-offset - into).rem_euclid(beat_len);
                    if s > len && s < 3.0 * len {
                        self.begin(s - len, s / tick, &mut emit);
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
                        let due = (late / tick).floor() + 1.0;
                        self.begin(0.0, due - late / tick, &mut emit);
                        for _ in 0..due as usize {
                            emit(0.0, TICK);
                        }
                    } else if s < 2.0 * len {
                        self.begin((s - len).max(0.0), s / tick, &mut emit);
                    }
                }
            }
        }
        if self.running {
            let due = (-offset - into).rem_euclid(tick) / tick;
            self.ticks(due, len, rate, tick, &mut emit);
        }
    }

    /// The block's ticks, `due` being where the beat wants the next one (in
    /// ticks from the block's start, any whole number more or less). They
    /// run at the tempo, a little off it to slide onto `due` and onto a
    /// changed offset.
    fn ticks(&mut self, due: f64, len: f64, rate: f64, tick: f64, emit: &mut impl FnMut(f64, u8)) {
        let most = MAX_SLIDE * len / tick;
        let off = self.until - due;
        let gain = (len / rate / SLIDE_TIME_S).min(1.0);
        let slide = ((off - off.round()) * gain).clamp(-most, most);
        let ms_per_tick = tick * 1000.0 / rate;
        let earlier = ((self.offset_ms - self.offset_now_ms) / ms_per_tick).clamp(-most, most);
        self.offset_now_ms += earlier * ms_per_tick;
        let passed = len / tick + slide + earlier;
        while self.until < passed {
            emit(self.until / passed * len, TICK);
            self.until += 1.0;
        }
        self.until -= passed;
    }

    /// START at `at` (in this block's frames); the first tick is `until`
    /// ticks from the block's start.
    fn begin(&mut self, at: f64, until: f64, emit: &mut impl FnMut(f64, u8)) {
        emit(at, START);
        self.running = true;
        self.pending = false;
        self.bar = None;
        self.until = until;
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
        let out = run(&mut s, 0.5 / 24.0, 2_700);
        assert_eq!(out, [(500.0, TICK), (1_500.0, TICK), (2_500.0, TICK)]);
        let out = run(&mut s, 3.2 / 24.0, 1_000);
        assert_eq!(out, [(800.0, TICK)]);
    }

    /// The gaps between ticks, in ticks of 1000 frames.
    fn gaps(out: &[(f64, u8)]) -> Vec<f64> {
        out.windows(2)
            .map(|t| (t[1].0 - t[0].0) / 1_000.0)
            .collect()
    }

    fn assert_even(out: &[(f64, u8)]) {
        assert!(out.iter().all(|m| m.1 == TICK), "ticks only");
        for gap in gaps(out) {
            assert!((gap - 1.0).abs() < 0.06, "a gap of {gap} ticks");
        }
    }

    #[test]
    fn an_offset_changed_while_running_slides_there_and_no_tick_is_lost() {
        // 30 ms is more than a tick (20.8 ms).
        for ms in [5.0, 30.0, -30.0] {
            let mut s = running();
            s.set_offset_ms(ms);
            let out = play(&mut s, 0.5 / 24.0, 100);
            assert_even(&out);
            let (last, count) = (out[out.len() - 1].0, out.len() as f64);
            // Tick `count` after the beat's own, `ms` before its time.
            let want = 500.0 + (count - 1.0) * 1_000.0 - ms * 48.0;
            assert!((last - want).abs() < 1.0, "{ms} ms: {last} for {want}");
        }
    }

    #[test]
    fn a_tick_on_a_blocks_edge_goes_out_once() {
        // Tempos and blocks that put ticks on the edge of a block over and
        // over, where rounding decides which side they fall on.
        for (rate, frames, bpm) in [
            (44_100, 64, 140.0),
            (44_100, 256, 105.0),
            (48_000, 64, 170.0),
            (48_000, 128, 150.0),
            (48_000, 256, 120.0),
        ] {
            for start in [0.0, -0.7] {
                let mut s = ClockSender::default();
                s.set_send(true, |_, _| {});
                let step = f64::from(frames) * bpm / (60.0 * f64::from(rate));
                let tick = 60.0 * f64::from(rate) / bpm / TICKS_PER_BEAT;
                let (mut beat, mut last) = (start, None::<f64>);
                let blocks = 600 * rate / frames;
                for k in 0..blocks {
                    let from = f64::from(k) * f64::from(frames);
                    s.block(bpm, beat, frames as usize, rate, |at, b| {
                        if b == TICK
                            && let Some(last) = last.replace(from + at)
                        {
                            let gap = (from + at - last) / tick;
                            assert!((gap - 1.0).abs() < 1e-3, "{bpm} BPM: {gap}");
                        }
                    });
                    beat += step;
                }
                assert!(last.is_some());
            }
        }
    }

    #[test]
    fn a_beat_that_steps_aside_is_slid_onto() {
        // A new lead a fraction of a tick off the old one.
        for aside in [0.2, -0.2, 0.45, -0.45] {
            let mut s = running();
            let before = play(&mut s, 0.5 / 24.0, 50);
            let beat = (50.5 + aside) / 24.0;
            let after = play(&mut s, beat, 100);
            assert_even(&before);
            assert_even(&after);
            let across = after[0].0 + 50_000.0 - before[before.len() - 1].0;
            assert!((across / 1_000.0 - 1.0).abs() < 0.06, "{across}");
            let last = (after[after.len() - 1].0 / 1_000.0 + 50.5 + aside).rem_euclid(1.0);
            assert!(last.min(1.0 - last) < 1e-3, "{aside}: {last} off the beat");
        }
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

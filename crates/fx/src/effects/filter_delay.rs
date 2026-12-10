//! Delay (new): a beat-synced stereo delay whose repeats go through a filter
//! in the loop (a 12 dB low cut and high cut), so each repeat is filtered once
//! more than the one before, then a soft saturator that keeps even the
//! longest feedback bounded. PING sends the input to the left line only and
//! crosses the lines, so the repeats alternate left, right, left. FRZ holds
//! what is in the lines.

use fades_dsp::{DelayLine, Smoothed, Svf};

use super::{EffectKind, NOTE_BEATS, delay_mix, pick, stretch};
use crate::{Context, Effect};

/// The longest line: two beats at 30 BPM.
const LINE_S: f64 = 4.0;
/// How long a change of time glides (a tape-like pitch bend, no click).
const GLIDE_S: f64 = 0.08;
const RAMP_S: f64 = 0.02;
const Q: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// FILTER at its centre: the loop's gentle band, a little darker each pass.
const OPEN_LOW_HZ: f64 = 40.0;
const OPEN_HIGH_HZ: f64 = 12_000.0;
/// FILTER at its ends: the high cut down to this (left), the low cut up to
/// this (right).
const DARKEST_HZ: f64 = 600.0;
const THINNEST_HZ: f64 = 2_500.0;
/// The saturator: straight up to KNEE, then bending to CEILING.
const KNEE: f32 = 1.0;
const CEILING: f32 = 2.0;
const FLOOR: f32 = 1e-15;

/// The echo's length in beats for the TIME knob.
pub(crate) fn beats_of(v: f32) -> f64 {
    pick(&NOTE_BEATS, v)
}

/// The loop's low cut and high cut in hertz for the FILTER knob: below the
/// centre the high cut comes down, above it the low cut goes up.
pub(crate) fn cutoffs(v: f32) -> (f64, f64) {
    let v = f64::from(v.clamp(0.0, 1.0));
    if v < 0.5 {
        let t = (0.5 - v) / 0.5;
        (
            OPEN_LOW_HZ,
            OPEN_HIGH_HZ * (DARKEST_HZ / OPEN_HIGH_HZ).powf(t),
        )
    } else {
        let t = (v - 0.5) / 0.5;
        (
            OPEN_LOW_HZ * (THINNEST_HZ / OPEN_LOW_HZ).powf(t),
            OPEN_HIGH_HZ,
        )
    }
}

/// Straight up to `KNEE`, then a smooth bend that never passes `CEILING`.
pub(crate) fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let room = CEILING - KNEE;
    (KNEE + room * ((a - KNEE) / room).tanh()).copysign(x)
}

/// The line feeds for one frame: the input and the echoes fed back, crossed
/// when `ping` (the input then goes into the left line only).
pub(crate) fn feeds(input: [f32; 2], echo: [f32; 2], feedback: f32, ping: bool) -> [f32; 2] {
    if ping {
        [
            f32::midpoint(input[0], input[1]) + feedback * echo[1],
            feedback * echo[0],
        ]
    } else {
        [input[0] + feedback * echo[0], input[1] + feedback * echo[1]]
    }
}

fn flush(x: f32) -> f32 {
    if x.abs() < FLOOR { 0.0 } else { x }
}

#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // (each a button or a state of one)
pub struct FilterDelay {
    rate: f64,
    line: DelayLine,
    low_cut: Svf,
    high_cut: Svf,
    time: Smoothed,
    input: Smoothed,
    dry: Smoothed,
    wet: Smoothed,
    time_knob: f32,
    feedback: f32,
    filter: f32,
    ping: bool,
    freeze: bool,
    active: bool,
    timed: bool,
    decay: f32,
}

const DEFAULTS: [f32; 3] = [0.75, 0.5, 0.5];

impl FilterDelay {
    pub fn new(rate: f64) -> Self {
        let mut d = Self {
            rate,
            line: DelayLine::new((LINE_S * rate) as usize),
            low_cut: Svf::default(),
            high_cut: Svf::default(),
            time: Smoothed::new(1.0, GLIDE_S / 3.0, rate),
            input: Smoothed::new(0.0, RAMP_S / 3.0, rate),
            dry: Smoothed::new(1.0, RAMP_S / 3.0, rate),
            wet: Smoothed::new(0.0, RAMP_S / 3.0, rate),
            time_knob: DEFAULTS[0],
            feedback: DEFAULTS[1],
            filter: DEFAULTS[2],
            ping: false,
            freeze: false,
            active: false,
            timed: false,
            decay: 0.0,
        };
        d.set_filter(DEFAULTS[2]);
        d.set_mix(0.0);
        d
    }

    fn set_filter(&mut self, v: f32) {
        self.filter = v.clamp(0.0, 1.0);
        let (low, high) = cutoffs(self.filter);
        self.low_cut.set(low, Q, self.rate);
        self.high_cut.set(high, Q, self.rate);
    }

    fn set_mix(&mut self, v: f32) {
        let (dry, wet) = delay_mix(v);
        self.dry.set(dry);
        self.wet.set(wet);
    }

    fn samples(&self, bpm: f64) -> f32 {
        let s = beats_of(self.time_knob) * 60.0 / bpm.max(1.0) * self.rate;
        s.clamp(1.0, (self.line.capacity() - 2) as f64) as f32
    }
}

impl Effect for FilterDelay {
    fn kind(&self) -> EffectKind {
        EffectKind::Delay
    }

    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        let samples = self.samples(ctx.bpm);
        if !self.timed {
            self.time = Smoothed::new(samples, GLIDE_S / 3.0, self.rate);
            self.timed = true;
        }
        self.time.set(samples);
        self.input.set(if self.active && !self.freeze {
            1.0
        } else {
            0.0
        });
        let feedback = stretch(self.feedback.clamp(0.0, 1.0), self.decay, 0.0, 1.0);
        let (frames, _) = buf.as_chunks_mut::<2>();
        for frame in frames {
            let read = self.line.read(self.time.tick());
            let gain = self.input.tick();
            let input = [frame[0] * gain, frame[1] * gain];
            let feed = if self.freeze {
                feeds([0.0; 2], read, 1.0, self.ping)
            } else {
                let raw = feeds(input, read, feedback, self.ping);
                let mut out = [0.0; 2];
                for ch in 0..2 {
                    let (_, high) = self.low_cut.tick(ch, raw[ch]);
                    let (low, _) = self.high_cut.tick(ch, high);
                    out[ch] = soft_clip(low);
                }
                out
            };
            self.line.push(feed.map(flush));
            let (mut dry, wet) = (self.dry.tick(), self.wet.tick());
            if !self.active {
                dry = 1.0;
            }
            frame[0] = frame[0] * dry + read[0] * wet;
            frame[1] = frame[1] * dry + read[1] * wet;
        }
    }

    fn set_amount(&mut self, amount: f32) {
        let v = amount.clamp(0.0, 1.0);
        self.time_knob = DEFAULTS[0];
        self.set_filter(DEFAULTS[2]);
        self.ping = false;
        self.freeze = false;
        self.feedback = 0.3 + 0.6 * (2.0 * v - 1.0).max(0.0);
        self.set_mix(v.min(0.5));
    }

    /// From a pad: the amount of its level, repeats of its beat length.
    fn set_pad(&mut self, pad: &crate::PadParams) {
        self.set_amount(pad.level);
        self.time_knob = super::knob_of(&NOTE_BEATS, pad.beats);
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let v = value.clamp(0.0, 1.0);
        match index {
            0 => self.time_knob = v,
            1 => self.feedback = v,
            2 => self.set_filter(v),
            _ => {}
        }
    }

    fn set_button(&mut self, index: usize, on: bool) {
        match index {
            0 => self.ping = on,
            1 => self.freeze = on,
            _ => {}
        }
    }

    fn set_active(&mut self, on: bool) {
        self.active = on;
    }

    fn set_dry_wet(&mut self, dry_wet: f32) -> bool {
        self.set_mix(dry_wet);
        true
    }

    fn has_tail(&self) -> bool {
        true
    }

    fn set_decay(&mut self, decay: f32) {
        self.decay = decay;
    }

    fn reset(&mut self) {
        self.line.clear();
        self.low_cut.reset();
        self.high_cut.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::*;
    use super::*;

    fn wet_delay(time: f32, feedback: f32, filter: f32, ping: bool) -> FilterDelay {
        let mut d = FilterDelay::new(f64::from(RATE));
        d.set_param(0, time);
        d.set_param(1, feedback);
        d.set_param(2, filter);
        d.set_button(0, ping);
        d.set_dry_wet(1.0);
        d.set_active(true);
        run(&mut d, &vec![0.0; 2 * 4_800], ctx());
        d
    }

    fn channel(out: &[f32], ch: usize) -> Vec<f32> {
        out.iter().skip(ch).step_by(2).copied().collect()
    }

    fn loudest(x: &[f32], from: usize, to: usize) -> usize {
        (from..to)
            .max_by(|&a, &b| x[a].abs().total_cmp(&x[b].abs()))
            .unwrap()
    }

    #[test]
    fn the_knob_laws_are_right() {
        assert!((beats_of(0.75) - 0.75).abs() < 1e-9, "3/4 beat by default");
        assert!((beats_of(0.0) - 0.0625).abs() < 1e-9 && (beats_of(1.0) - 2.0).abs() < 1e-9);
        assert_eq!(cutoffs(0.5), (OPEN_LOW_HZ, OPEN_HIGH_HZ));
        let (_, dark) = cutoffs(0.0);
        let (thin, _) = cutoffs(1.0);
        assert!((dark - DARKEST_HZ).abs() < 1e-6 && (thin - THINNEST_HZ).abs() < 1e-6);
        assert!((soft_clip(0.5) - 0.5).abs() < f32::EPSILON);
        assert!(soft_clip(100.0) <= CEILING && soft_clip(-100.0) >= -CEILING);
        assert_eq!(feeds([1.0, 0.0], [0.0, 0.0], 0.5, true), [0.5, 0.0]);
        assert_eq!(
            feeds([0.0; 2], [0.4, 0.2], 0.5, true),
            [0.1, 0.2],
            "crossed"
        );
    }

    #[test]
    fn the_echo_lands_on_the_beat() {
        // 120 BPM: 3/4 beat is 0.375 s, 18 000 frames at 48 kHz.
        let mut d = wet_delay(0.75, 0.0, 0.5, false);
        let out = run(&mut d, &impulse(RATE as usize), ctx());
        let left = channel(&out, 0);
        let at = loudest(&left, 1_000, 30_000);
        assert!((at as i64 - 18_000).abs() <= 2, "echo at {at}");
        let mut half = wet_delay(5.0 / 8.0, 0.0, 0.5, false);
        let out = run(&mut half, &impulse(RATE as usize), ctx());
        let at = loudest(&channel(&out, 0), 1_000, 30_000);
        assert!((at as i64 - 12_000).abs() <= 2, "1/2 beat at {at}");
    }

    #[test]
    fn ping_pong_alternates_left_and_right() {
        // 1/4 beat (6 000 frames at 120 BPM): left, right, left, right.
        let mut d = wet_delay(3.0 / 8.0, 0.9, 0.5, true);
        let out = run(&mut d, &impulse(RATE as usize), ctx());
        let (left, right) = (channel(&out, 0), channel(&out, 1));
        for n in 1..=4 {
            let at = n * 6_000;
            let window = at - 200..at + 200;
            let l = left[window.clone()]
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()));
            let r = right[window].iter().fold(0.0f32, |m, v| m.max(v.abs()));
            if n % 2 == 1 {
                assert!(l > 0.1 && r < 1e-3, "repeat {n} on the left: {l} {r}");
            } else {
                assert!(r > 0.1 && l < 1e-3, "repeat {n} on the right: {l} {r}");
            }
        }
    }

    #[test]
    fn each_repeat_is_filtered_once_more() {
        let mut d = wet_delay(3.0 / 8.0, 0.9, 0.0, false);
        let input = sine(5_000.0, 1_000, 0.5);
        let mut padded = input.clone();
        padded.extend(vec![0.0; 2 * RATE as usize]);
        let out = run(&mut d, &padded, ctx());
        let left = channel(&out, 0);
        let first = rms(&left[6_200..6_800]);
        let second = rms(&left[12_200..12_800]);
        assert!(
            second < 0.5 * first,
            "darker each pass: {first} -> {second}"
        );
    }

    #[test]
    fn full_feedback_stays_bounded_at_every_filter() {
        for filter in [0.0, 0.5, 1.0] {
            for ping in [false, true] {
                let mut d = wet_delay(0.0, 1.0, filter, ping);
                let mut input = sine(110.0, 24_000, 1.0);
                input.extend(vec![0.0; 2 * 5 * RATE as usize]);
                let out = run(&mut d, &input, ctx());
                assert!(
                    out.iter()
                        .all(|v| v.is_finite() && v.abs() <= CEILING + 1e-3),
                    "FILTER {filter} PING {ping}"
                );
            }
        }
    }

    #[test]
    fn a_tail_dies_to_exact_silence_without_denormals() {
        let mut d = wet_delay(0.0, 0.5, 0.5, false);
        let out = run(&mut d, &impulse(4 * RATE as usize), ctx());
        let late = &out[out.len() - 2 * 4_800..];
        assert!(late.iter().all(|v| *v == 0.0 || v.is_normal()));
        assert!(rms(late) < 1e-7);
    }

    #[test]
    fn freeze_holds_the_repeats() {
        let mut d = wet_delay(3.0 / 8.0, 0.5, 0.5, false);
        let mut input = sine(440.0, 6_000, 0.5);
        input.extend(vec![0.0; 2 * 6_000]);
        run(&mut d, &input, ctx());
        d.set_button(1, true);
        let held = run(&mut d, &vec![0.0; 2 * 4 * RATE as usize], ctx());
        let (a, b) = (
            rms(&held[..2 * 12_000]),
            rms(&held[held.len() - 2 * 12_000..]),
        );
        assert!(a > 0.01 && (b / a - 1.0).abs() < 0.05, "held: {a} -> {b}");
    }

    #[test]
    fn amount_zero_is_transparent() {
        let mut d = FilterDelay::new(f64::from(RATE));
        d.set_amount(0.0);
        d.set_active(true);
        let input = sine(440.0, 48_000, 0.5);
        let out = run(&mut d, &input, ctx());
        let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
        assert!(rms(&diff[2 * 4_800..]) < 1e-4);
    }
}

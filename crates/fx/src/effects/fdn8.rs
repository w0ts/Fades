//! FDN8 Reverb: a pre-delay, four diffusing allpasses, then eight delay
//! lines fed back through an 8 x 8 Householder matrix. Each line reads
//! through a slowly moving tap (its own LFO, a first-order allpass for the
//! fraction, so the movement takes no treble) against metallic ringing, and
//! has its own damping low-pass and decay gain for its length, so every line
//! loses the same decibels per second. Left hears lines 0, 2, 4, 6; right
//! 1, 3, 5, 7.

use fades_dsp::Smoothed;

use super::{EffectKind, reverb_mix, stretch};
use crate::{Context, Effect};

/// The lines' lengths at the largest SIZE, in milliseconds: spread apart and
/// with no common divisor, so their echoes never pile up together.
const LINE_MS: [f64; 8] = [61.72, 67.98, 74.24, 82.68, 92.47, 102.81, 112.34, 116.96];
/// Each line's LFO, in hertz: none moves with another.
const LFO_HZ: [f64; 8] = [0.71, 1.13, 0.63, 0.97, 1.21, 0.67, 0.83, 0.59];
/// The diffusers' lengths, in milliseconds, and their coefficients.
const DIFFUSER_MS: [f64; 4] = [2.13, 1.68, 5.12, 3.76];
const DIFFUSER_GAIN: [f32; 4] = [0.75, 0.75, 0.625, 0.625];
/// The lines' length at SIZE 0, as a share of their length at SIZE 1.
const SMALLEST: f64 = 0.3;
/// The pre-delay at SIZE 1; PRE sets a sixteenth note instead.
const PRE_MAX_MS: f64 = 40.0;
const PRE_BEATS: f64 = 0.25;
const PRE_LINE_S: f64 = 0.6;
/// The taps' movement either way, in milliseconds, at the shortest and the
/// longest DECAY (a long tail needs more to stop ringing).
const MOD_MS: (f64, f64) = (0.12, 0.36);
/// DECAY's range: the time the tail takes to fall 60 dB, in seconds.
const RT60_S: (f64, f64) = (0.25, 20.0);
/// DAMP at its top: the treble's decay time as a share of the bass'.
const DARKEST: f64 = 0.08;
/// The send into the tank and the level of its outputs.
const SEND: f32 = 0.6;
const OUT: f32 = 0.45;
/// Values smaller than this are set to 0 (no denormal numbers in the loop).
const FLOOR: f32 = 1e-15;
const LIMIT: f32 = 8.0;
const RAMP_S: f64 = 0.02;
const SIZE_GLIDE_S: f64 = 0.25;

/// The tail's 60 dB decay time for the DECAY knob, in seconds.
pub(crate) fn rt60_of(v: f32) -> f64 {
    RT60_S.0 * (RT60_S.1 / RT60_S.0).powf(f64::from(v.clamp(0.0, 1.0)))
}

/// The lines' length for the SIZE knob, as a share of their longest.
pub(crate) fn scale_of(v: f32) -> f64 {
    SMALLEST + (1.0 - SMALLEST) * f64::from(v.clamp(0.0, 1.0))
}

/// The treble's decay time as a share of the bass' for the DAMP knob.
pub(crate) fn treble_ratio(v: f32) -> f64 {
    DARKEST.powf(f64::from(v.clamp(0.0, 1.0)))
}

/// The gain a pass through `samples` of delay takes so the tail falls 60 dB
/// in `rt60` seconds.
pub(crate) fn decay_gain(samples: f64, rt60: f64, rate: f64) -> f64 {
    10f64.powf(-3.0 * samples / (rate * rt60.max(1e-3)))
}

/// The one-pole `y = b0 x + pole y'` whose gain is `dc` at 0 Hz and `top`
/// at half the sample rate: `(b0, pole)`.
pub(crate) fn damping(dc: f64, top: f64) -> (f64, f64) {
    let top = top.min(dc);
    let pole = (dc - top) / (dc + top).max(1e-12);
    (dc * (1.0 - pole), pole)
}

/// The first-order allpass coefficient that delays by `fraction` samples
/// (0.5 .. 1.5) at low frequencies.
pub(crate) fn allpass_eta(fraction: f64) -> f32 {
    ((1.0 - fraction) / (1.0 + fraction)) as f32
}

/// The pre-delay in milliseconds for the SIZE knob or, with PRE, a
/// sixteenth note at `bpm`.
pub(crate) fn pre_delay_ms(size: f32, pre: bool, bpm: f64) -> f64 {
    if pre {
        (PRE_BEATS * 60_000.0 / bpm.max(1.0)).min(PRE_LINE_S * 1000.0)
    } else {
        PRE_MAX_MS * f64::from(size.clamp(0.0, 1.0))
    }
}

fn flush(x: f32) -> f32 {
    if x.abs() < FLOOR { 0.0 } else { x }
}

/// A mono ring of samples; `at(d)` before `push` reads `d` frames back.
#[derive(Debug)]
struct Ring {
    buf: Box<[f32]>,
    mask: usize,
    write: usize,
}

impl Ring {
    fn new(max_samples: usize) -> Self {
        let len = (max_samples + 4).next_power_of_two();
        Self {
            buf: vec![0.0; len].into_boxed_slice(),
            mask: len - 1,
            write: 0,
        }
    }

    fn capacity(&self) -> usize {
        self.buf.len() - 4
    }

    #[inline]
    fn at(&self, back: usize) -> f32 {
        self.buf[self.write.wrapping_sub(back) & self.mask]
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.buf[self.write] = x;
        self.write = (self.write + 1) & self.mask;
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

#[derive(Debug)]
struct Diffuser {
    ring: Ring,
    len: usize,
    gain: f32,
}

impl Diffuser {
    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let back = self.ring.at(self.len);
        let v = flush(x + self.gain * back);
        self.ring.push(v);
        back - self.gain * v
    }
}

#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // (two buttons and two states)
pub struct Fdn8 {
    rate: f64,
    lines: [Ring; 8],
    /// Each line's length at SIZE 1, in samples.
    base: [f64; 8],
    /// The interpolating allpasses' last outputs, the damping states.
    ap: [f32; 8],
    lp: [f32; 8],
    b0: [f32; 8],
    pole: [f32; 8],
    /// The LFOs as turning phasors (cos, sin) and their step per sample.
    lfo: [(f64, f64); 8],
    turn: [(f64, f64); 8],
    diffusers: [Diffuser; 4],
    pre: Ring,
    pre_samples: Smoothed,
    scale: Smoothed,
    send: Smoothed,
    dry: Smoothed,
    wet: Smoothed,
    size: f32,
    decay_knob: f32,
    damp: f32,
    freeze: bool,
    pre_sync: bool,
    active: bool,
    decay: f32,
    started: bool,
}

const DEFAULTS: [f32; 3] = [0.6, 0.45, 0.4];

impl Fdn8 {
    pub fn new(rate: f64) -> Self {
        let ms = |m: f64| m * rate / 1000.0;
        let excursion = ms(MOD_MS.1);
        let base = LINE_MS.map(ms);
        let lines = base.map(|b| Ring::new((b + 2.0 * excursion + 4.0).ceil() as usize));
        let diffusers = std::array::from_fn(|i| {
            let len = ms(DIFFUSER_MS[i]).round().max(1.0) as usize;
            Diffuser {
                ring: Ring::new(len),
                len,
                gain: DIFFUSER_GAIN[i],
            }
        });
        let turn = LFO_HZ.map(|hz| {
            let w = std::f64::consts::TAU * hz / rate;
            (w.cos(), w.sin())
        });
        let lfo = std::array::from_fn(|i| {
            let a = std::f64::consts::TAU * i as f64 / 8.0;
            (a.cos(), a.sin())
        });
        let mut r = Self {
            rate,
            lines,
            base,
            ap: [0.0; 8],
            lp: [0.0; 8],
            b0: [0.0; 8],
            pole: [0.0; 8],
            lfo,
            turn,
            diffusers,
            pre: Ring::new((PRE_LINE_S * rate) as usize + 2),
            pre_samples: Smoothed::new(0.0, SIZE_GLIDE_S / 3.0, rate),
            scale: Smoothed::new(scale_of(DEFAULTS[0]) as f32, SIZE_GLIDE_S / 3.0, rate),
            send: Smoothed::new(0.0, RAMP_S / 3.0, rate),
            dry: Smoothed::new(1.0, RAMP_S / 3.0, rate),
            wet: Smoothed::new(0.0, RAMP_S / 3.0, rate),
            size: DEFAULTS[0],
            decay_knob: DEFAULTS[1],
            damp: DEFAULTS[2],
            freeze: false,
            pre_sync: false,
            active: false,
            decay: 0.0,
            started: false,
        };
        r.set_mix(0.0);
        r
    }

    fn set_mix(&mut self, v: f32) {
        let (dry, wet) = reverb_mix(v);
        self.dry.set(dry);
        self.wet.set(wet);
    }

    fn excursion(&self) -> f64 {
        let v = f64::from(self.decay_knob.clamp(0.0, 1.0));
        (MOD_MS.0 + (MOD_MS.1 - MOD_MS.0) * v) * self.rate / 1000.0
    }

    /// The gains and damping of every line for its length now.
    fn update_loop(&mut self, scale: f64, excursion: f64) {
        let knob = stretch(self.decay_knob, self.decay, 0.0, 1.0);
        let rt60 = rt60_of(knob);
        let treble = rt60 * treble_ratio(self.damp);
        for k in 0..8 {
            let (b0, pole) = if self.freeze {
                (1.0, 0.0)
            } else {
                let samples = self.base[k] * scale + excursion + 1.0;
                damping(
                    decay_gain(samples, rt60, self.rate),
                    decay_gain(samples, treble, self.rate),
                )
            };
            self.b0[k] = b0 as f32;
            self.pole[k] = pole as f32;
        }
    }

    fn turn_lfos(&mut self) {
        for (p, t) in self.lfo.iter_mut().zip(&self.turn) {
            *p = (p.0 * t.0 - p.1 * t.1, p.0 * t.1 + p.1 * t.0);
        }
    }

    fn renormalise_lfos(&mut self) {
        for p in &mut self.lfo {
            let n = (p.0 * p.0 + p.1 * p.1).sqrt().max(1e-9);
            *p = (p.0 / n, p.1 / n);
        }
    }

    #[inline]
    fn tank(&mut self, x: f32, scale: f64, excursion: f64) -> [f32; 2] {
        let mut fed = [0.0f32; 8];
        let mut sum = 0.0f32;
        let mut out = [0.0f32; 2];
        for k in 0..8 {
            let t = self.base[k] * scale + excursion * (1.0 + self.lfo[k].1) + 1.0;
            let whole = (t - 0.5).floor();
            let eta = allpass_eta(t - whole);
            let d = whole as usize;
            let (u0, u1) = (self.lines[k].at(d), self.lines[k].at(d + 1));
            let o = u1 + eta * (u0 - self.ap[k]);
            self.ap[k] = flush(o);
            self.lp[k] = flush(self.b0[k] * o + self.pole[k] * self.lp[k]);
            fed[k] = self.lp[k];
            sum += fed[k];
            let sign = if k & 2 == 0 { 1.0 } else { -1.0 };
            out[k & 1] += sign * o;
        }
        let shared = 0.25 * sum;
        for k in 0..8 {
            let sign = if k & 1 == 0 { 1.0 } else { -1.0 };
            let w = (shared - fed[k] + sign * x).clamp(-LIMIT, LIMIT);
            self.lines[k].push(flush(w));
        }
        out.map(|o| o * OUT)
    }
}

impl Effect for Fdn8 {
    fn kind(&self) -> EffectKind {
        EffectKind::Reverb
    }

    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        let target = scale_of(self.size) as f32;
        let pre = (pre_delay_ms(self.size, self.pre_sync, ctx.bpm) * self.rate / 1000.0)
            .min(self.pre.capacity() as f64 - 2.0) as f32;
        if !self.started {
            self.scale = Smoothed::new(target, SIZE_GLIDE_S / 3.0, self.rate);
            self.pre_samples = Smoothed::new(pre, SIZE_GLIDE_S / 3.0, self.rate);
            self.started = true;
        }
        self.scale.set(target);
        self.pre_samples.set(pre);
        self.send.set(if self.active && !self.freeze {
            SEND
        } else {
            0.0
        });
        let excursion = self.excursion();
        self.update_loop(f64::from(self.scale.value()), excursion);
        let (frames, _) = buf.as_chunks_mut::<2>();
        for frame in frames {
            let scale = f64::from(self.scale.tick());
            let input = f32::midpoint(frame[0], frame[1]) * self.send.tick();
            self.pre.push(input);
            let p = f64::from(self.pre_samples.tick());
            let whole = p.floor();
            let frac = (p - whole) as f32;
            let (a, b) = (self.pre.at(whole as usize), self.pre.at(whole as usize + 1));
            let mut x = a + (b - a) * frac;
            for d in &mut self.diffusers {
                x = d.tick(x);
            }
            self.turn_lfos();
            let wet_out = self.tank(x, scale, excursion);
            let (mut dry, wet) = (self.dry.tick(), self.wet.tick());
            if !self.active {
                dry = 1.0;
            }
            frame[0] = frame[0] * dry + wet_out[0] * wet;
            frame[1] = frame[1] * dry + wet_out[1] * wet;
        }
        self.renormalise_lfos();
    }

    fn set_amount(&mut self, amount: f32) {
        let v = amount.clamp(0.0, 1.0);
        self.size = DEFAULTS[0];
        self.decay_knob = 0.35 + 0.3 * v;
        self.damp = DEFAULTS[2];
        self.freeze = false;
        self.pre_sync = false;
        self.set_mix(0.6 * v);
    }

    /// From a pad: the amount of its level, the size of its room.
    fn set_pad(&mut self, pad: &crate::PadParams) {
        self.set_amount(pad.level);
        self.size = pad.room.clamp(0.0, 1.0);
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let v = value.clamp(0.0, 1.0);
        match index {
            0 => self.size = v,
            1 => self.decay_knob = v,
            2 => self.damp = v,
            _ => {}
        }
    }

    fn set_button(&mut self, index: usize, on: bool) {
        match index {
            0 => self.freeze = on,
            1 => self.pre_sync = on,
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
        for l in &mut self.lines {
            l.clear();
        }
        for d in &mut self.diffusers {
            d.ring.clear();
        }
        self.pre.clear();
        self.ap = [0.0; 8];
        self.lp = [0.0; 8];
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::*;
    use super::*;

    fn wet_reverb(size: f32, decay: f32, damp: f32) -> Fdn8 {
        let mut r = Fdn8::new(f64::from(RATE));
        r.set_param(0, size);
        r.set_param(1, decay);
        r.set_param(2, damp);
        r.set_dry_wet(1.0);
        r.set_active(true);
        run(&mut r, &vec![0.0; 2 * 4_800], ctx());
        r
    }

    /// The 60 dB decay time from the -5 .. -35 dB slope of the backward
    /// integrated energy (both channels).
    fn measured_rt60(out: &[f32]) -> f64 {
        let energy: Vec<f64> = out
            .chunks(2)
            .map(|f| f64::from(f[0]).powi(2) + f64::from(f[1]).powi(2))
            .collect();
        let mut tail = vec![0.0; energy.len()];
        let mut acc = 0.0;
        for i in (0..energy.len()).rev() {
            acc += energy[i];
            tail[i] = acc;
        }
        let total = tail[0];
        let db = |i: usize| 10.0 * (tail[i] / total).log10();
        let at = |level: f64| (0..tail.len()).find(|&i| db(i) < level).unwrap();
        let (a, b) = (at(-5.0), at(-35.0));
        2.0 * (b - a) as f64 / f64::from(RATE)
    }

    #[test]
    fn the_knob_laws_are_right() {
        assert!((rt60_of(0.0) - 0.25).abs() < 1e-9);
        assert!((rt60_of(1.0) - 20.0).abs() < 1e-9);
        assert!((scale_of(1.0) - 1.0).abs() < 1e-9 && (scale_of(0.0) - SMALLEST).abs() < 1e-9);
        assert!((treble_ratio(0.0) - 1.0).abs() < 1e-9);
        let g = decay_gain(4_800.0, 1.0, 48_000.0);
        assert!(
            (20.0 * g.log10() + 6.0).abs() < 1e-9,
            "0.1 s of a 1 s tail: -6 dB"
        );
        let (b0, pole) = damping(0.9, 0.3);
        assert!((b0 / (1.0 - pole) - 0.9).abs() < 1e-9, "DC gain");
        assert!((b0 / (1.0 + pole) - 0.3).abs() < 1e-9, "top gain");
        assert_eq!(damping(0.8, 0.8), (0.8, 0.0), "no damping: flat");
        assert!(
            allpass_eta(1.0).abs() < 1e-9,
            "one whole sample: a plain delay"
        );
        assert!((pre_delay_ms(1.0, false, 120.0) - 40.0).abs() < 1e-9);
        assert!(
            (pre_delay_ms(0.0, true, 120.0) - 125.0).abs() < 1e-9,
            "a 16th"
        );
    }

    #[test]
    fn the_tail_falls_in_the_time_decay_sets() {
        for (decay, size) in [(0.3, 0.3), (0.45, 0.6), (0.6, 1.0)] {
            let want = rt60_of(decay);
            let mut r = wet_reverb(size, decay, 0.0);
            let seconds = (want * 1.6).max(1.0);
            let out = run(
                &mut r,
                &impulse((seconds * f64::from(RATE)) as usize),
                ctx(),
            );
            let got = measured_rt60(&out);
            assert!(
                (got / want - 1.0).abs() < 0.2,
                "DECAY {decay}: want {want:.2} s, measured {got:.2} s"
            );
        }
    }

    #[test]
    fn damp_shortens_the_treble_only() {
        let rt = |damp: f32, freq: f64| {
            let mut r = wet_reverb(0.6, 0.45, damp);
            let mut input = sine(freq, 9_600, 0.5);
            input.extend(vec![0.0; 2 * 3 * RATE as usize]);
            let out = run(&mut r, &input, ctx());
            measured_rt60(&out[2 * 9_600..])
        };
        let (low_open, low_dark) = (rt(0.0, 150.0), rt(1.0, 150.0));
        let (high_open, high_dark) = (rt(0.0, 8_000.0), rt(1.0, 8_000.0));
        assert!(high_dark < 0.5 * high_open, "{high_open} -> {high_dark}");
        assert!(low_dark > 0.75 * low_open, "{low_open} -> {low_dark}");
    }

    #[test]
    fn an_impulse_rings_out_finite_and_to_silence() {
        let mut r = wet_reverb(1.0, 0.3, 0.4);
        let out = run(&mut r, &impulse(6 * RATE as usize), ctx());
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 2.0));
        let late = &out[out.len() - 2 * 4_800..];
        assert!(rms(late) < 1e-6, "rang out: {}", rms(late));
        assert!(
            late.iter().all(|v| *v == 0.0 || v.is_normal()),
            "no denormal numbers"
        );
        assert!(
            r.lines
                .iter()
                .all(|l| l.buf.iter().all(|v| *v == 0.0 || v.is_normal())),
            "none in the lines either"
        );
    }

    #[test]
    fn the_longest_decay_and_freeze_stay_bounded() {
        let mut r = wet_reverb(1.0, 1.0, 0.0);
        let mut input = sine(220.0, RATE as usize, 0.9);
        input.extend(vec![0.0; 2 * 4 * RATE as usize]);
        let out = run(&mut r, &input, ctx());
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 4.0));
        r.set_button(0, true);
        let held = run(&mut r, &vec![0.0; 2 * 4 * RATE as usize], ctx());
        let (first, last) = (
            rms(&held[..2 * RATE as usize]),
            rms(&held[held.len() - 2 * RATE as usize..]),
        );
        assert!(held.iter().all(|v| v.is_finite() && v.abs() < 4.0));
        assert!(
            last > 0.9 * first && last < 1.1 * first,
            "frozen: {first} -> {last}"
        );
    }

    #[test]
    fn the_wet_level_is_near_the_dry_level() {
        let mut r = wet_reverb(0.6, 0.45, 0.4);
        let input = sine(500.0, 2 * RATE as usize, 0.5);
        let out = run(&mut r, &input, ctx());
        let ratio = rms(&out[2 * RATE as usize..]) / rms(&input);
        let db = 20.0 * ratio.log10();
        assert!((-9.0..3.0).contains(&db), "wet {db:.1} dB");
    }

    #[test]
    fn off_it_passes_the_input_and_lets_the_tail_ring() {
        let mut r = Fdn8::new(f64::from(RATE));
        r.set_amount(0.0);
        let input = sine(440.0, 4_800, 0.5);
        assert_eq!(run(&mut r, &input, ctx()), input, "amount 0, off: dry");
    }
}

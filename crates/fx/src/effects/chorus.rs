//! Chorus (new): two voices a side, each a short delay whose length an LFO
//! sweeps, the second half a turn behind the first (one bends up while the
//! other bends down). WIDTH moves the right side's LFO up to a quarter turn from
//! the left's. RATE is free, or with SYNC a number of beats.

use fades_dsp::{DelayLine, Smoothed};

use super::{EffectKind, LFO_BEATS, delay_mix, pick};
use crate::{Context, Effect};

/// The voices' centre delay and their sweep at full DEPTH, in milliseconds.
const CENTRE_MS: f64 = 11.0;
const DEPTH_MS: f64 = 5.0;
/// RATE's range, in hertz.
const RATE_HZ: (f64, f64) = (0.05, 5.0);
const RAMP_S: f64 = 0.02;

/// The LFO's rate in hertz for the RATE knob, free or, with `sync`, its
/// period in beats at `bpm`.
pub(crate) fn rate_hz(v: f32, sync: bool, bpm: f64) -> f64 {
    if sync {
        bpm.max(1.0) / 60.0 / pick(&LFO_BEATS, v)
    } else {
        RATE_HZ.0 * (RATE_HZ.1 / RATE_HZ.0).powf(f64::from(v.clamp(0.0, 1.0)))
    }
}

/// The sweep either way, in milliseconds, for the DEPTH knob.
pub(crate) fn depth_ms(v: f32) -> f64 {
    DEPTH_MS * f64::from(v.clamp(0.0, 1.0))
}

/// The four-point (Hermite) value between `x1` and `x2`, `t` of the way.
pub(crate) fn hermite(x0: f32, x1: f32, x2: f32, x3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (x2 - x0);
    let c2 = x0 - 2.5 * x1 + 2.0 * x2 - 0.5 * x3;
    let c3 = 0.5 * (x3 - x0) + 1.5 * (x1 - x2);
    ((c3 * t + c2) * t + c1) * t + x1
}

#[derive(Debug)]
pub struct Chorus {
    rate: f64,
    line: DelayLine,
    phase: f64,
    depth: Smoothed,
    width: Smoothed,
    dry: Smoothed,
    wet: Smoothed,
    rate_knob: f32,
    depth_knob: f32,
    sync: bool,
    active: bool,
}

const DEFAULTS: [f32; 3] = [0.35, 0.5, 0.75];

impl Chorus {
    pub fn new(rate: f64) -> Self {
        let longest = (CENTRE_MS + DEPTH_MS) * rate / 1000.0 + 4.0;
        let mut c = Self {
            rate,
            line: DelayLine::new(longest.ceil() as usize),
            phase: 0.0,
            depth: Smoothed::new(depth_ms(DEFAULTS[1]) as f32, RAMP_S, rate),
            width: Smoothed::new(DEFAULTS[2], RAMP_S, rate),
            dry: Smoothed::new(1.0, RAMP_S / 3.0, rate),
            wet: Smoothed::new(0.0, RAMP_S / 3.0, rate),
            rate_knob: DEFAULTS[0],
            depth_knob: DEFAULTS[1],
            sync: false,
            active: false,
        };
        c.set_mix(0.0);
        c
    }

    fn set_mix(&mut self, v: f32) {
        let (dry, wet) = delay_mix(v);
        self.dry.set(dry);
        self.wet.set(wet);
    }

    /// The line `delay` samples back (before this frame's push), channel `ch`.
    #[inline]
    fn tap(&self, ch: usize, delay: f64) -> f32 {
        let whole = delay.floor();
        let t = (delay - whole) as f32;
        let i = self.line.write_index().wrapping_sub(whole as usize);
        let at = |k: usize| self.line.at(k)[ch];
        hermite(
            at(i.wrapping_add(1)),
            at(i),
            at(i.wrapping_sub(1)),
            at(i.wrapping_sub(2)),
            t,
        )
    }
}

impl Effect for Chorus {
    fn kind(&self) -> EffectKind {
        EffectKind::Chorus
    }

    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        let step = std::f64::consts::TAU * rate_hz(self.rate_knob, self.sync, ctx.bpm) / self.rate;
        self.depth.set(depth_ms(self.depth_knob) as f32);
        let ms = self.rate / 1000.0;
        let centre = CENTRE_MS * ms;
        let (frames, _) = buf.as_chunks_mut::<2>();
        for frame in frames {
            let depth = f64::from(self.depth.tick()) * ms;
            let offset = std::f64::consts::FRAC_PI_2 * f64::from(self.width.tick());
            let mut wet_out = [0.0f32; 2];
            for (ch, out) in wet_out.iter_mut().enumerate() {
                let phase = self.phase + offset * ch as f64;
                let a = self.tap(ch, centre + depth * phase.sin());
                let b = self.tap(ch, centre - depth * phase.sin());
                *out = f32::midpoint(a, b);
            }
            self.line.push([frame[0], frame[1]]);
            self.phase = (self.phase + step) % std::f64::consts::TAU;
            let (mut dry, mut wet) = (self.dry.tick(), self.wet.tick());
            if !self.active {
                (dry, wet) = (1.0, 0.0);
            }
            frame[0] = frame[0] * dry + wet_out[0] * wet;
            frame[1] = frame[1] * dry + wet_out[1] * wet;
        }
    }

    fn set_amount(&mut self, amount: f32) {
        let v = amount.clamp(0.0, 1.0);
        self.rate_knob = DEFAULTS[0];
        self.depth_knob = DEFAULTS[1];
        self.width.set(DEFAULTS[2]);
        self.sync = false;
        self.set_mix(0.5 * v);
    }

    /// From a pad: the amount of its level, a sway of its beat length.
    fn set_pad(&mut self, pad: &crate::PadParams) {
        self.set_amount(pad.level);
        self.sync = true;
        self.rate_knob = super::knob_of(&LFO_BEATS, pad.beats);
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let v = value.clamp(0.0, 1.0);
        match index {
            0 => self.rate_knob = v,
            1 => self.depth_knob = v,
            2 => self.width.set(v),
            _ => {}
        }
    }

    fn set_button(&mut self, index: usize, on: bool) {
        if index == 0 {
            self.sync = on;
        }
    }

    fn set_active(&mut self, on: bool) {
        self.active = on;
    }

    fn set_dry_wet(&mut self, dry_wet: f32) -> bool {
        self.set_mix(dry_wet);
        true
    }

    fn reset(&mut self) {
        self.line.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::*;
    use super::*;

    fn wet_chorus(rate: f32, depth: f32, width: f32) -> Chorus {
        let mut c = Chorus::new(f64::from(RATE));
        c.set_param(0, rate);
        c.set_param(1, depth);
        c.set_param(2, width);
        c.set_dry_wet(1.0);
        c.set_active(true);
        c
    }

    #[test]
    fn the_knob_laws_are_right() {
        assert!((rate_hz(0.0, false, 120.0) - 0.05).abs() < 1e-9);
        assert!((rate_hz(1.0, false, 120.0) - 5.0).abs() < 1e-9);
        assert!(
            (rate_hz(0.0, true, 120.0) - 8.0).abs() < 1e-9,
            "a quarter beat at 120"
        );
        assert!((depth_ms(1.0) - DEPTH_MS).abs() < 1e-9);
        assert!(
            (hermite(0.0, 1.0, 2.0, 3.0, 0.5) - 1.5).abs() < 1e-6,
            "a line stays a line"
        );
        assert!((hermite(5.0, 1.0, 2.0, 7.0, 0.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_held_tone_comes_out_bounded_and_as_loud() {
        for (rate, depth) in [(0.0, 0.0), (0.35, 0.5), (1.0, 1.0)] {
            let mut c = wet_chorus(rate, depth, 1.0);
            let input = sine(440.0, 2 * RATE as usize, 0.8);
            let out = run(&mut c, &input, ctx());
            assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 0.8 * 1.05));
            let level = rms(&out[2 * 4_800..]) / rms(&input[2 * 4_800..]);
            assert!(
                (0.5..1.05).contains(&level),
                "RATE {rate} DEPTH {depth}: {level}"
            );
        }
    }

    #[test]
    fn depth_bends_the_pitch_and_width_parts_the_sides() {
        let mut still = wet_chorus(0.5, 0.0, 0.0);
        let input = sine(440.0, RATE as usize, 0.5);
        let out = run(&mut still, &input, ctx());
        let late = 2 * 9_600;
        let diff: Vec<f32> = out[late..]
            .iter()
            .zip(&input[late - 2 * 528..])
            .map(|(a, b)| a - b)
            .collect();
        assert!(rms(&diff) < 1e-3, "no depth: a plain 11 ms delay");
        let mut wide = wet_chorus(0.5, 1.0, 1.0);
        let out = run(&mut wide, &input, ctx());
        let side: Vec<f32> = out.chunks(2).map(|f| f[0] - f[1]).collect();
        assert!(
            rms(&side[9_600..]) > 0.05,
            "the sides differ: {}",
            rms(&side[9_600..])
        );
    }

    #[test]
    fn off_and_amount_zero_pass_the_input() {
        let mut c = Chorus::new(f64::from(RATE));
        c.set_amount(0.0);
        c.set_active(true);
        let input = sine(440.0, 9_600, 0.5);
        let out = run(&mut c, &input, ctx());
        let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
        assert!(rms(&diff[2 * 4_800..]) < 1e-4);
    }
}

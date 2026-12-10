//! Gater (new): a beat-synced volume gate. Each step of RATE opens at its
//! start and closes at its middle, or at its end when the next step is
//! closed. SHAPE goes from a hard gate (edges of 1 ms) through softer and
//! softer edges at its centre to a pluck that falls through the open part.
//! DEPTH sets how far a closed step closes. PATT plays a 16-step rhythm
//! instead of every step; OFF swaps open and closed. The gain moves at a
//! bounded slope, so no edge, knob or button change clicks.

use fades_dsp::Smoothed;

use super::{EffectKind, beats_per_sample, pick};
use crate::{Context, Effect};

/// RATE's steps, in beats: 1/32 .. 1/2 note.
const STEP_BEATS: [f64; 5] = [0.125, 0.25, 0.5, 1.0, 2.0];
/// The 16-step rhythm PATT plays, step 0 in bit 0: x.xx.xx.x.xx.xx.
const PATTERN: u16 = 0x6D6D;
const EVERY_STEP: u16 = 0xFFFF;
/// The edges' time: the shortest (no click) and the softest, in seconds.
const EDGE_S: (f64, f64) = (0.001, 0.04);
const RAMP_S: f64 = 0.01;

/// The step length in beats for the RATE knob.
pub(crate) fn step_beats(v: f32) -> f64 {
    pick(&STEP_BEATS, v)
}

/// How much of step `step` (of the 16) is open: none, to its middle (the
/// next step opens too), or to its end.
pub(crate) fn open_part(pattern: u16, step: usize) -> f64 {
    let on = |s: usize| pattern >> (s % 16) & 1 == 1;
    match (on(step), on(step + 1)) {
        (false, _) => 0.0,
        (true, true) => 0.5,
        (true, false) => 1.0,
    }
}

/// The gate's target, 0 closed .. 1 open, `phase` (0 .. 1) into a step
/// whose first `open` part is open. Above the centre, SHAPE makes the
/// open part fall away like a pluck.
pub(crate) fn target(phase: f64, open: f64, shape: f32) -> f32 {
    if phase >= open {
        return 0.0;
    }
    let pluck = (2.0 * f64::from(shape.clamp(0.0, 1.0)) - 1.0).max(0.0);
    (1.0 - phase / open).powf(4.0 * pluck) as f32
}

/// The edges' time in seconds for the SHAPE knob: hard at both ends (a
/// pluck still starts at once), softest at the centre.
pub(crate) fn edge_s(shape: f32) -> f64 {
    let s = f64::from(shape.clamp(0.0, 1.0));
    let soft = 2.0 * s.min(1.0 - s);
    EDGE_S.0 * (EDGE_S.1 / EDGE_S.0).powf(soft)
}

/// One step of a slope-limited follower: `from` toward `to`, at most
/// `limit`.
pub(crate) fn slew(from: f32, to: f32, limit: f32) -> f32 {
    from + (to - from).clamp(-limit, limit)
}

#[derive(Debug)]
pub struct SmoothGater {
    rate: f64,
    gain: f32,
    depth: Smoothed,
    mix: Smoothed,
    rate_knob: f32,
    shape: f32,
    pattern: bool,
    offbeat: bool,
    dry_wet: f32,
    active: bool,
}

const DEFAULTS: [f32; 3] = [0.25, 0.25, 1.0];

impl SmoothGater {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            gain: 1.0,
            depth: Smoothed::new(DEFAULTS[2], RAMP_S / 3.0, rate),
            mix: Smoothed::new(0.0, RAMP_S / 3.0, rate),
            rate_knob: DEFAULTS[0],
            shape: DEFAULTS[1],
            pattern: false,
            offbeat: false,
            dry_wet: 1.0,
            active: false,
        }
    }
}

impl Effect for SmoothGater {
    fn kind(&self) -> EffectKind {
        EffectKind::SmoothGater
    }

    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        self.mix.set(if self.active { self.dry_wet } else { 0.0 });
        let beats = step_beats(self.rate_knob);
        let per_frame = beats_per_sample(ctx, self.rate);
        let limit = (1.0 / (edge_s(self.shape) * self.rate)) as f32;
        let pattern = if self.pattern { PATTERN } else { EVERY_STEP };
        let (frames, _) = buf.as_chunks_mut::<2>();
        for (i, frame) in frames.iter_mut().enumerate() {
            let at = (ctx.beat + i as f64 * per_frame) / beats;
            let step = at.floor().rem_euclid(16.0) as usize;
            let mut want = target(at - at.floor(), open_part(pattern, step), self.shape);
            if self.offbeat {
                want = 1.0 - want;
            }
            self.gain = slew(self.gain, want, limit);
            let level = 1.0 - self.depth.tick() * (1.0 - self.gain);
            let m = self.mix.tick();
            let g = 1.0 - m + m * level;
            frame[0] *= g;
            frame[1] *= g;
        }
    }

    fn set_amount(&mut self, amount: f32) {
        self.rate_knob = DEFAULTS[0];
        self.shape = DEFAULTS[1];
        self.pattern = false;
        self.offbeat = false;
        self.dry_wet = 1.0;
        self.depth.set(amount.clamp(0.0, 1.0));
    }

    /// From a pad: the depth of its level, steps of its beat length.
    fn set_pad(&mut self, pad: &crate::PadParams) {
        self.set_amount(pad.level);
        self.rate_knob = super::knob_of(&STEP_BEATS, pad.beats);
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let v = value.clamp(0.0, 1.0);
        match index {
            0 => self.rate_knob = v,
            1 => self.shape = v,
            2 => self.depth.set(v),
            _ => {}
        }
    }

    fn set_button(&mut self, index: usize, on: bool) {
        match index {
            0 => self.pattern = on,
            1 => self.offbeat = on,
            _ => {}
        }
    }

    fn set_active(&mut self, on: bool) {
        self.active = on;
    }

    fn set_dry_wet(&mut self, dry_wet: f32) -> bool {
        self.dry_wet = dry_wet.clamp(0.0, 1.0);
        true
    }

    fn reset(&mut self) {
        self.gain = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::*;
    use super::*;

    fn gater(rate: f32, shape: f32, depth: f32) -> SmoothGater {
        let mut g = SmoothGater::new(f64::from(RATE));
        g.set_param(0, rate);
        g.set_param(1, shape);
        g.set_param(2, depth);
        g.set_dry_wet(1.0);
        g.set_active(true);
        g
    }

    fn left(out: &[f32]) -> Vec<f32> {
        out.iter().step_by(2).copied().collect()
    }

    #[test]
    fn the_rules_are_right() {
        assert!((step_beats(0.25) - 0.25).abs() < 1e-9, "a 16th by default");
        assert!((open_part(EVERY_STEP, 3) - 0.5).abs() < 1e-9);
        assert!((open_part(PATTERN, 0) - 1.0).abs() < 1e-9, "x then .");
        assert!(open_part(PATTERN, 1).abs() < 1e-9);
        assert!((open_part(PATTERN, 2) - 0.5).abs() < 1e-9, "x then x");
        assert!((open_part(PATTERN, 15) - 0.0).abs() < 1e-9);
        assert!((target(0.3, 0.5, 0.0) - 1.0).abs() < 1e-6);
        assert!(target(0.6, 0.5, 0.0).abs() < 1e-6);
        assert!(
            (target(0.25, 0.5, 1.0) - 0.0625).abs() < 1e-6,
            "a pluck falls"
        );
        assert!((edge_s(0.0) - EDGE_S.0).abs() < 1e-12 && (edge_s(1.0) - EDGE_S.0).abs() < 1e-12);
        assert!((edge_s(0.5) - EDGE_S.1).abs() < 1e-12);
        assert!((slew(0.0, 1.0, 0.1) - 0.1).abs() < 1e-6);
    }

    #[test]
    fn it_chops_on_the_grid() {
        // 120 BPM, a 16th: 6 000 frames a step, open for the first 3 000.
        let input = vec![0.5; 2 * RATE as usize];
        let out = left(&run(&mut gater(0.25, 0.0, 1.0), &input, ctx()));
        for step in 2..6 {
            let start = step * 6_000;
            assert!(
                (out[start + 1_500] - 0.5).abs() < 1e-3,
                "open in step {step}"
            );
            assert!(out[start + 4_500].abs() < 1e-3, "closed in step {step}");
        }
    }

    #[test]
    fn no_edge_steps_more_than_the_shortest_ramp() {
        let limit = 1.0 / (EDGE_S.0 as f32 * RATE as f32);
        for shape in [0.0, 0.25, 0.5, 0.75, 1.0] {
            for rate in [0.0, 0.25, 1.0] {
                let input = vec![1.0; 2 * RATE as usize];
                let mut g = gater(rate, shape, 1.0);
                g.set_button(0, true);
                let mut out = run(&mut g, &input[..RATE as usize], ctx());
                g.set_button(1, true);
                g.set_param(2, 0.3);
                out.extend(run(&mut g, &input[RATE as usize..], ctx()));
                let step = fades_dsp::click::max_step(&left(&out));
                assert!(
                    step <= limit * 1.1,
                    "SHAPE {shape} RATE {rate}: step {step}"
                );
            }
        }
    }

    #[test]
    fn depth_sets_how_far_it_closes() {
        let input = vec![0.5; 2 * RATE as usize];
        let out = left(&run(&mut gater(0.25, 0.0, 0.5), &input, ctx()));
        assert!((out[4 * 6_000 + 4_500] - 0.25).abs() < 1e-3, "half closed");
    }

    #[test]
    fn the_pattern_and_offbeat_buttons_change_the_rhythm() {
        let input = vec![0.5; 2 * RATE as usize];
        let mut g = gater(0.25, 0.0, 1.0);
        g.set_button(0, true);
        let out = left(&run(&mut g, &input, ctx()));
        assert!(out[6_000 + 1_500].abs() < 1e-3, "step 1 is closed");
        assert!(
            (out[3 * 6_000 + 4_500] - 0.5).abs() < 1e-3,
            "step 3 holds to its end"
        );
        let mut g = gater(0.25, 0.0, 1.0);
        g.set_button(1, true);
        let out = left(&run(&mut g, &input, ctx()));
        assert!(out[2 * 6_000 + 1_500].abs() < 1e-3 && (out[2 * 6_000 + 4_500] - 0.5).abs() < 1e-3);
    }

    #[test]
    fn amount_zero_and_off_pass_the_input() {
        let input = sine(440.0, 9_600, 0.5);
        let mut g = SmoothGater::new(f64::from(RATE));
        g.set_amount(0.0);
        g.set_active(true);
        let out = run(&mut g, &input, ctx());
        let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
        assert!(rms(&diff[2 * 4_800..]) < 1e-6, "amount 0");
        let mut g = gater(0.25, 0.0, 1.0);
        g.set_active(false);
        let out = run(&mut g, &input, ctx());
        let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
        assert!(rms(&diff[2 * 4_800..]) < 1e-6, "off");
    }
}

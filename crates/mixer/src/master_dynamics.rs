//! The master's dynamics: a compressor ahead of a limiter, either of them out
//! of the way. A change of setting fades from the old sound to the new one
//! instead of switching at once, which would click: the limiters delay the
//! sound by their look-ahead, so turning one on or off, or changing its
//! model, moves the sound in time, and taking the compressor out lifts the
//! level at once.

use fades_dsp::Limiter;

use crate::classic_limiter::ClassicLimiter;
use crate::stem_master::BusCompressor;
use crate::transparent_limiter::TransparentLimiter;
use crate::{Dynamics, LimiterModel};

/// How long a change of setting takes to fade over, in seconds.
pub const FADE_S: f64 = 0.015;

/// A linear fade's weight, moved one step per frame, from 0 to 1 exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ramp {
    pos: u32,
    len: u32,
    step: f32,
}

impl Ramp {
    fn new(len: u32) -> Self {
        let len = len.max(1);
        Self {
            pos: 0,
            len,
            step: 1.0 / len as f32,
        }
    }

    fn full(self) -> Self {
        Self {
            pos: self.len,
            ..self
        }
    }

    fn is_empty(self) -> bool {
        self.pos == 0
    }

    fn is_full(self) -> bool {
        self.pos == self.len
    }

    /// One frame toward 1 (`up`) or 0; the weight after it.
    fn advance(&mut self, up: bool) -> f32 {
        self.pos = if up {
            (self.pos + 1).min(self.len)
        } else {
            self.pos.saturating_sub(1)
        };
        if self.is_full() {
            1.0
        } else {
            self.pos as f32 * self.step
        }
    }
}

/// `from` moved toward `to` by `weight` (0 = `from`, 1 = `to`).
fn blend(from: [f32; 2], to: [f32; 2], weight: f32) -> [f32; 2] {
    [0, 1].map(|ch| from[ch] + (to[ch] - from[ch]) * weight)
}

/// The limiter stage: one of the models, or `None` for only the clip at
/// full scale.
type Stage = Option<LimiterModel>;

/// A limiter stage on its way in: first fed in silence until its look-ahead
/// holds real sound, then faded in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Incoming {
    stage: Stage,
    warm: usize,
    fade: Ramp,
}

#[derive(Debug)]
pub struct MasterDynamics {
    limiter: Limiter,
    transparent: TransparentLimiter,
    classic: ClassicLimiter,
    compressor: BusCompressor,
    started: bool,
    compressing: bool,
    compressor_in: Ramp,
    stage: Stage,
    target: Stage,
    incoming: Option<Incoming>,
    fade: Ramp,
    squeeze: f32,
}

impl MasterDynamics {
    pub fn new(rate: f64) -> Self {
        let fade = Ramp::new((FADE_S * rate).round() as u32);
        Self {
            limiter: Limiter::new(rate),
            transparent: TransparentLimiter::new(rate),
            classic: ClassicLimiter::new(rate),
            compressor: BusCompressor::new(rate),
            started: false,
            compressing: false,
            compressor_in: fade,
            stage: Some(LimiterModel::Standard),
            target: Some(LimiterModel::Standard),
            incoming: None,
            fade,
            squeeze: 1.0,
        }
    }

    /// The frames the master output is held back by: the active limiter's
    /// look-ahead (none when the limiter is off).
    pub fn latency(&self) -> usize {
        match self.stage {
            None => 0,
            Some(LimiterModel::Standard) => self.limiter.latency(),
            Some(LimiterModel::Transparent) => self.transparent.latency(),
            Some(LimiterModel::Classic) => self.classic.latency(),
        }
    }

    /// Changes how hard the compressor works, keeping its envelope.
    pub fn set_compressor_amount(&mut self, amount: f32, rate: f64) {
        self.compressor.set_amount(amount, rate);
    }

    /// Before each block: takes the setting, starting a fade when it
    /// changed. Before the first block nothing plays yet, so it takes the
    /// setting at once.
    pub fn start_block(&mut self, dynamics: Dynamics, model: LimiterModel) {
        self.limiter.min_gain = 1.0;
        self.transparent.min_gain = 1.0;
        self.classic.min_gain = 1.0;
        self.squeeze = 1.0;
        self.compressing = dynamics.compresses();
        self.target = dynamics.limits().then_some(model);
        if !self.started {
            self.started = true;
            self.compressor_in = if self.compressing {
                self.fade.full()
            } else {
                self.fade
            };
            self.stage = self.target;
            return;
        }
        if self.compressing && self.compressor_in.is_empty() {
            self.compressor.reset();
        }
        match self.incoming {
            Some(incoming) if incoming.stage != self.target && incoming.fade.is_empty() => {
                self.incoming = None;
            }
            _ => {}
        }
        if self.incoming.is_none() && self.target != self.stage {
            self.begin(self.target);
        }
    }

    fn begin(&mut self, stage: Stage) {
        let latency = match stage {
            None => 0,
            Some(LimiterModel::Standard) => {
                self.limiter.reset();
                self.limiter.latency()
            }
            Some(LimiterModel::Transparent) => {
                self.transparent.reset();
                self.transparent.latency()
            }
            Some(LimiterModel::Classic) => {
                self.classic.reset();
                self.classic.latency()
            }
        };
        self.incoming = Some(Incoming {
            stage,
            warm: 2 * latency,
            fade: self.fade,
        });
    }

    /// Forgets the sound every stage holds, keeping the settings and a fade
    /// under way. Allocates nothing.
    pub fn reset(&mut self) {
        self.compressor.reset();
        self.limiter.reset();
        self.transparent.reset();
        self.classic.reset();
    }

    /// One frame through the compressor and the limiter.
    #[inline]
    pub fn tick(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let compressed = self.compress(frame);
        self.limit(compressed)
    }

    #[inline]
    fn compress(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if !self.compressing && self.compressor_in.is_empty() {
            return frame;
        }
        let squeezed = self.compressor.tick(frame);
        self.squeeze = self.squeeze.min(self.compressor.reduction());
        if self.compressing && self.compressor_in.is_full() {
            return squeezed;
        }
        let weight = self.compressor_in.advance(self.compressing);
        blend(frame, squeezed, weight)
    }

    #[inline]
    fn run(&mut self, stage: Stage, frame: [f32; 2]) -> [f32; 2] {
        match stage {
            None => frame.map(|s| s.clamp(-1.0, 1.0)),
            Some(LimiterModel::Standard) => self.limiter.tick(frame),
            Some(LimiterModel::Transparent) => self.transparent.tick(frame),
            Some(LimiterModel::Classic) => self.classic.tick(frame),
        }
    }

    #[inline]
    fn limit(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let Some(mut incoming) = self.incoming else {
            return self.run(self.stage, frame);
        };
        let old = self.run(self.stage, frame);
        let new = self.run(incoming.stage, frame);
        if incoming.warm > 0 {
            incoming.warm -= 1;
            self.incoming = Some(incoming);
            return old;
        }
        let weight = incoming.fade.advance(incoming.stage == self.target);
        self.incoming = if incoming.fade.is_full() {
            self.stage = incoming.stage;
            None
        } else if incoming.fade.is_empty() {
            None
        } else {
            Some(incoming)
        };
        blend(old, new, weight)
    }

    /// The lowest gain `model`'s limiter used in the block.
    pub fn limiter_min_gain(&self, model: LimiterModel) -> f32 {
        match model {
            LimiterModel::Standard => self.limiter.min_gain,
            LimiterModel::Transparent => self.transparent.min_gain,
            LimiterModel::Classic => self.classic.min_gain,
        }
    }

    /// The most the compressor turned the sound down in the block, as a
    /// gain (1 = not at all).
    pub fn squeeze(&self) -> f32 {
        self.squeeze
    }

    /// Whether a fade is still going.
    #[cfg(test)]
    fn fading(&self) -> bool {
        let compressor_settled = if self.compressing {
            self.compressor_in.is_full()
        } else {
            self.compressor_in.is_empty()
        };
        self.incoming.is_some() || !compressor_settled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    #[test]
    fn a_ramp_reaches_both_ends_exactly() {
        let mut r = Ramp::new(4);
        let up: Vec<f32> = (0..6).map(|_| r.advance(true)).collect();
        assert_eq!(up, [0.25, 0.5, 0.75, 1.0, 1.0, 1.0]);
        assert!(r.is_full());
        let down: Vec<f32> = (0..5).map(|_| r.advance(false)).collect();
        assert_eq!(down, [0.75, 0.5, 0.25, 0.0, 0.0]);
        assert!(r.is_empty());
    }

    #[test]
    fn the_fade_lasts_fade_s() {
        let d = MasterDynamics::new(RATE);
        assert_eq!(d.fade.len, 720);
    }

    fn sine(n: usize) -> [f32; 2] {
        let s = 0.8 * (std::f32::consts::TAU * 200.0 * n as f32 / RATE as f32).sin();
        [s, -s]
    }

    /// Frames until a switch from `from` to `to` is over.
    fn switch_frames(from: Dynamics, to: Dynamics, model: LimiterModel) -> usize {
        let mut d = MasterDynamics::new(RATE);
        d.start_block(from, model);
        for n in 0..1_000 {
            d.tick(sine(n));
        }
        d.start_block(to, model);
        (0..10_000)
            .position(|n| {
                d.tick(sine(n));
                !d.fading()
            })
            .map_or(usize::MAX, |n| n + 1)
    }

    #[test]
    fn a_limiter_warms_for_twice_its_look_ahead_then_fades() {
        let d = MasterDynamics::new(RATE);
        let (std, tr, cl) = (
            d.limiter.latency(),
            d.transparent.latency(),
            d.classic.latency(),
        );
        let on = |model| switch_frames(Dynamics::Off, Dynamics::Limiter, model);
        assert_eq!(on(LimiterModel::Standard), 2 * std + 720);
        assert_eq!(on(LimiterModel::Transparent), 2 * tr + 720);
        assert_eq!(on(LimiterModel::Classic), 2 * cl + 720);
        let off = switch_frames(Dynamics::Limiter, Dynamics::Off, LimiterModel::Standard);
        assert_eq!(off, 720, "the clip needs no warming");
        let comp = |from, to| switch_frames(from, to, LimiterModel::Standard);
        assert_eq!(comp(Dynamics::Limiter, Dynamics::CompressorLimiter), 720);
        assert_eq!(comp(Dynamics::CompressorLimiter, Dynamics::Limiter), 720);
    }

    #[test]
    fn the_first_block_takes_the_setting_at_once() {
        let mut d = MasterDynamics::new(RATE);
        d.start_block(Dynamics::Off, LimiterModel::Transparent);
        assert!(!d.fading());
        assert_eq!(d.tick([1.5, -0.2]), [1.0, -0.2]);
    }

    #[test]
    fn switching_back_while_warming_drops_the_new_stage() {
        let mut d = MasterDynamics::new(RATE);
        d.start_block(Dynamics::Limiter, LimiterModel::Standard);
        d.tick(sine(0));
        d.start_block(Dynamics::Limiter, LimiterModel::Classic);
        assert!(d.fading());
        d.tick(sine(1));
        d.start_block(Dynamics::Limiter, LimiterModel::Standard);
        assert!(!d.fading());
    }

    #[test]
    fn switching_back_mid_fade_fades_back_from_where_it_is() {
        let mut d = MasterDynamics::new(RATE);
        d.start_block(Dynamics::Limiter, LimiterModel::Standard);
        d.start_block(Dynamics::Off, LimiterModel::Standard);
        for n in 0..300 {
            d.tick(sine(n));
        }
        d.start_block(Dynamics::Limiter, LimiterModel::Standard);
        let back = (0..10_000).position(|n| {
            d.tick(sine(n));
            !d.fading()
        });
        assert_eq!(back, Some(299), "300 steps down, the last one ends it");
        assert_eq!(d.stage, Some(LimiterModel::Standard));
    }

    #[test]
    fn a_third_setting_mid_fade_waits_for_the_fade_back() {
        let mut d = MasterDynamics::new(RATE);
        d.start_block(Dynamics::Limiter, LimiterModel::Standard);
        d.start_block(Dynamics::Off, LimiterModel::Standard);
        for n in 0..100 {
            d.tick(sine(n));
        }
        d.start_block(Dynamics::Limiter, LimiterModel::Classic);
        for n in 0..100 {
            d.tick(sine(n));
        }
        assert_eq!(d.incoming, None, "faded back to the standard limiter");
        d.start_block(Dynamics::Limiter, LimiterModel::Classic);
        assert_eq!(
            d.incoming.map(|i| i.stage),
            Some(Some(LimiterModel::Classic))
        );
    }

    #[test]
    fn the_compressor_starts_from_rest() {
        let mut d = MasterDynamics::new(RATE);
        d.start_block(Dynamics::CompressorLimiter, LimiterModel::Standard);
        for n in 0..48_000 {
            d.tick(sine(n).map(|s| s * 1.2));
        }
        assert!(d.compressor.reduction() < 0.9, "it compressed");
        d.start_block(Dynamics::Limiter, LimiterModel::Standard);
        for n in 0..1_000 {
            d.tick(sine(n));
        }
        d.start_block(Dynamics::CompressorLimiter, LimiterModel::Standard);
        assert!((d.compressor.reduction() - 1.0).abs() < f32::EPSILON);
    }
}

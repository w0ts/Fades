use fades_dsp::{Smoothed, Svf};
use serde::{Deserialize, Serialize};

use crate::effects::color::{self, ColorFx};
use crate::effects::{EffectKind, mixer_engine};
use crate::ring_out::RingOut;
use crate::{Context, Effect, MAX_BLOCK_FRAMES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MixerFx {
    #[default]
    Reverb,
    DualDelay,
    Noise,
    TimeGater,
    Flanger,
    BarberPole,
    DottedDelay,
    Crush,
    Jet,
    BitCrush,
    ColorNoise,
    Pitch,
    Space,
    DubEcho,
    ColorEcho,
    Sweep,
    GateComp,
    KeyTune,
    ColorReverb,
}

impl MixerFx {
    pub const ALL: [Self; 19] = [
        Self::Reverb,
        Self::DualDelay,
        Self::Noise,
        Self::TimeGater,
        Self::Flanger,
        Self::BarberPole,
        Self::DottedDelay,
        Self::Crush,
        Self::Jet,
        Self::BitCrush,
        Self::ColorNoise,
        Self::Pitch,
        Self::Space,
        Self::DubEcho,
        Self::ColorEcho,
        Self::Sweep,
        Self::GateComp,
        Self::KeyTune,
        Self::ColorReverb,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Reverb => "Reverb",
            Self::DualDelay => "Dual Delay",
            Self::Noise => "Noise",
            Self::TimeGater => "Time Gater",
            Self::Flanger => "Flanger",
            Self::BarberPole => "Barber Pole",
            Self::DottedDelay => "Dotted Delay",
            Self::Crush => "Crush",
            Self::Jet => "Jet",
            Self::BitCrush => "Bit Crush",
            Self::ColorNoise => "Color Noise",
            Self::Pitch => "Pitch",
            Self::Space => "Space",
            Self::DubEcho => "Dub Echo",
            Self::ColorEcho => "Color Echo",
            Self::Sweep => "Sweep",
            Self::GateComp => "Gate/Comp",
            Self::KeyTune => "Key Tune",
            Self::ColorReverb => "Color Reverb",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Reverb => "RVRB",
            Self::DualDelay => "DLDL",
            Self::Noise => "NOISE",
            Self::TimeGater => "TIMG",
            Self::Flanger => "FLNG",
            Self::BarberPole => "BRPL",
            Self::DottedDelay => "DTDL",
            Self::Crush => "CRSH",
            Self::Jet => "JET",
            Self::BitCrush => "BCRS",
            Self::ColorNoise => "CNOS",
            Self::Pitch => "PTCH",
            Self::Space => "SPCE",
            Self::DubEcho => "DUB",
            Self::ColorEcho => "CECH",
            Self::Sweep => "SWEP",
            Self::GateComp => "GTCP",
            Self::KeyTune => "KTUN",
            Self::ColorReverb => "CRVB",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|&k| k == self).unwrap_or(0)
    }

    pub fn is_color(self) -> bool {
        self.color().is_some()
    }

    fn color(self) -> Option<color::Kind> {
        Some(match self {
            Self::Jet => color::Kind::Jet,
            Self::BitCrush => color::Kind::Crush,
            Self::ColorNoise => color::Kind::Noise,
            Self::Pitch => color::Kind::Pitch,
            Self::Space => color::Kind::Space,
            Self::DubEcho => color::Kind::DubEcho,
            Self::ColorEcho => color::Kind::Echo,
            Self::Sweep => color::Kind::Sweep,
            Self::GateComp => color::Kind::GateComp,
            Self::KeyTune => color::Kind::KeyTune,
            Self::ColorReverb => color::Kind::Reverb,
            _ => return None,
        })
    }
}

pub const DEFAULT_SLOTS: [MixerFx; 4] = [
    MixerFx::Reverb,
    MixerFx::DualDelay,
    MixerFx::Noise,
    MixerFx::TimeGater,
];

const DEAD_ZONE: f32 = 0.01;
const COLOUR_HZ: f64 = 1200.0;
/// How fast the effect comes back when switched on during a fade-out.
const RETURN_S: f64 = 0.01;
/// How fast the noise level follows its knob, sample by sample.
const NOISE_GLIDE_S: f64 = 0.01;
/// How long a colour effect's wet mix fades out after its button goes off.
const COLOUR_FADE_S: f64 = 0.5;

pub struct ChannelFx {
    instances: Vec<Option<Box<dyn Effect>>>,
    colors: Vec<Option<ColorFx>>,
    selected: Option<MixerFx>,
    on: bool,
    knob: f32,
    gain: Smoothed,
    colour: Svf,
    noise: u32,
    /// The noise effect's level: it glides to where the knob sets it.
    noise_level: Smoothed,
    dry: Box<[f32]>,
    rate: f64,
    /// The button went off and the effect still sounds: a colour effect
    /// fades out, an effect with a tail rings out on a muted input.
    tailing: bool,
    /// The knob as it was when the button went off: the tail keeps it.
    held_knob: f32,
    /// Linear level of a colour effect's wet mix while it fades (1 = full).
    release: f32,
    /// The level of the effect's own wet output, and the end of its ring.
    ring: RingOut,
    /// The effects hold no sound from before: set once a faded-out effect
    /// has been cleared, so switching it back on starts from silence.
    clear: bool,
}

impl std::fmt::Debug for ChannelFx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelFx")
            .field("selected", &self.selected)
            .field("on", &self.on)
            .field("knob", &self.knob)
            .finish_non_exhaustive()
    }
}

impl ChannelFx {
    /// Starts the effects' noise again from `seed`: a set recording and
    /// its playback start from the same one.
    pub fn reseed(&mut self, seed: u32) {
        self.noise = crate::seeded(seed, 0x1234_5678);
        for colour in self.colors.iter_mut().flatten() {
            colour.reseed(seed);
        }
    }

    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate);
        let base = |kind| match kind {
            MixerFx::Reverb => Some(EffectKind::Reverb),
            MixerFx::DualDelay | MixerFx::DottedDelay => Some(EffectKind::Delay),
            MixerFx::TimeGater => Some(EffectKind::Gater),
            MixerFx::Flanger => Some(EffectKind::Flanger),
            MixerFx::BarberPole => Some(EffectKind::Phaser),
            MixerFx::Crush => Some(EffectKind::LoFi),
            _ => None,
        };
        Self {
            instances: MixerFx::ALL
                .iter()
                .map(|&kind| base(kind).map(|k| mixer_engine(k, sample_rate)))
                .collect(),
            colors: MixerFx::ALL
                .iter()
                .map(|&kind| kind.color().map(|k| ColorFx::new(k, rate)))
                .collect(),
            selected: None,
            on: false,
            knob: 0.0,
            gain: Smoothed::new(0.0, 0.01, rate),
            colour: Svf::default(),
            noise: 0x1234_5678,
            noise_level: Smoothed::new(0.0, NOISE_GLIDE_S, rate),
            dry: vec![0.0; 2 * MAX_BLOCK_FRAMES].into_boxed_slice(),
            rate,
            tailing: false,
            held_knob: 0.0,
            release: 1.0,
            ring: RingOut::new(rate),
            clear: true,
        }
    }

    /// Whether the effect still sounds: on, or in its tail after its button.
    fn sounding(&self) -> bool {
        self.on || self.tailing
    }

    /// Whether the selected effect lets its tail run after the button goes
    /// off: a colour effect fades, an effect that holds sound rings out.
    fn keeps_sounding(&self, kind: MixerFx) -> bool {
        kind.is_color() || self.has_tail(kind)
    }

    fn has_tail(&self, kind: MixerFx) -> bool {
        self.instances[kind.index()]
            .as_ref()
            .is_some_and(|e| e.has_tail())
    }

    /// The knob the effect follows: frozen while it is in its tail.
    fn effective_knob(&self) -> f32 {
        if self.tailing {
            self.held_knob
        } else {
            self.knob
        }
    }

    /// What the fade level moves by each frame: up when on, down while fading.
    fn release_step(&self) -> f32 {
        if self.on {
            (1.0 / (RETURN_S * self.rate)) as f32
        } else if self.tailing {
            -(1.0 / (COLOUR_FADE_S * self.rate)) as f32
        } else {
            0.0
        }
    }

    /// The effect has stopped: its sound is cleared and the next start is
    /// from silence.
    fn stop(&mut self) {
        self.tailing = false;
        self.release = 1.0;
        self.ring.clear();
        self.reset();
    }

    pub fn select(&mut self, effect: Option<MixerFx>) {
        if effect != self.selected {
            self.selected = effect;
            self.clear = false;
            self.reset();
        }
    }

    fn reset(&mut self) {
        if self.clear {
            return;
        }
        for e in self.instances.iter_mut().flatten() {
            e.reset();
        }
        for c in self.colors.iter_mut().flatten() {
            c.reset();
        }
        self.colour.reset();
        self.clear = true;
    }

    /// Forgets every sound the selected effect holds (the others hold none),
    /// its filters' too; the button, the knob and a tail under way stay.
    #[cold]
    pub fn start_over(&mut self) {
        let Some(kind) = self.selected else {
            return;
        };
        if let Some(effect) = &mut self.instances[kind.index()] {
            effect.start_over();
        }
        if let Some(color) = &mut self.colors[kind.index()] {
            color.start_over();
        }
        self.colour.reset();
        self.ring.forget_level();
    }

    pub fn set_on(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        if on {
            if self.tailing {
                // Back on during a tail: it starts again, without the old sound.
                self.tailing = false;
                self.ring.clear();
                self.reset();
                self.release = 0.0;
            }
        } else if !self.clear && self.selected.is_some_and(|k| self.keeps_sounding(k)) {
            self.tailing = true;
            self.held_knob = self.knob;
            self.ring.start();
        }
    }

    pub fn set_parameter(&mut self, value: f32) {
        for c in self.colors.iter_mut().flatten() {
            c.set_parameter(value);
        }
    }

    pub fn set_knob(&mut self, knob: f32) {
        self.knob = knob.clamp(-1.0, 1.0);
    }

    pub fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        if let Some(kind) = self.selected.filter(|k| k.is_color()) {
            let knob = self.effective_knob();
            let sounding = self.on || (self.tailing && self.release > 0.0);
            self.gain.set(if sounding { 1.0 } else { 0.0 });
            if !sounding && self.gain.value() == 0.0 {
                self.stop();
                return;
            }
            let resuming = std::mem::take(&mut self.clear);
            let Some(color) = self.colors[kind.index()].as_mut() else {
                return;
            };
            color.set_knob(knob);
            if resuming {
                color.settle();
            }
            let n = buf.len().min(self.dry.len());
            self.dry[..n].copy_from_slice(&buf[..n]);
            color.process(&mut buf[..n]);
            let step = self.release_step();
            for (frame, dry) in buf[..n]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(self.dry[..n].as_chunks::<2>().0)
            {
                let g = self.gain.tick() * ramp(&mut self.release, step);
                for ch in 0..2 {
                    frame[ch] = dry[ch] + g * (frame[ch] - dry[ch]);
                }
            }
            return;
        }
        let knob = self.effective_knob();
        let active = self.sounding() && self.selected.is_some() && knob.abs() > DEAD_ZONE;
        self.gain.set(if active { 1.0 } else { 0.0 });
        let Some(kind) = self.selected else {
            return;
        };
        if !active && self.gain.value() == 0.0 {
            self.stop();
            return;
        }
        let fresh = std::mem::take(&mut self.clear);
        let amount = knob.abs();
        let high = knob > 0.0;
        // Ringing out: the effect gets silence, so what it gives is its tail.
        let muted = !self.on && self.has_tail(kind);
        self.colour.set(COLOUR_HZ, 0.707, self.rate);
        let n = buf.len().min(self.dry.len());
        self.dry[..n].copy_from_slice(&buf[..n]);
        if muted {
            buf[..n].fill(0.0);
        }
        match (kind, &mut self.instances[kind.index()]) {
            (MixerFx::Noise, _) => {
                let target = 0.3 * amount * amount;
                if fresh {
                    // From silence: it starts at its level, as the gain
                    // fades it in.
                    self.noise_level = Smoothed::new(target, NOISE_GLIDE_S, self.rate);
                }
                self.noise_level.set(target);
                for frame in buf[..n].as_chunks_mut::<2>().0 {
                    self.noise ^= self.noise << 13;
                    self.noise ^= self.noise >> 17;
                    self.noise ^= self.noise << 5;
                    let white = (self.noise as f32 / u32::MAX as f32) * 2.0 - 1.0;
                    let level = self.noise_level.tick();
                    frame[0] += white * level;
                    frame[1] += white * level;
                }
            }
            (_, Some(effect)) => {
                effect.set_amount(amount);
                if matches!(kind, MixerFx::DottedDelay) {
                    effect.set_param(2, 0.75);
                }
                effect.process(&mut buf[..n], ctx);
            }
            (_, None) => {}
        }
        for (frame, dry) in buf[..n]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(self.dry[..n].as_chunks::<2>().0)
        {
            let g = self.gain.tick();
            let fed = if muted { [0.0; 2] } else { *dry };
            let wet = [frame[0] - fed[0], frame[1] - fed[1]];
            self.ring.push(wet[0], wet[1]);
            for ch in 0..2 {
                let (lp, hp) = self.colour.tick(ch, wet[ch]);
                let coloured = if high { hp } else { lp };
                frame[ch] = dry[ch] + g * coloured;
            }
        }
        if self.tailing && self.ring.end_block(n / 2) {
            self.tailing = false;
        }
    }
}

fn ramp(level: &mut f32, step: f32) -> f32 {
    *level = (*level + step).clamp(0.0, 1.0);
    *level
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::test_util::{ctx, rms, sine};

    #[test]
    fn centre_or_off_leaves_the_sound() {
        let input = sine(440.0, 4096, 0.5);
        let mut fx = ChannelFx::new(48_000);
        fx.select(Some(MixerFx::Noise));
        fx.set_on(true);
        fx.set_knob(0.0);
        let mut buf = input.clone();
        fx.process(&mut buf, &ctx());
        assert_eq!(buf, input, "centre: off");
        fx.set_knob(0.8);
        fx.set_on(false);
        let mut buf = input.clone();
        fx.process(&mut buf, &ctx());
        assert_eq!(buf, input, "button off");
        fx.select(None);
        fx.set_on(true);
        let mut buf = input.clone();
        fx.process(&mut buf, &ctx());
        assert_eq!(buf, input, "the filter is the mixer's");
    }

    /// The noise effect on silence, `blocks` blocks of 512 frames, the knob
    /// at `knob(block)` in each.
    fn noise_blocks(blocks: usize, knob: impl Fn(usize) -> f32) -> Vec<f32> {
        let mut fx = ChannelFx::new(48_000);
        fx.select(Some(MixerFx::Noise));
        fx.set_on(true);
        let mut out = Vec::new();
        for block in 0..blocks {
            fx.set_knob(knob(block));
            let mut buf = vec![0.0f32; 2 * 512];
            fx.process(&mut buf, &ctx());
            out.extend(buf);
        }
        out
    }

    #[test]
    fn a_still_noise_knob_sounds_as_it_always_did() {
        // The output bits of a knob held still, from before the level
        // glided: unchanged.
        let bits = noise_blocks(4, |_| 0.7)
            .iter()
            .fold(0u64, |h, x| h.rotate_left(5) ^ u64::from(x.to_bits()));
        assert_eq!(bits, 0x5370_ece2_8e60_40cb, "{bits:#x}");
    }

    #[test]
    fn the_noise_level_glides_where_the_knob_jumps_between_blocks() {
        let still = noise_blocks(6, |_| 0.5);
        let moved = noise_blocks(6, |block| if block == 0 { 0.5 } else { 0.9 });
        assert_eq!(still[..1024], moved[..1024], "the same up to the move");
        let ratio = |frame: usize| moved[2 * frame] / still[2 * frame];
        let target = (0.9f32 / 0.5).powi(2);
        assert!(
            ratio(512) < 1.1,
            "no jump at the block's start: {}",
            ratio(512)
        );
        assert!((ratio(3071) / target - 1.0).abs() < 0.02, "{}", ratio(3071));
    }

    #[test]
    fn turning_away_from_the_centre_brings_the_effect_in() {
        let silence = vec![0.0f32; 2 * 4096];
        let mut fx = ChannelFx::new(48_000);
        fx.select(Some(MixerFx::Noise));
        fx.set_on(true);
        fx.set_knob(-0.9);
        let mut buf = silence.clone();
        fx.process(&mut buf, &ctx());
        assert!(rms(&buf) > 0.01, "noise added: {}", rms(&buf));
        let mut more = ChannelFx::new(48_000);
        more.select(Some(MixerFx::Noise));
        more.set_on(true);
        more.set_knob(0.3);
        let mut quiet = silence;
        more.process(&mut quiet, &ctx());
        assert!(rms(&quiet) < rms(&buf), "less amount, less noise");
    }

    #[test]
    fn switching_back_on_starts_without_the_old_tail() {
        let input = sine(220.0, 4096, 0.5);
        let silence = vec![0.0f32; 2 * 4096];
        for kind in [MixerFx::DubEcho, MixerFx::DualDelay, MixerFx::Reverb] {
            let mut fx = ChannelFx::new(48_000);
            fx.select(Some(kind));
            fx.set_on(true);
            fx.set_knob(0.8);
            let mut buf = input.clone();
            fx.process(&mut buf, &ctx());
            fx.set_on(false);
            fx.set_knob(0.0);
            for _ in 0..4 {
                let mut buf = silence.clone();
                fx.process(&mut buf, &ctx());
            }
            fx.set_on(true);
            fx.set_knob(0.8);
            let mut buf = silence.clone();
            fx.process(&mut buf, &ctx());
            assert!(rms(&buf) < 1e-6, "{kind:?} replays its tail: {}", rms(&buf));
        }
    }

    #[test]
    fn switching_back_on_at_the_centre_leaves_the_sound() {
        let input = sine(220.0, 4096, 0.5);
        let silence = vec![0.0f32; 2 * 4096];
        let mut fx = ChannelFx::new(48_000);
        fx.select(Some(MixerFx::DubEcho));
        fx.set_on(true);
        fx.set_knob(0.9);
        for _ in 0..8 {
            let mut buf = input.clone();
            fx.process(&mut buf, &ctx());
        }
        fx.set_on(false);
        for _ in 0..4 {
            let mut buf = silence.clone();
            fx.process(&mut buf, &ctx());
        }
        fx.set_knob(0.0);
        fx.set_on(true);
        for _ in 0..4 {
            let mut buf = input.clone();
            fx.process(&mut buf, &ctx());
            let diff = buf
                .iter()
                .zip(&input)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(diff < 1e-6, "the echo opens again: {diff}");
        }
    }

    #[test]
    fn every_effect_runs() {
        let input = sine(220.0, 4096, 0.5);
        for kind in MixerFx::ALL {
            let mut fx = ChannelFx::new(48_000);
            fx.select(Some(kind));
            fx.set_on(true);
            fx.set_knob(0.7);
            let mut buf = input.clone();
            fx.process(&mut buf, &ctx());
            assert!(buf.iter().all(|s| s.is_finite()), "{kind:?}");
        }
    }

    const BLOCK: usize = 512;

    /// The effect on the sine for `blocks` blocks, then switched off.
    fn on_then_off(kind: MixerFx, blocks: usize) -> (ChannelFx, Vec<f32>) {
        let input = sine(220.0, BLOCK, 0.5);
        let mut fx = ChannelFx::new(48_000);
        fx.select(Some(kind));
        fx.set_on(true);
        fx.set_knob(0.8);
        for _ in 0..blocks {
            let mut buf = input.clone();
            fx.process(&mut buf, &ctx());
        }
        fx.set_on(false);
        (fx, input)
    }

    #[test]
    fn an_effect_without_a_tail_is_cut() {
        let silence = vec![0.0f32; 2 * 4096];
        let mut fx = ChannelFx::new(48_000);
        fx.select(Some(MixerFx::Noise));
        fx.set_on(true);
        fx.set_knob(0.9);
        let mut buf = silence.clone();
        fx.process(&mut buf, &ctx());
        fx.set_on(false);
        let levels: Vec<f32> = (0..2)
            .map(|_| {
                let mut buf = silence.clone();
                fx.process(&mut buf, &ctx());
                rms(&buf)
            })
            .collect();
        assert!(levels[0] < 0.05 && levels[1] < 1e-4, "cut: {levels:?}");
    }

    #[test]
    fn an_effect_with_a_tail_rings_out_then_stops() {
        for kind in [MixerFx::DualDelay, MixerFx::Reverb, MixerFx::DottedDelay] {
            let (mut fx, _) = on_then_off(kind, 40);
            let silence = vec![0.0f32; 2 * BLOCK];
            let mut last_sound = 0usize;
            let mut peaks = Vec::new();
            let blocks = (31.0 * 48_000.0 / BLOCK as f64) as usize;
            for block in 0..blocks {
                let mut buf = silence.clone();
                fx.process(&mut buf, &ctx());
                let peak = buf.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                if peak > 0.0 {
                    last_sound = block;
                }
                peaks.push(peak);
            }
            let seconds = (last_sound + 1) as f64 * BLOCK as f64 / 48_000.0;
            assert!(
                peaks[2] > 1e-3,
                "{kind:?} sounds after the button: {}",
                peaks[2]
            );
            assert!(seconds > 0.2, "{kind:?} rings: {seconds}");
            assert!(seconds < 30.5, "{kind:?} stops within the cap: {seconds}");
            assert!(last_sound + 1 < blocks, "{kind:?} stopped");
            // The last seconds before the stop were under -60 dB.
            let quiet_blocks = (3.0 * 48_000.0 / BLOCK as f64) as usize;
            let from = (last_sound + 1).saturating_sub(quiet_blocks);
            let loud = peaks[from..=last_sound]
                .iter()
                .fold(0.0f32, |m, &v| m.max(v));
            assert!(loud < 2e-3, "{kind:?} cut while still loud: {loud}");
        }
    }

    #[test]
    fn the_ring_feeds_the_effect_silence() {
        // A new input after the button went off is not heard through the effect.
        let (mut fx, input) = on_then_off(MixerFx::DualDelay, 40);
        let mut buf = input.clone();
        fx.process(&mut buf, &ctx());
        let wet: Vec<f32> = buf.iter().zip(&input).map(|(a, b)| a - b).collect();
        let (mut quiet, silence) = on_then_off(MixerFx::DualDelay, 40);
        let mut silent = vec![0.0f32; silence.len()];
        quiet.process(&mut silent, &ctx());
        for (w, s) in wet.iter().zip(&silent) {
            assert!((w - s).abs() < 1e-6, "the input reached the effect");
        }
    }

    #[test]
    fn a_colour_effect_fades_in_half_a_second() {
        let (mut fx, input) = on_then_off(MixerFx::Sweep, 40);
        let wet_rms = |fx: &mut ChannelFx| {
            let mut buf = input.clone();
            fx.process(&mut buf, &ctx());
            let diff: Vec<f32> = buf.iter().zip(&input).map(|(a, b)| a - b).collect();
            (rms(&diff), buf)
        };
        let blocks = (COLOUR_FADE_S * 48_000.0 / BLOCK as f64) as usize;
        let mut levels = Vec::new();
        for _ in 0..blocks + 4 {
            levels.push(wet_rms(&mut fx));
        }
        assert!(levels[0].0 > 0.01, "heard at first: {}", levels[0].0);
        let half = levels[blocks / 2].0;
        assert!(half < levels[0].0 && half > 0.0, "falling: {half}");
        let (end, buf) = levels.last().cloned().unwrap_or_default();
        assert!(end < 1e-6, "gone after the fade: {end}");
        assert_eq!(buf, input, "then it leaves the sound alone");
    }

    #[test]
    fn switching_on_during_a_ring_starts_the_effect_clean() {
        let (mut fx, _) = on_then_off(MixerFx::Reverb, 40);
        let silence = vec![0.0f32; 2 * BLOCK];
        let mut buf = silence.clone();
        fx.process(&mut buf, &ctx());
        assert!(rms(&buf) > 1e-4, "the tail is sounding: {}", rms(&buf));
        fx.set_on(true);
        let mut buf = silence;
        fx.process(&mut buf, &ctx());
        assert!(rms(&buf) < 1e-6, "no old tail: {}", rms(&buf));
    }

    #[test]
    fn the_tail_keeps_the_knob_it_was_switched_off_with() {
        let (mut fx, _) = on_then_off(MixerFx::DualDelay, 40);
        fx.set_knob(0.0);
        let mut buf = vec![0.0f32; 2 * BLOCK];
        fx.process(&mut buf, &ctx());
        assert!(
            rms(&buf) > 1e-4,
            "still ringing at the centre: {}",
            rms(&buf)
        );
    }
}

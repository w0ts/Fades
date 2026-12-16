mod beat_delay;
mod beat_lfo;
mod brake;
mod chorus;
pub(crate) mod color;
mod color_reverb;
mod delay;
mod digital_lofi;
mod echo;
mod fdn8;
mod filter_delay;
mod gate;
mod gater;
mod lofi;
mod modulation;
mod multi_tap;
mod release_echo;
mod reverb;
mod roll;
mod smooth_gater;
mod sync_lfo;

use serde::{Deserialize, Serialize};

use crate::{Context, Effect};

/// The effects of the FX units. Names of effects that were removed still
/// load (`serde` aliases): a removed delay or echo as [`Self::Delay`], a
/// removed reverb as [`Self::Reverb`], anything else as an empty slot
/// ([`Self::None`]). The `Part*` kinds are not offered and never saved:
/// they are the pieces the pad FX are built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum EffectKind {
    #[default]
    #[serde(
        alias = "Filter",
        alias = "LadderFilter",
        alias = "LadderLfo",
        alias = "LadderPulse",
        alias = "SvfFilter",
        alias = "SvfLfo",
        alias = "SvfPulse",
        alias = "BeatFilter",
        alias = "PeakFilter",
        alias = "FormantFilter",
        alias = "BeatChopper",
        alias = "Ringmod",
        alias = "Turntable",
        alias = "Slicer",
        alias = "BeatPitch",
        alias = "TransposeStretch",
        alias = "Roll",
        alias = "SlipRoll",
        alias = "ReverseRoll",
        alias = "VinylBrake",
        alias = "ReleaseBrake",
        alias = "BackSpin",
        alias = "ShepardSaw",
        alias = "ShepardTri",
        alias = "ShepardJet",
        alias = "Drive",
        alias = "StepStutter",
        alias = "AutoStepStutter",
        alias = "BarberPole",
        alias = "FlangerPulse",
        alias = "FlangerHold",
        alias = "PhaserPulse",
        alias = "PhaserHold",
        alias = "Trans",
        alias = "Pan",
        alias = "BeatFlanger",
        alias = "BeatPhaser",
        alias = "Stretch",
        alias = "MacroTunnel",
        alias = "MacroZapCut",
        alias = "MacroLaserCut",
        alias = "MacroBassMachine",
        alias = "MacroStretchFast",
        alias = "MacroStretchSlow",
        alias = "MacroPolar",
        alias = "MacroHorizon",
        alias = "MacroZap",
        alias = "ModFilter",
        alias = "ModDecay",
        alias = "MacroDark",
        alias = "MacroFlight",
        alias = "RisingEcho",
        alias = "ReverseGrain",
        alias = "MacroGrainSweep",
        alias = "MacroGrainPhase"
    )]
    None,
    #[serde(
        alias = "FilterDelay",
        alias = "Echo",
        alias = "PingPong",
        alias = "PitchEcho",
        alias = "LowCutPitchEcho",
        alias = "CoilEcho",
        alias = "LowCutEcho",
        alias = "DelayT3",
        alias = "TapeDelay",
        alias = "BeatDelay",
        alias = "MultiTapDelay",
        alias = "ReleaseEcho",
        alias = "RampDelay"
    )]
    Delay,
    #[serde(
        alias = "Fdn8Reverb",
        alias = "ReverbT3",
        alias = "GlassReverb",
        alias = "BeatReverb"
    )]
    Reverb,
    Flanger,
    Phaser,
    Gater,
    LoFi,
    ReverseDelay,
    Chorus,
    SmoothGater,
    // The pad FX's pieces.
    #[serde(skip)]
    PartTrans,
    #[serde(skip)]
    PartEcho,
    #[serde(skip)]
    PartCoilEcho,
    #[serde(skip)]
    PartBeatFilter,
    #[serde(skip)]
    PartBeatFlanger,
    #[serde(skip)]
    PartBeatPhaser,
    #[serde(skip)]
    PartPan,
    #[serde(skip)]
    PartBeatDelay,
    #[serde(skip)]
    PartMultiTap,
    #[serde(skip)]
    PartRoll,
    #[serde(skip)]
    PartSlipRoll,
    #[serde(skip)]
    PartReverseRoll,
    #[serde(skip)]
    PartReleaseBrake,
    #[serde(skip)]
    PartReleaseEcho,
    #[serde(skip)]
    PartBackSpin,
}

impl EffectKind {
    /// A piece of a pad FX, never offered in an FX unit.
    pub fn is_part(self) -> bool {
        matches!(
            self,
            Self::PartTrans
                | Self::PartEcho
                | Self::PartCoilEcho
                | Self::PartBeatFilter
                | Self::PartBeatFlanger
                | Self::PartBeatPhaser
                | Self::PartPan
                | Self::PartBeatDelay
                | Self::PartMultiTap
                | Self::PartRoll
                | Self::PartSlipRoll
                | Self::PartReverseRoll
                | Self::PartReleaseBrake
                | Self::PartReleaseEcho
                | Self::PartBackSpin
        )
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::ReverseDelay => "Rev Delay",
            _ => self.info().name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectInfo {
    pub name: &'static str,
    pub params: [&'static str; 3],
    pub defaults: [f32; 3],
    pub buttons: [&'static str; 3],
    pub neutral_amount: f32,
    pub group_mix: bool,
}

impl EffectKind {
    /// The effects an FX unit offers, the empty slot first.
    pub const ALL: [Self; 10] = [
        Self::None,
        Self::Delay,
        Self::Reverb,
        Self::Flanger,
        Self::Phaser,
        Self::Gater,
        Self::LoFi,
        Self::ReverseDelay,
        Self::Chorus,
        Self::SmoothGater,
    ];

    pub fn info(self) -> EffectInfo {
        let info = self.engine_info();
        if !self.mirrored() {
            return info;
        }
        let [p0, p1, p2] = info.params;
        let [d0, d1, d2] = info.defaults;
        let [b0, b1, _] = info.buttons;
        EffectInfo {
            params: [p2, p1, p0],
            defaults: [d2, d1, d0],
            buttons: ["RST", b1, b0],
            ..info
        }
    }

    /// The knob, as shown, that sets the effect's time, size or rate (its
    /// first engine parameter), if it has one.
    pub fn time_knob(self) -> Option<usize> {
        const TIME: [&str; 7] = ["BEAT", "TIME", "RATE", "SIZE", "LENGTH", "SPEED", "B.SPD"];
        let knob = if self.mirrored() { 2 } else { 0 };
        TIME.contains(&self.engine_info().params[0]).then_some(knob)
    }

    pub fn mirrored(self) -> bool {
        use EffectKind as K;
        matches!(self, K::Flanger | K::Phaser | K::Gater | K::LoFi)
    }

    fn engine_info(self) -> EffectInfo {
        let info = |name, params, defaults, buttons| EffectInfo {
            name,
            params,
            defaults,
            buttons,
            neutral_amount: 0.0,
            group_mix: true,
        };
        match self {
            Self::None => info("—", ["", "", ""], [0.0; 3], ["", "", ""]),
            Self::Delay | Self::Reverb | Self::Chorus | Self::SmoothGater => self.fresh_info(),
            Self::Flanger => EffectInfo {
                group_mix: false,
                ..info(
                    "Flanger",
                    ["RATE", "FEEDB", "SPREAD"],
                    [0.373, 0.498, 0.502],
                    ["FR.R", "UP", ""],
                )
            },
            Self::Phaser => EffectInfo {
                neutral_amount: 0.498,
                group_mix: false,
                ..info(
                    "Phaser",
                    ["RATE", "FEEDB", "SPREAD"],
                    [0.341, 0.0, 0.498],
                    ["FR.R", "UP", ""],
                )
            },
            Self::Gater => info(
                "Gater",
                ["RATE", "SHAPE", "NOISE"],
                [0.702, 0.498, 0.498],
                ["STT", "MTE", ""],
            ),
            Self::LoFi => info(
                "LoFi",
                ["SRATE", "SMOOTH", "BITS"],
                [0.0, 0.498, 0.0],
                ["SPR", "", ""],
            ),
            _ => self.added_info(),
        }
    }
}

impl EffectKind {
    fn added_info(self) -> EffectInfo {
        match self {
            Self::ReverseDelay => plain(
                "Reverse Delay",
                ["BEAT", "L/R", "PAN"],
                [3.0 / 9.0, 0.5, 0.5],
                ["LOW CUT", "HI CUT"],
            ),
            _ => self.part_info(),
        }
    }

    /// The delay, chorus, reverb and gater rebuilt in 2026-12; the new
    /// gater sits beside the older one until one of them goes.
    fn fresh_info(self) -> EffectInfo {
        match self {
            Self::Delay => plain(
                "Delay",
                ["TIME", "FEEDB", "FILTER"],
                [0.75, 0.5, 0.5],
                ["PING", "FRZ"],
            ),
            Self::Chorus => plain(
                "Chorus",
                ["RATE", "DEPTH", "WIDTH"],
                [0.35, 0.5, 0.75],
                ["SYNC", ""],
            ),
            Self::Reverb => plain(
                "Reverb",
                ["SIZE", "DECAY", "DAMP"],
                [0.6, 0.45, 0.4],
                ["FRZ", "PRE"],
            ),
            _ => plain(
                "Gater (new)",
                ["RATE", "SHAPE", "DEPTH"],
                [0.25, 0.25, 1.0],
                ["PATT", "OFF"],
            ),
        }
    }

    /// A piece of a pad FX: named for the logs, with no
    /// controls of its own on screen.
    fn part_info(self) -> EffectInfo {
        let name = match self {
            Self::PartTrans => "Trans (piece)",
            Self::PartEcho => "Echo (piece)",
            Self::PartCoilEcho => "Coil echo (piece)",
            Self::PartBeatFilter => "Beat filter (piece)",
            Self::PartBeatFlanger => "Beat flanger (piece)",
            Self::PartBeatPhaser => "Beat phaser (piece)",
            Self::PartPan => "Pan (piece)",
            Self::PartBeatDelay => "Beat delay (piece)",
            Self::PartMultiTap => "Multi tap delay (piece)",
            Self::PartRoll => "Roll (piece)",
            Self::PartSlipRoll => "Slip roll (piece)",
            Self::PartReverseRoll => "Reverse roll (piece)",
            Self::PartReleaseBrake => "Release brake (piece)",
            Self::PartReleaseEcho => "Release echo (piece)",
            _ => "Back spin (piece)",
        };
        plain(name, ["", "", ""], [0.0; 3], ["", ""])
    }
}

fn plain(
    name: &'static str,
    params: [&'static str; 3],
    defaults: [f32; 3],
    [b0, b1]: [&'static str; 2],
) -> EffectInfo {
    EffectInfo {
        name,
        params,
        defaults,
        buttons: [b0, b1, ""],
        neutral_amount: 0.0,
        group_mix: true,
    }
}

pub(crate) fn mixer_engine(kind: EffectKind, sample_rate: u32) -> Box<dyn Effect> {
    let rate = f64::from(sample_rate);
    match kind {
        EffectKind::Delay => Box::new(delay::Delay::new(rate)),
        EffectKind::Reverb => Box::new(reverb::Reverb::new(rate)),
        EffectKind::Gater => Box::new(gater::Gater::new(rate)),
        EffectKind::Flanger => Box::new(modulation::Flanger::new(rate)),
        EffectKind::Phaser => Box::new(modulation::Phaser::new(rate)),
        EffectKind::LoFi => Box::new(lofi::LoFi::new(rate)),
        other => create_engine(other, sample_rate),
    }
}

pub fn create(kind: EffectKind, sample_rate: u32) -> Box<dyn Effect> {
    let effect = create_engine(kind, sample_rate);
    if kind.mirrored() {
        Box::new(Mirrored(effect))
    } else {
        effect
    }
}

#[derive(Debug)]
struct Mirrored(Box<dyn Effect>);

impl Effect for Mirrored {
    fn kind(&self) -> EffectKind {
        self.0.kind()
    }
    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        self.0.process(buf, ctx);
    }
    fn set_amount(&mut self, amount: f32) {
        self.0.set_amount(amount);
    }
    fn set_param(&mut self, index: usize, value: f32) {
        if index < 3 {
            self.0.set_param(2 - index, value);
        }
    }
    fn set_button(&mut self, index: usize, on: bool) {
        match index {
            1 => self.0.set_button(1, on),
            2 => self.0.set_button(0, on),
            _ => {}
        }
    }
    fn reset(&mut self) {
        self.0.reset();
    }
    fn start_over(&mut self) {
        self.0.start_over();
    }
    fn has_tail(&self) -> bool {
        self.0.has_tail()
    }
    fn set_decay(&mut self, decay: f32) {
        self.0.set_decay(decay);
    }
    fn set_active(&mut self, on: bool) {
        self.0.set_active(on);
    }
    fn listens(&self) -> bool {
        self.0.listens()
    }
    fn set_dry_wet(&mut self, dry_wet: f32) -> bool {
        self.0.set_dry_wet(dry_wet)
    }
}

pub(crate) fn create_engine(kind: EffectKind, sample_rate: u32) -> Box<dyn Effect> {
    use EffectKind as K;
    use beat_lfo::{BeatLfo, Kind as Lfo};
    let rate = f64::from(sample_rate);
    match kind {
        K::None => Box::new(Bypass),
        K::Delay => Box::new(filter_delay::FilterDelay::new(rate)),
        K::Reverb => Box::new(fdn8::Fdn8::new(rate)),
        K::Chorus => Box::new(chorus::Chorus::new(rate)),
        K::SmoothGater => Box::new(smooth_gater::SmoothGater::new(rate)),
        K::Flanger => Box::new(sync_lfo::Flanger::new(rate)),
        K::Phaser => Box::new(sync_lfo::Phaser::new(rate)),
        K::Gater => Box::new(gate::Gater::new(rate)),
        K::LoFi => Box::new(digital_lofi::LoFi::new(rate)),
        K::ReverseDelay => Box::new(beat_delay::BeatDelay::new(true, rate)),
        // The pad FX's pieces.
        K::PartTrans => Box::new(BeatLfo::new(Lfo::Trans, rate)),
        K::PartBeatFilter => Box::new(BeatLfo::new(Lfo::Filter, rate)),
        K::PartBeatFlanger => Box::new(BeatLfo::new(Lfo::Flanger, rate)),
        K::PartBeatPhaser => Box::new(BeatLfo::new(Lfo::Phaser, rate)),
        K::PartPan => Box::new(BeatLfo::new(Lfo::Pan, rate)),
        K::PartEcho => Box::new(echo::Echo::new(echo::Variant::Echo, rate)),
        K::PartCoilEcho => Box::new(echo::Echo::new(echo::Variant::CoilEcho, rate)),
        K::PartBeatDelay => Box::new(beat_delay::BeatDelay::new(false, rate)),
        K::PartMultiTap => Box::new(multi_tap::MultiTap::new(rate)),
        K::PartRoll => Box::new(roll::Roll::new(roll::Variant::Roll, rate)),
        K::PartSlipRoll => Box::new(roll::Roll::new(roll::Variant::SlipRoll, rate)),
        K::PartReverseRoll => Box::new(roll::Roll::new(roll::Variant::ReverseRoll, rate)),
        K::PartReleaseBrake => Box::new(brake::Brake::new(rate)),
        K::PartReleaseEcho => Box::new(release_echo::ReleaseEcho::new(rate)),
        K::PartBackSpin => Box::new(brake::BackSpin::new(rate)),
    }
}

#[derive(Debug)]
pub struct Bypass;

impl Effect for Bypass {
    fn kind(&self) -> EffectKind {
        EffectKind::None
    }
    fn process(&mut self, _buf: &mut [f32], _ctx: &Context) {}
    fn set_amount(&mut self, _amount: f32) {}
    fn set_param(&mut self, _index: usize, _value: f32) {}
    fn set_button(&mut self, _index: usize, _on: bool) {}
    fn reset(&mut self) {}
}

pub(crate) fn stretch(value: f32, decay: f32, short: f32, long: f32) -> f32 {
    let d = decay.clamp(-1.0, 1.0);
    if d < 0.0 {
        value + (short - value) * -d
    } else {
        value + (long - value) * d
    }
}

pub(crate) fn note_hz(note: f64) -> f64 {
    8.175_8 * 2f64.powf(note / 12.0)
}

pub(crate) fn delay_mix(v: f32) -> (f32, f32) {
    let v = v.clamp(0.0, 1.0);
    ((2.0 * (1.0 - v)).min(1.0).powi(2), v * (2.0 - v))
}

pub(crate) fn reverb_mix(v: f32) -> (f32, f32) {
    let v = v.clamp(0.0, 1.0);
    ((2.0 * (1.0 - v)).min(1.0), (2.0 * v).min(1.0))
}

pub(crate) const NOTE_BEATS: [f64; 9] = [0.0625, 0.125, 0.1875, 0.25, 0.375, 0.5, 0.75, 1.0, 2.0];
pub(crate) const LFO_BEATS: [f64; 7] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

pub(crate) fn pick<T: Copy>(table: &[T], value: f32) -> T {
    let i = (value.clamp(0.0, 1.0) * (table.len() - 1) as f32).round() as usize;
    table[i]
}

pub(crate) fn nearest_beat(table: &[f64], beats: f64) -> f64 {
    let far = |b: f64| (b / beats.max(1e-6)).ln().abs();
    table
        .iter()
        .copied()
        .min_by(|a, b| far(*a).total_cmp(&far(*b)))
        .unwrap_or(beats)
}

/// The knob value at which [`pick`] chooses the entry of `table` nearest
/// to `beats` (the knob a pad's beat length sets).
pub(crate) fn knob_of(table: &[f64], beats: f64) -> f32 {
    let nearest = nearest_beat(table, beats);
    let at = table
        .iter()
        .position(|&b| (b - nearest).abs() < 1e-9)
        .unwrap_or(0);
    at as f32 / (table.len() - 1).max(1) as f32
}

pub(crate) fn beats_per_sample(ctx: &Context, rate: f64) -> f64 {
    ctx.bpm / 60.0 / rate
}

const LFO_RESET_LATE_S: f64 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq)]
enum LfoAsk {
    Start,
    Reset,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LfoStart {
    origin: f64,
    next: Option<f64>,
    ask: Option<LfoAsk>,
}

impl LfoStart {
    pub fn start(&mut self) {
        self.ask = Some(LfoAsk::Start);
    }

    pub fn reset(&mut self) {
        self.ask = Some(LfoAsk::Reset);
    }

    pub fn begin(&mut self, ctx: &Context, period_beats: f64, window: f64) -> bool {
        let half = (ctx.beat * 2.0).floor() / 2.0;
        match self.ask.take() {
            None => false,
            Some(LfoAsk::Start) => {
                self.origin = half;
                self.next = None;
                false
            }
            Some(LfoAsk::Reset) => {
                let into = (ctx.beat - half) * 2.0;
                let late_s = (ctx.beat - half) * 60.0 / ctx.bpm.max(1.0);
                if into < (period_beats).min(window) && late_s < LFO_RESET_LATE_S {
                    self.origin = half;
                    self.next = None;
                } else {
                    self.next = Some(half + 0.5);
                }
                true
            }
        }
    }

    pub fn beat(&mut self, beat: f64) -> f64 {
        if let Some(n) = self.next
            && beat >= n
        {
            self.origin = n;
            self.next = None;
        }
        beat - self.origin
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use crate::Context;

    pub const RATE: u32 = 48_000;

    pub fn ctx() -> Context {
        Context {
            bpm: 120.0,
            beat: 0.0,
            beat_end: 0.0,
        }
    }

    pub fn impulse(frames: usize) -> Vec<f32> {
        let mut v = vec![0.0; frames * 2];
        v[0] = 1.0;
        v[1] = 1.0;
        v
    }

    pub fn sine(freq: f64, frames: usize, amp: f32) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(RATE)).sin()
                    as f32
                    * amp;
                [v, v]
            })
            .collect()
    }

    pub fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    pub fn run(effect: &mut dyn crate::Effect, input: &[f32], ctx: Context) -> Vec<f32> {
        let mut out = input.to_vec();
        let mut c = ctx;
        for block in out.chunks_mut(512) {
            effect.process(block, &c);
            c.beat += (block.len() / 2) as f64 * c.bpm / 60.0 / f64::from(RATE);
        }
        out
    }
}

#[cfg(test)]
mod lfo_start_tests {
    use super::LfoStart;
    use crate::Context;

    fn at(beat: f64) -> Context {
        Context {
            bpm: 120.0,
            beat,
            beat_end: beat,
        }
    }

    #[test]
    fn a_reset_just_after_a_half_beat_restarts_on_it() {
        let mut s = LfoStart::default();
        s.reset();
        assert!(s.begin(&at(2.6), 4.0, f64::INFINITY));
        assert!((s.beat(2.6) - 0.1).abs() < 1e-9);
    }

    #[test]
    fn a_late_reset_waits_for_the_next_half_beat() {
        let mut s = LfoStart::default();
        s.reset();
        s.begin(&at(2.9), 4.0, f64::INFINITY);
        assert!((s.beat(2.95) - 2.95).abs() < 1e-9, "old cycle goes on");
        assert!(s.beat(3.0).abs() < 1e-9);
        assert!((s.beat(3.25) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn the_gater_window_is_half_of_a_half_beat_at_most() {
        let mut s = LfoStart::default();
        s.reset();
        s.begin(&at(2.8), 1.0, 0.5);
        assert!((s.beat(2.9) - 2.9).abs() < 1e-9);
    }

    #[test]
    fn switching_on_counts_from_the_half_beat_just_passed() {
        let mut s = LfoStart::default();
        s.start();
        assert!(!s.begin(&at(5.7), 4.0, f64::INFINITY));
        assert!((s.beat(5.7) - 0.2).abs() < 1e-9);
    }
}

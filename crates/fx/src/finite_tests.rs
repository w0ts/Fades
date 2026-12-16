//! A sample that is not a number never stays in an effect: the block is
//! silent, the effect starts over, and every other channel plays on.

use super::mixer_fx::MixerFx;
use super::pad_fx::{PadFxType, PadPreset};
use super::pad_host::{self, PadCommand, ReleaseKind};
use super::*;

const RATE: u32 = 48_000;
const FRAMES: usize = 512;
const BAD: [f32; 2] = [f32::NAN, f32::INFINITY];
const PARTS: [EffectKind; 15] = [
    EffectKind::PartTrans,
    EffectKind::PartEcho,
    EffectKind::PartCoilEcho,
    EffectKind::PartBeatFilter,
    EffectKind::PartBeatFlanger,
    EffectKind::PartBeatPhaser,
    EffectKind::PartPan,
    EffectKind::PartBeatDelay,
    EffectKind::PartMultiTap,
    EffectKind::PartRoll,
    EffectKind::PartSlipRoll,
    EffectKind::PartReverseRoll,
    EffectKind::PartReleaseBrake,
    EffectKind::PartReleaseEcho,
    EffectKind::PartBackSpin,
];

const PADS: [PadFxType; 24] = [
    PadFxType::Delay,
    PadFxType::RevDelay,
    PadFxType::Echo,
    PadFxType::CoilEcho,
    PadFxType::Reverb,
    PadFxType::Trans,
    PadFxType::FilterLfo,
    PadFxType::Flanger,
    PadFxType::Phaser,
    PadFxType::Pan,
    PadFxType::Roll,
    PadFxType::SlipRoll,
    PadFxType::RevRoll,
    PadFxType::MtDelay,
    PadFxType::Crush,
    PadFxType::Space,
    PadFxType::DubEcho,
    PadFxType::Pitch,
    PadFxType::Sweep,
    PadFxType::Noise,
    PadFxType::GateComp,
    PadFxType::VBrake,
    PadFxType::ReleaseEcho,
    PadFxType::Backspin,
];

/// Block `b`'s place in the beat, at 240 BPM.
fn ctx(b: usize) -> Context {
    let beats = |b: usize| (b * FRAMES) as f64 * 4.0 / f64::from(RATE);
    Context {
        bpm: 240.0,
        beat: beats(b),
        beat_end: beats(b + 1),
    }
}

fn block(b: usize) -> Vec<f32> {
    (0..FRAMES)
        .flat_map(|i| {
            let v = ((b * FRAMES + i) as f32 * 0.05).sin() * 0.3;
            [v, -v]
        })
        .collect()
}

fn finite(x: &[f32]) -> bool {
    x.iter().all(|v| v.is_finite())
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// Feeds `fx` a bad sample, makes it start over, and listens for two
/// seconds.
fn recovers(fx: &mut dyn Effect, bad: f32, case: &str) {
    fx.set_active(true);
    for b in 0..20 {
        fx.process(&mut block(b), &ctx(b));
    }
    let mut hurt = block(20);
    hurt[100] = bad;
    fx.process(&mut hurt, &ctx(20));
    fx.start_over();
    let mut loudest = 0.0f32;
    for b in 21..208 {
        let mut buf = block(b);
        fx.process(&mut buf, &ctx(b));
        assert!(finite(&buf), "{case}: block {b}");
        loudest = loudest.max(peak(&buf));
    }
    assert!(loudest < 100.0, "{case}: {loudest}");
}

#[test]
fn every_effect_is_rid_of_a_bad_sample_once_it_starts_over() {
    for kind in EffectKind::ALL.into_iter().chain(PARTS) {
        for bad in BAD {
            for buttons in [false, true] {
                for value in [0.2, 0.8] {
                    let mut fx = create(kind, RATE);
                    for i in 0..3 {
                        fx.set_param(i, value);
                        // The last button freezes or reverses some of them.
                        fx.set_button(i, buttons && i < 2);
                    }
                    let case = format!("{kind:?} {bad} {buttons} {value}");
                    recovers(fx.as_mut(), bad, &case);
                }
            }
        }
    }
}

#[test]
fn every_mixer_effect_costs_its_channel_one_block() {
    for kind in MixerFx::ALL {
        for bad in BAD {
            let mut rack = Rack::new(RATE);
            for channel in 0..2 {
                rack.handle(Command::MixerFxSelect(channel, Some(kind)));
                rack.handle(Command::MixerFxOn(channel, true));
                rack.handle(Command::MixerFxKnob(channel, 0.6));
            }
            let mut well = 0.0f32;
            for b in 0..200 {
                let mut hurt = block(b);
                if b == 20 {
                    hurt[100] = bad;
                }
                rack.process_mixer_fx(0, &mut hurt, &ctx(b));
                let mut other = block(b);
                rack.process_mixer_fx(1, &mut other, &ctx(b));
                assert!(finite(&hurt) && finite(&other), "{kind:?} {bad}: block {b}");
                if b > 20 {
                    well = well.max(peak(&hurt));
                }
            }
            assert!(well > 0.01, "{kind:?} {bad}: it plays again");
        }
    }
}

/// A rack with a delay in unit 0 on channels 0 and 1, routed as told.
fn delayed(routing: Routing) -> Rack {
    let mut rack = Rack::new(RATE);
    for command in [
        Command::SetRouting(0, routing),
        Command::SetEffect {
            unit: 0,
            slot: 0,
            effects: std::array::from_fn(|_| create(EffectKind::Delay, RATE)),
        },
        Command::SetSlotOn(0, 0, true),
        Command::SetAmount(0, 0, 0.6),
        Command::SetOn(0, true),
    ] {
        rack.handle(command);
    }
    for channel in 0..2 {
        rack.handle(Command::Assign {
            channel,
            unit: 0,
            on: true,
        });
    }
    rack
}

fn play(rack: &mut Rack, routing: Routing, channel: usize, buf: &mut [f32], ctx: &Context) {
    match routing {
        Routing::Insert => rack.process(channel, buf, ctx),
        Routing::PostFader => rack.process_post_fader(channel, buf, ctx),
        Routing::Send => rack.process_send(0, buf, ctx),
    }
}

#[test]
fn a_unit_costs_one_channel_one_block_and_the_others_nothing() {
    for routing in [Routing::Insert, Routing::PostFader] {
        for bad in BAD {
            let (mut hurt, mut well) = (delayed(routing), delayed(routing));
            for b in 0..200 {
                let mut first = block(b);
                if b == 20 {
                    first[100] = bad;
                }
                play(&mut hurt, routing, 0, &mut first, &ctx(b));
                assert!(finite(&first), "{routing:?} {bad}: block {b}");
                if b == 20 {
                    assert!(peak(&first) == 0.0, "{routing:?}: silent");
                }
                let mut second = block(b);
                play(&mut hurt, routing, 1, &mut second, &ctx(b));
                let mut plain = block(b);
                play(&mut well, routing, 0, &mut plain, &ctx(b));
                let mut expected = block(b);
                play(&mut well, routing, 1, &mut expected, &ctx(b));
                assert!(second == expected, "{routing:?} {bad}: block {b}");
            }
        }
    }
}

#[test]
fn a_send_unit_gives_silence_for_one_block() {
    let mut rack = delayed(Routing::Send);
    for b in 0..200 {
        let mut bus = block(b);
        if b == 20 {
            bus[100] = f32::NAN;
        }
        rack.process_send(0, &mut bus, &ctx(b));
        assert!(finite(&bus), "block {b}");
        assert!((peak(&bus) == 0.0) == (b == 20), "block {b}");
    }
}

#[test]
fn every_pad_effect_costs_its_channel_one_block() {
    for kind in PADS {
        assert!(pad_host::plays(kind));
        let preset = PadPreset {
            kind,
            beat: 0.5,
            level: 60,
            color: 40,
            room: 50,
            hold: false,
        };
        let effect = pad_host::effect(&preset, RATE);
        let release = pad_host::release_kind(kind);
        let params = pad_host::params(&preset);
        let mut rack = Rack::new(RATE);
        let command = match release {
            Some(kind) => PadCommand::StartRelease { kind, params },
            None => PadCommand::Start {
                layer: 0,
                effect,
                params,
                quantized: false,
                tail: true,
            },
        };
        rack.handle(Command::Pad(0, command));
        let fades = matches!(release, Some(ReleaseKind::Brake | ReleaseKind::BackSpin));
        let mut after = 0.0f32;
        for b in 0..200 {
            let mut buf = block(b);
            if b == 5 {
                buf[100] = f32::NAN;
            }
            rack.process(0, &mut buf, &ctx(b));
            assert!(finite(&buf), "{kind:?}: block {b}");
            if b > 5 {
                after = after.max(peak(&buf));
            }
        }
        assert!(fades || after > 0.01, "{kind:?}: it plays again");
    }
}

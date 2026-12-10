use super::*;

const RATE: u32 = 48_000;

fn ctx() -> Context {
    Context {
        bpm: 120.0,
        beat: 0.0,
        beat_end: 0.0,
    }
}

fn tone(frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * 0.05).sin() * 0.5;
            [v, v]
        })
        .collect()
}

fn effects(kind: EffectKind) -> [Box<dyn Effect>; CHANNELS] {
    std::array::from_fn(|_| create(kind, RATE))
}

fn run(rack: &mut Rack, channel: usize, input: &[f32], blocks: usize) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..blocks {
        let mut buf = input.to_vec();
        rack.process(channel, &mut buf, &ctx());
        out = buf;
    }
    out
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

#[test]
fn unassigned_or_off_units_are_transparent() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::LoFi),
    });
    rack.handle(Command::SetSlotOn(0, 0, true));
    rack.handle(Command::SetAmount(0, 0, 1.0));
    let input = tone(512);
    assert_eq!(run(&mut rack, 0, &input, 5), input, "not assigned");
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    assert_eq!(run(&mut rack, 0, &input, 5), input, "unit off");
}

#[test]
fn group_slot_applies_its_effect_with_a_fade() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 1,
        slot: 2,
        effects: effects(EffectKind::LoFi),
    });
    rack.handle(Command::SetAmount(1, 2, 1.0));
    rack.handle(Command::SetSlotOn(1, 2, true));
    rack.handle(Command::SetOn(1, true));
    rack.handle(Command::Assign {
        channel: 3,
        unit: 1,
        on: true,
    });
    let input = tone(512);
    let mut first = input.clone();
    rack.process(3, &mut first, &ctx());
    assert!(
        (first[0] - input[0]).abs() < 0.05,
        "starts nearly dry (fade-in)"
    );
    let out = run(&mut rack, 3, &input, 10);
    let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
    assert!(rms(&diff) > 0.01, "effect audible after the fade");
    assert_eq!(run(&mut rack, 0, &input, 2), input);
}

#[test]
fn dry_wet_zero_is_dry() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::LoFi),
    });
    rack.handle(Command::SetMode(0, Mode::Single));
    rack.handle(Command::SetParam(0, 0, 1.0));
    rack.handle(Command::SetParam(0, 2, 1.0));
    rack.handle(Command::SetParam(0, 1, 1.0));
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::SetDryWet(0, 0.0));
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    let input = tone(512);
    let out = run(&mut rack, 0, &input, 20);
    let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
    assert!(rms(&diff) < 1e-4);
    rack.handle(Command::SetDryWet(0, 1.0));
    let out = run(&mut rack, 0, &input, 20);
    let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
    assert!(rms(&diff) > 0.05);
}

#[test]
fn single_effects_with_their_own_law_take_the_dry_wet() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::Delay),
    });
    rack.handle(Command::SetMode(0, Mode::Single));
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    rack.handle(Command::SetDryWet(0, 0.5));
    let input = tone(256);
    let out = run(&mut rack, 0, &input, 4);
    let diff: Vec<f32> = out.iter().zip(&input).map(|(a, b)| a - b).collect();
    assert!(rms(&diff) < 1e-3, "dry whole, no echo yet");
    rack.handle(Command::SetDryWet(0, 1.0));
    let out = run(&mut rack, 0, &input, 20);
    assert!(rms(&out) < 1e-3);
}

#[test]
fn listening_effects_record_while_their_slot_is_off() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::PartBackSpin),
    });
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    let input = tone(512);
    let out = run(&mut rack, 0, &input, 100);
    assert_eq!(out, input);
    rack.handle(Command::SetSlotOn(0, 0, true));
    let out = run(&mut rack, 0, &vec![0.0; 2 * 512], 10);
    assert!(rms(&out) > 0.05, "the past, not silence");
}

#[test]
fn first_bank_effects_show_their_controls_mirrored() {
    let info = EffectKind::Flanger.info();
    assert_eq!(info.params, ["SPREAD", "FEEDB", "RATE"]);
    assert_eq!(info.buttons, ["RST", "UP", "FR.R"]);
    assert!((info.defaults[2] - 0.373).abs() < 1e-6);
    assert_eq!(EffectKind::Delay.info().params, ["TIME", "FEEDB", "FILTER"]);
    assert!(!EffectKind::Delay.mirrored());
    assert_eq!(EffectKind::Delay.time_knob(), Some(0), "TIME");
    assert_eq!(EffectKind::Reverb.time_knob(), Some(0), "SIZE");
    assert_eq!(EffectKind::Flanger.time_knob(), Some(2), "RATE");
    assert_eq!(EffectKind::ReverseDelay.time_knob(), Some(0), "BEAT");
    assert_eq!(EffectKind::None.time_knob(), None);
    for kind in EffectKind::ALL {
        if let Some(knob) = kind.time_knob() {
            let name = kind.info().params[knob];
            let time = ["BEAT", "TIME", "RATE", "SIZE", "LENGTH", "SPEED", "B.SPD"];
            assert!(time.contains(&name), "{kind:?} shows {name}");
        }
    }
    assert_eq!(EffectKind::Gater.info().buttons, ["RST", "MTE", "STT"]);
}

#[test]
fn removed_effects_load_as_their_nearest_kept_kind() {
    let load = |name: &str| serde_json::from_str::<EffectKind>(&format!("\"{name}\"")).ok();
    for name in [
        "FilterDelay",
        "Echo",
        "PingPong",
        "PitchEcho",
        "LowCutPitchEcho",
        "CoilEcho",
        "LowCutEcho",
        "DelayT3",
        "TapeDelay",
        "BeatDelay",
        "MultiTapDelay",
        "ReleaseEcho",
        "RampDelay",
    ] {
        assert_eq!(load(name), Some(EffectKind::Delay), "{name}");
    }
    for name in ["Fdn8Reverb", "ReverbT3", "GlassReverb", "BeatReverb"] {
        assert_eq!(load(name), Some(EffectKind::Reverb), "{name}");
    }
    for name in [
        "Filter",
        "LadderFilter",
        "SvfLfo",
        "BeatFilter",
        "PeakFilter",
        "FormantFilter",
        "BeatChopper",
        "Ringmod",
        "Turntable",
        "Slicer",
        "BeatPitch",
        "TransposeStretch",
        "Roll",
        "VinylBrake",
        "BackSpin",
        "ShepardJet",
        "Drive",
        "StepStutter",
        "BarberPole",
        "FlangerPulse",
        "PhaserHold",
        "Trans",
        "Pan",
        "BeatFlanger",
        "BeatPhaser",
        "Stretch",
        "MacroTunnel",
        "MacroLaserCut",
        "MacroZapCut",
        "MacroBassMachine",
        "MacroStretchFast",
        "MacroStretchSlow",
        "MacroPolar",
        "MacroHorizon",
        "MacroZap",
        "MacroDark",
        "MacroFlight",
        "RisingEcho",
        "ReverseGrain",
        "MacroGrainSweep",
        "MacroGrainPhase",
    ] {
        assert_eq!(load(name), Some(EffectKind::None), "{name}");
    }
    for kind in EffectKind::ALL {
        let saved = serde_json::to_string(&kind).unwrap_or_default();
        assert_eq!(load(saved.trim_matches('"')), Some(kind), "{kind:?}");
        assert!(!kind.is_part(), "{kind:?} offered");
    }
}

#[test]
fn the_pieces_are_never_saved_or_loaded() {
    assert!(EffectKind::PartEcho.is_part() && EffectKind::PartBackSpin.is_part());
    assert!(serde_json::to_string(&EffectKind::PartEcho).is_err());
    assert!(serde_json::from_str::<EffectKind>("\"PartEcho\"").is_err());
}

fn retired_kind(old: Option<Retired>) -> EffectKind {
    match old {
        Some(Retired::Effects(e)) => e[0].kind(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn replaced_effects_are_handed_back() {
    let mut rack = Rack::new(RATE);
    let old = rack.handle(Command::SetEffect {
        unit: 0,
        slot: 1,
        effects: effects(EffectKind::Delay),
    });
    assert_eq!(retired_kind(old), EffectKind::None);
    let old = rack.handle(Command::SetEffect {
        unit: 0,
        slot: 1,
        effects: effects(EffectKind::Gater),
    });
    assert_eq!(retired_kind(old), EffectKind::Delay);
    let rejected = rack.handle(Command::SetEffect {
        unit: 9,
        slot: 0,
        effects: effects(EffectKind::Gater),
    });
    assert!(
        rejected.is_some(),
        "out-of-range commands still return their instances"
    );
    assert_eq!(rack.state().units[0].slots[1].kind, EffectKind::Gater);
}

#[test]
fn single_mode_uses_the_effect_defaults_and_params() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetMode(2, Mode::Single));
    rack.handle(Command::SetEffect {
        unit: 2,
        slot: 0,
        effects: effects(EffectKind::Delay),
    });
    assert_eq!(
        rack.state().units[2].params,
        EffectKind::Delay.info().defaults
    );
    rack.handle(Command::SetParam(2, 1, 0.9));
    rack.handle(Command::SetButton(2, 0, true));
    let s = rack.state().units[2];
    assert!((s.params[1] - 0.9).abs() < 1e-6 && s.buttons[0]);
}

#[test]
fn every_effect_is_finite_and_quiet_at_zero() {
    for kind in EffectKind::ALL {
        let mut e = create(kind, RATE);
        e.set_amount(kind.info().neutral_amount);
        let input = tone(4_800);
        let mut buf = input.clone();
        for block in buf.chunks_mut(512) {
            e.process(block, &ctx());
        }
        assert!(buf.iter().all(|v| v.is_finite()), "{kind:?}");
        if !kind.info().group_mix {
            continue;
        }
        let diff: Vec<f32> = buf[2 * 2_400..]
            .iter()
            .zip(&input[2 * 2_400..])
            .map(|(a, b)| a - b)
            .collect();
        assert!(
            rms(&diff) < 0.01,
            "{kind:?} not transparent at its neutral amount: {}",
            rms(&diff)
        );
    }
}

fn delay_rack(amount: f32) -> Rack {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::Delay),
    });
    rack.handle(Command::SetAmount(0, 0, amount));
    rack.handle(Command::SetSlotOn(0, 0, true));
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    rack
}

fn tail_after(off: impl FnOnce(&mut Rack), seconds: f32) -> Vec<f32> {
    let mut rack = delay_rack(1.0);
    let mut burst = tone(4_800);
    rack.process(0, &mut burst, &ctx());
    off(&mut rack);
    let mut out = Vec::new();
    for _ in 0..(seconds * RATE as f32 / 512.0) as usize {
        let mut block = vec![0.0; 1_024];
        rack.process(0, &mut block, &ctx());
        out.extend(block);
    }
    out
}

#[test]
fn switching_a_delay_off_lets_its_echoes_ring_out() {
    for (label, out) in [
        (
            "slot off",
            tail_after(
                |r| {
                    r.handle(Command::SetSlotOn(0, 0, false));
                },
                3.0,
            ),
        ),
        (
            "unit off",
            tail_after(
                |r| {
                    r.handle(Command::SetOn(0, false));
                },
                3.0,
            ),
        ),
        (
            "deck unassigned",
            tail_after(
                |r| {
                    r.handle(Command::Assign {
                        channel: 0,
                        unit: 0,
                        on: false,
                    });
                },
                3.0,
            ),
        ),
    ] {
        let second = &out[2 * 24_000..2 * 48_000];
        assert!(rms(second) > 1e-3, "{label}: tail cut");
        let late = &out[out.len() - 2 * 24_000..];
        assert!(rms(late) < rms(second), "{label}: tail does not decay");
    }
}

#[test]
fn new_input_is_not_echoed_after_switch_off() {
    let mut rack = delay_rack(1.0);
    rack.handle(Command::SetSlotOn(0, 0, false));
    let mut silence = vec![0.0; 1_024];
    for _ in 0..10 {
        rack.process(0, &mut silence, &ctx());
    }
    let mut burst = tone(4_800);
    let input = burst.clone();
    rack.process(0, &mut burst, &ctx());
    assert_eq!(burst, input, "dry while off");
    let mut after = vec![0.0; 2 * 24_000];
    rack.process(0, &mut after[..8_192], &ctx());
    for chunk in after.chunks_mut(1_024) {
        rack.process(0, chunk, &ctx());
    }
    assert!(after.iter().all(|v| v.abs() < 1e-6), "echo of new input");
}

#[test]
fn tails_eventually_stop_being_processed() {
    let out = tail_after(
        |r| {
            r.handle(Command::SetOn(0, false));
        },
        80.0,
    );
    assert!(
        out[out.len() - 2_048..].iter().all(|&v| v == 0.0),
        "tail ends in exact silence"
    );
}

#[test]
fn effects_without_tails_stop_quickly() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::LoFi),
    });
    rack.handle(Command::SetAmount(0, 0, 0.5));
    rack.handle(Command::SetSlotOn(0, 0, true));
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    let input = tone(512);
    let _ = run(&mut rack, 0, &input, 50);
    rack.handle(Command::SetSlotOn(0, 0, false));
    let out = run(&mut rack, 0, &input, 20);
    assert_eq!(out, input, "repeats stop after the short fade");
}

fn lofi_unit(channel: usize) -> Rack {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetEffect {
        unit: 0,
        slot: 0,
        effects: effects(EffectKind::LoFi),
    });
    rack.handle(Command::SetAmount(0, 0, 1.0));
    rack.handle(Command::SetSlotOn(0, 0, true));
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel,
        unit: 0,
        on: true,
    });
    rack
}

#[test]
fn each_unit_runs_only_in_its_routing_stage() {
    let input = tone(512);
    let mut rack = lofi_unit(1);
    assert_ne!(run(&mut rack, 1, &input, 5), input, "insert by default");

    rack.handle(Command::SetRouting(0, Routing::PostFader));
    assert_eq!(rack.routing(0), Routing::PostFader);
    assert_eq!(
        run(&mut rack, 1, &input, 5),
        input,
        "not in the insert stage"
    );
    let mut post = input.clone();
    for _ in 0..5 {
        post.copy_from_slice(&input);
        rack.process_post_fader(1, &mut post, &ctx());
    }
    assert_ne!(post, input, "in the post-fader stage");
}

#[test]
fn a_send_unit_processes_its_bus_whatever_decks_feed_it() {
    let input = tone(512);
    let mut rack = lofi_unit(2);
    rack.handle(Command::SetRouting(0, Routing::Send));
    assert_eq!(
        run(&mut rack, 2, &input, 5),
        input,
        "not inserted on the deck"
    );
    let mut bus = input.clone();
    for _ in 0..5 {
        bus.copy_from_slice(&input);
        rack.process_send(0, &mut bus, &ctx());
    }
    assert_ne!(bus, input, "the bus goes through the unit");

    rack.handle(Command::SetDryWet(0, 0.0));
    for _ in 0..20 {
        bus.copy_from_slice(&input);
        rack.process_send(0, &mut bus, &ctx());
    }
    let diff: Vec<f32> = bus.iter().zip(&input).map(|(a, b)| a - b).collect();
    assert!(rms(&diff) < 1e-4, "{}", rms(&diff));
}

fn kit_players(rate: u32) -> [Box<DrumMachine>; CHANNELS] {
    let sound = pattern::Sound {
        name: "click".into(),
        samples: vec![1.0; 2000].into(),
        rate: rate as f32,
        level: 1.0,
        patterns: [pattern::Steps {
            bits: 0b0001_0001_0001_0001,
            per_beat: 4,
        }; pattern::PATTERNS],
    };
    std::array::from_fn(|_| Box::new(DrumMachine::new(std::slice::from_ref(&sound), rate)))
}

#[test]
fn drum_machine_mode_adds_its_sounds_to_assigned_decks_only() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetMode(0, Mode::DrumMachine));
    assert!(matches!(
        rack.handle(Command::SetKit {
            unit: 0,
            players: kit_players(RATE),
        }),
        Some(Retired::Patterns(_))
    ));
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel: 1,
        unit: 0,
        on: true,
    });
    let mut beat = 0.0;
    let mut heard = [0.0f32; 2];
    for _ in 0..60 {
        let ctx = Context {
            bpm: 120.0,
            beat,
            beat_end: beat + 0.02,
        };
        beat += 0.02;
        for (ch, h) in heard.iter_mut().enumerate() {
            let mut buf = vec![0.0; 960];
            rack.process(ch, &mut buf, &ctx);
            *h = h.max(buf.iter().copied().fold(0.0, f32::max));
        }
    }
    assert_eq!(heard[0], 0.0, "deck A not assigned");
    assert!(heard[1] > 0.4, "deck B hears the kit at D/W {}", heard[1]);
    assert!(rack.state().units[0].pattern.step.is_some());
}

#[test]
fn pattern_controls_are_kept_for_a_new_kit() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::PatternKnob(2, 1, 0.75));
    rack.handle(Command::PatternDuck(2, true));
    rack.handle(Command::SetKit {
        unit: 2,
        players: kit_players(RATE),
    });
    let p = rack.state().units[2].pattern;
    assert_eq!(p.knobs, [1.0, 0.75, 0.0]);
    assert!(p.duck);
    rack.handle(Command::PatternSound(2, 5));
    assert_eq!(
        rack.state().units[2].pattern.sound,
        0,
        "no sound 6 in the kit"
    );
}

#[test]
fn slots_show_a_short_name() {
    assert_eq!(
        EffectKind::Delay.short_name(),
        EffectKind::Delay.info().name
    );
    for kind in EffectKind::ALL {
        assert!(
            kind.short_name().len() <= 12,
            "{} too long",
            kind.short_name()
        );
    }
}

fn hits(buf: &[f32], offset: usize, out: &mut Vec<usize>) {
    for i in 1..buf.len() / 2 {
        if buf[2 * i] - buf[2 * i - 2] > 0.2 {
            out.push(offset + i);
        }
    }
}

#[test]
fn a_drum_machine_assigned_again_plays_in_step_with_the_other_deck() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetMode(0, Mode::DrumMachine));
    rack.handle(Command::SetKit {
        unit: 0,
        players: kit_players(RATE),
    });
    rack.handle(Command::SetOn(0, true));
    let assign = |rack: &mut Rack, channel, on| {
        rack.handle(Command::Assign {
            channel,
            unit: 0,
            on,
        });
    };
    assign(&mut rack, 0, true);
    let frames = 480;
    let per_block = 120.0 / 60.0 * frames as f64 / f64::from(RATE);
    let mut beat = 0.37;
    let mut heard: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for b in 0..400 {
        if b == 37 || b == 160 {
            assign(&mut rack, 1, true);
        }
        if b == 120 {
            assign(&mut rack, 1, false);
        }
        let ctx = Context {
            bpm: 120.0,
            beat,
            beat_end: beat + per_block,
        };
        beat += per_block;
        for (ch, h) in heard.iter_mut().enumerate() {
            let mut buf = vec![0.0; 2 * frames];
            rack.process(ch, &mut buf, &ctx);
            if b >= 200 {
                hits(&buf, b * frames, h);
            }
        }
    }
    assert!(!heard[0].is_empty(), "the kit plays");
    assert_eq!(heard[0], heard[1], "both decks hit together");
}

#[test]
fn the_drum_machine_follows_the_master_clock_not_its_deck() {
    let mut rack = Rack::new(RATE);
    rack.handle(Command::SetMode(0, Mode::DrumMachine));
    rack.handle(Command::SetKit {
        unit: 0,
        players: kit_players(RATE),
    });
    rack.handle(Command::SetOn(0, true));
    rack.handle(Command::Assign {
        channel: 0,
        unit: 0,
        on: true,
    });
    let frames = 480;
    let per_block = 120.0 / 60.0 * frames as f64 / f64::from(RATE);
    let mut beat = 0.0;
    let mut heard = Vec::new();
    for b in 0..200 {
        rack.set_clock(Context {
            bpm: 120.0,
            beat,
            beat_end: beat + per_block,
        });
        beat += per_block;
        let deck = Context {
            bpm: 97.0,
            beat: 5.3,
            beat_end: 5.3,
        };
        let mut buf = vec![0.0; 2 * frames];
        rack.process(0, &mut buf, &deck);
        hits(&buf, b * frames, &mut heard);
    }
    let beats: Vec<_> = heard.into_iter().filter(|&h| h > 0).collect();
    assert_eq!(beats.len(), 4, "{beats:?}");
    for (n, h) in beats.into_iter().enumerate() {
        assert!(h.abs_diff((n + 1) * 24_000) <= 1, "on the master beat: {h}");
    }
}

#[test]
fn a_pad_beat_sets_the_knob_that_picks_its_nearest_length() {
    use effects::{LFO_BEATS, NOTE_BEATS, knob_of, nearest_beat, pick};
    for table in [&NOTE_BEATS[..], &LFO_BEATS[..]] {
        for beats in [0.05, 0.25, 0.3, 1.0, 3.0, 16.0, 40.0] {
            let knob = knob_of(table, beats);
            assert!((0.0..=1.0).contains(&knob));
            assert_eq!(pick(table, knob), nearest_beat(table, beats), "{beats}");
        }
    }
}

/// `kind` set from a pad of `beats` and `room` at full level, fed a tone
/// for a second: the second half of what it gives.
fn from_pad(kind: EffectKind, beats: f64, room: f32) -> Vec<f32> {
    let mut fx = create(kind, RATE);
    fx.set_active(true);
    fx.set_pad(&PadParams {
        beats,
        level: 1.0,
        room,
        color: 0.5,
    });
    let input = tone(256);
    let mut out = Vec::new();
    // 120 BPM: two beats a second.
    let step = 256.0 * 2.0 / f64::from(RATE);
    for block in 0..(RATE as usize / 256) {
        let mut buf = input.clone();
        let beat = block as f64 * step;
        let at = Context {
            beat,
            beat_end: beat + step,
            ..ctx()
        };
        fx.process(&mut buf, &at);
        out.extend(buf);
    }
    out.split_off(out.len() / 2)
}

#[test]
fn the_rebuilt_effects_play_from_a_pad_and_follow_its_beat_or_room() {
    use EffectKind as K;
    for (kind, a, b) in [
        (K::Delay, (0.25, 0.5), (1.0, 0.5)),
        (K::Chorus, (0.25, 0.5), (4.0, 0.5)),
        (K::Reverb, (1.0, 0.1), (1.0, 0.9)),
        (K::SmoothGater, (0.125, 0.5), (1.0, 0.5)),
    ] {
        let first = from_pad(kind, a.0, a.1);
        let second = from_pad(kind, b.0, b.1);
        assert!(
            first.iter().chain(&second).all(|v| v.is_finite()),
            "{kind:?}"
        );
        assert!(rms(&first) > 0.01, "{kind:?} sounds from a pad");
        let apart = first
            .iter()
            .zip(&second)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max);
        assert!(apart > 1e-3, "{kind:?} follows the pad: {apart}");
    }
}

#[test]
fn saved_names_of_the_removed_modifiers_load_as_empty_slots() {
    let kinds: Vec<EffectKind> =
        serde_json::from_str(r#"["Delay", "ModFilter", "ModDecay", "Reverb"]"#).unwrap();
    assert_eq!(
        kinds,
        [
            EffectKind::Delay,
            EffectKind::None,
            EffectKind::None,
            EffectKind::Reverb
        ]
    );
}

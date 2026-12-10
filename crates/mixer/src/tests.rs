use super::*;

const RATE: u32 = 48_000;

fn tone(freq: f64, frames: usize, amp: f32) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v =
                (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(RATE)).sin() as f32 * amp;
            [v, v]
        })
        .collect()
}

fn rms_left(x: &[f32]) -> f32 {
    let left: Vec<f32> = x.iter().step_by(2).copied().collect();
    (left.iter().map(|v| v * v).sum::<f32>() / left.len() as f32).sqrt()
}

fn run(mixer: &mut Mixer, sources: &[Vec<f32>], blocks: usize) -> (Vec<f32>, Vec<f32>) {
    let n = 512;
    let mut master = vec![0.0; 2 * n];
    let mut cue = vec![0.0; 2 * n];
    for b in 0..blocks {
        let mut bufs: Vec<Vec<f32>> = sources
            .iter()
            .map(|s| s[(b * 2 * n) % (s.len() - 2 * n)..][..2 * n].to_vec())
            .collect();
        let mut refs: Vec<&mut [f32]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
        mixer.process(&mut refs, &mut master, &mut cue);
    }
    (master, cue)
}

fn quiet_mixer() -> Mixer {
    let mut m = Mixer::new(RATE);
    m.handle(Command::MasterVolume(1.0));
    m.handle(Command::Limiter(false));
    m.handle(Command::Headroom(0.0));
    m
}

#[test]
fn unity_path_passes_signal() {
    let mut m = quiet_mixer();
    let (master, _) = run(&mut m, &[tone(1_000.0, 48_000, 0.5)], 20);
    assert!((rms_left(&master) - 0.5 / 2f32.sqrt()).abs() < 0.01);
}

#[test]
fn low_kill_removes_bass_only() {
    let mut m = quiet_mixer();
    m.handle(Command::Eq(0, Band::Low, 0.0));
    let (bass, _) = run(&mut m, &[tone(60.0, 48_000, 0.5)], 20);
    assert!(rms_left(&bass) < 0.02, "{}", rms_left(&bass));
    let (mid, _) = run(&mut m, &[tone(1_000.0, 48_000, 0.5)], 20);
    assert!(rms_left(&mid) > 0.33);
}

#[test]
fn filter_sweeps_cut_highs_and_lows() {
    let mut m = quiet_mixer();
    m.handle(Command::Filter(0, -0.8));
    let (out, _) = run(&mut m, &[tone(5_000.0, 48_000, 0.5)], 30);
    assert!(
        rms_left(&out) < 0.02,
        "low-pass left highs: {}",
        rms_left(&out)
    );
    m.handle(Command::Filter(0, 0.8));
    let (out, _) = run(&mut m, &[tone(60.0, 48_000, 0.5)], 30);
    assert!(
        rms_left(&out) < 0.02,
        "high-pass left lows: {}",
        rms_left(&out)
    );
}

#[test]
fn crossfader_and_assign() {
    let mut m = quiet_mixer();
    m.handle(Command::Assign(0, Assign::A));
    m.handle(Command::Assign(1, Assign::B));
    m.handle(Command::Crossfader(0.0));
    let sources = [tone(440.0, 48_000, 0.5), tone(1_000.0, 48_000, 0.0)];
    let (out, _) = run(&mut m, &sources, 20);
    assert!(rms_left(&out) > 0.34);
    m.handle(Command::Crossfader(1.0));
    let (out, _) = run(&mut m, &sources, 20);
    assert!(rms_left(&out) < 0.001);
}

#[test]
fn cue_bus_is_pre_fader() {
    let mut m = quiet_mixer();
    m.handle(Command::Fader(0, 0.0));
    m.handle(Command::Cue(0, true));
    m.handle(Command::CueVolume(1.0));
    let (master, cue) = run(&mut m, &[tone(440.0, 48_000, 0.5)], 20);
    assert!(rms_left(&master) < 0.001);
    assert!(rms_left(&cue) > 0.34);
    m.handle(Command::CueMix(1.0));
    let (_, cue) = run(&mut m, &[tone(440.0, 48_000, 0.5)], 20);
    assert!(
        rms_left(&cue) < 0.001,
        "cue mix fully on master, master silent"
    );
}

#[test]
fn limiter_prevents_clipping() {
    let mut m = Mixer::new(RATE);
    m.handle(Command::MasterVolume(1.0));
    m.handle(Command::Headroom(0.0));
    let loud = tone(100.0, 48_000, 0.9);
    let (out, _) = run(&mut m, &[loud.clone(), loud], 20);
    let peak = out.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    assert!(peak <= 1.0);
    assert!(m.state().limiter_db < -3.0);
}

#[test]
fn the_dynamics_button_cycles_and_reads_back() {
    assert_eq!(Dynamics::Off.next(), Dynamics::Limiter);
    assert_eq!(Dynamics::Limiter.next(), Dynamics::CompressorLimiter);
    assert_eq!(Dynamics::CompressorLimiter.next(), Dynamics::Off);
    for d in [
        Dynamics::Off,
        Dynamics::Limiter,
        Dynamics::CompressorLimiter,
    ] {
        assert_eq!(Dynamics::of(d.limits(), d.compresses()), d);
    }
    assert_eq!(
        Dynamics::of(false, true),
        Dynamics::Off,
        "no compressor without the limiter"
    );
}

#[test]
fn the_master_compressor_works_only_when_switched_on() {
    let loud = tone(100.0, 48_000, 0.9);
    let mut plain = Mixer::new(RATE);
    plain.handle(Command::MasterVolume(1.0));
    let (dry, _) = run(&mut plain, &[loud.clone(), loud.clone()], 20);
    assert!(
        plain.state().compressor_db.abs() < f32::EPSILON,
        "off: reports nothing"
    );
    let mut squeezed = Mixer::new(RATE);
    squeezed.handle(Command::MasterVolume(1.0));
    squeezed.handle(Command::Dynamics(Dynamics::CompressorLimiter));
    let (wet, _) = run(&mut squeezed, &[loud.clone(), loud], 20);
    assert!(
        squeezed.state().compressor_db < -1.0,
        "on: works on loud music"
    );
    let peak = |v: &[f32]| v.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    assert!(peak(&wet) <= peak(&dry) && peak(&wet) <= 1.0);
}

#[test]
fn meters_track_and_decay() {
    let mut m = quiet_mixer();
    run(&mut m, &[tone(440.0, 48_000, 0.5)], 5);
    let s = m.state();
    assert!((s.channel_peaks[0] - 0.5).abs() < 0.05);
    assert!(s.master_peak[0] > 0.4);
    run(&mut m, &[vec![0.0; 2 * 48_000]], 94);
    assert!(m.state().channel_peaks[0] < 0.07, "≈ 20 dB/s decay");
}

#[test]
fn ignores_out_of_range_channels() {
    let mut m = Mixer::new(RATE);
    m.handle(Command::Fader(9, 0.0));
    assert_eq!(m.state(), MixerState::default());
}

#[test]
fn club_filter_model_sweeps_and_bypasses_at_the_centre() {
    let mut m = quiet_mixer();
    m.handle(Command::FilterModel(FilterModel::Club));
    assert_eq!(m.state().filter_model, FilterModel::Club);
    let treble = tone(8_000.0, 48_000, 0.5);
    let (dry, _) = run(&mut m, std::slice::from_ref(&treble), 40);
    m.handle(Command::Filter(0, -0.8));
    let (filtered, _) = run(&mut m, std::slice::from_ref(&treble), 40);
    assert!(rms_left(&filtered) < 0.1 * rms_left(&dry));
    m.handle(Command::Filter(0, 0.0));
    let (centre, _) = run(&mut m, std::slice::from_ref(&treble), 40);
    assert!((rms_left(&centre) - rms_left(&dry)).abs() < 0.02 * rms_left(&dry));
}

#[test]
fn the_gain_sets_the_trim() {
    let mut m = quiet_mixer();
    let src = tone(1_000.0, 48_000, 0.1);
    let (unity, _) = run(&mut m, std::slice::from_ref(&src), 40);
    m.handle(Command::Gain(0, 6.0));
    let (boosted, _) = run(&mut m, std::slice::from_ref(&src), 40);
    let db = 20.0 * (rms_left(&boosted) / rms_left(&unity)).log10();
    assert!((db - 6.0).abs() < 0.2, "{db}");
}

#[test]
fn balance_and_mute() {
    assert_eq!(balance_gains(0.0), [1.0, 1.0]);
    assert_eq!(balance_gains(-1.0), [1.5, 0.0]);
    assert_eq!(balance_gains(0.5), [0.5, 1.25]);
    let mut m = quiet_mixer();
    let src = tone(1_000.0, 48_000, 0.1);
    m.handle(Command::Balance(0, 1.0));
    let (master, _) = run(&mut m, std::slice::from_ref(&src), 40);
    let right: Vec<f32> = master.iter().skip(1).step_by(2).copied().collect();
    assert!(rms_left(&master) < 1e-4);
    assert!(right.iter().any(|v| v.abs() > 0.1));
    m.handle(Command::Mute(0, true));
    let (master, _) = run(&mut m, std::slice::from_ref(&src), 40);
    assert!(master.iter().all(|v| v.abs() < 1e-4));
    assert!(m.state().channels[0].mute);
}

#[test]
fn mono_master_sums_both_sides() {
    let mut m = quiet_mixer();
    m.handle(Command::Balance(0, 1.0));
    m.handle(Command::MasterMono(true));
    let (master, _) = run(&mut m, &[tone(1_000.0, 48_000, 0.1)], 40);
    for frame in master.chunks(2) {
        assert!((frame[0] - frame[1]).abs() < 1e-6);
    }
    assert!(rms_left(&master) > 0.01);
}

#[test]
fn headroom_lowers_the_master() {
    let mut m = quiet_mixer();
    let src = tone(1_000.0, 48_000, 0.5);
    let (unity, _) = run(&mut m, std::slice::from_ref(&src), 20);
    m.handle(Command::Headroom(DEFAULT_HEADROOM_DB));
    let (lower, _) = run(&mut m, std::slice::from_ref(&src), 20);
    let db = 20.0 * (rms_left(&lower) / rms_left(&unity)).log10();
    assert!((db - DEFAULT_HEADROOM_DB).abs() < 0.05, "{db}");
}

#[test]
fn headroom_lowers_the_cue_bus_too() {
    let mut m = quiet_mixer();
    m.handle(Command::Fader(0, 0.0));
    m.handle(Command::Cue(0, true));
    m.handle(Command::CueVolume(1.0));
    let src = tone(440.0, 48_000, 0.5);
    let (_, unity) = run(&mut m, std::slice::from_ref(&src), 20);
    m.handle(Command::Headroom(-6.0));
    let (_, lower) = run(&mut m, std::slice::from_ref(&src), 20);
    let db = 20.0 * (rms_left(&lower) / rms_left(&unity)).log10();
    assert!((db + 6.0).abs() < 0.05, "{db}");
}

#[test]
fn four_band_eq_cuts_the_mid_high_band() {
    let mut m = quiet_mixer();
    m.handle(Command::EqModel(EqModel::FourBand));
    let src = tone(1_850.0, 48_000, 0.3);
    let (flat, _) = run(&mut m, std::slice::from_ref(&src), 40);
    m.handle(Command::Eq(0, Band::Mid, 0.0));
    let (cut, _) = run(&mut m, std::slice::from_ref(&src), 40);
    let db = 20.0 * (rms_left(&cut) / rms_left(&flat)).log10();
    assert!(db < -15.0, "{db}");
    assert_eq!(m.state().channels[0].eq[Band::Mid as usize], 0.0);
}

#[test]
fn wide_isolator_kills_the_low_band() {
    let mut m = quiet_mixer();
    m.handle(Command::EqModel(EqModel::WideIsolator));
    let src = tone(60.0, 48_000, 0.3);
    let (flat, _) = run(&mut m, std::slice::from_ref(&src), 40);
    m.handle(Command::Eq(0, Band::Low, 0.0));
    let (cut, _) = run(&mut m, std::slice::from_ref(&src), 40);
    let db = 20.0 * (rms_left(&cut) / rms_left(&flat)).log10();
    assert!(db < -15.0, "{db}");
    assert!(
        (rms_left(&flat) - 0.3 / 2f32.sqrt()).abs() < 0.02,
        "centred is flat"
    );
}

#[test]
fn ladder_filter_model_low_passes() {
    let mut m = quiet_mixer();
    m.handle(Command::FilterModel(FilterModel::Ladder));
    let src = tone(3_000.0, 48_000, 0.3);
    let (open, _) = run(&mut m, std::slice::from_ref(&src), 40);
    m.handle(Command::Filter(0, -1.0));
    let (closed, _) = run(&mut m, std::slice::from_ref(&src), 40);
    let db = 20.0 * (rms_left(&closed) / rms_left(&open)).log10();
    assert!(db < -40.0, "{db}");
}

#[test]
fn external_outputs_carry_each_channel_times_master_and_headroom() {
    let mut m = quiet_mixer();
    m.handle(Command::Headroom(-6.0));
    let mut a = vec![0.5f32; 2 * 512];
    let mut b = vec![-2.0f32; 2 * 512];
    for _ in 0..50 {
        a.fill(0.5);
        b.fill(-2.0);
        m.finish_external(&mut [&mut a, &mut b]);
    }
    let g = 10f32.powf(-6.0 / 20.0);
    assert!((a[0] - 0.5 * g).abs() < 1e-4, "{}", a[0]);
    assert!((b[0] + 1.0).abs() < 1e-6);
    assert!((m.state().master_peak[0] - 2.0 * g).abs() < 1e-3);
}

/// The master's left channel, sample by sample, for a steady level on
/// channel A while `command(block)` comes in before each 512-frame block,
/// as a controller's values arrive once per interface frame.
fn moved_once_a_block(command: impl Fn(usize) -> Option<Command>, blocks: usize) -> Vec<f32> {
    let mut m = quiet_mixer();
    let mut out = Vec::new();
    for block in 0..blocks {
        if let Some(c) = command(block) {
            m.handle(c);
        }
        let mut input = vec![0.25f32; 2 * 512];
        let mut master = vec![0.0; 2 * 512];
        let mut cue = vec![0.0; 2 * 512];
        m.process(&mut [&mut input], &mut master, &mut cue);
        out.extend(master.iter().step_by(2));
    }
    out
}

#[test]
fn controls_moved_once_a_block_glide_with_no_jump_at_the_block_s_start() {
    type Moved = (&'static str, fn(f32) -> Command);
    let settle = 40;
    let ramp = |block: usize| (block.saturating_sub(settle) as f32 * 0.04).min(0.8);
    let commands: [Moved; 4] = [
        ("fader", |v| Command::Fader(0, 0.2 + v)),
        ("gain", |v| Command::Gain(0, -12.0 + 15.0 * v)),
        ("low eq", |v| Command::Eq(0, Band::Low, 0.1 + v)),
        ("crossfader", |v| Command::Crossfader(0.9 - v)),
    ];
    for (name, command) in commands {
        let assign = |block: usize| {
            if block == 0 && name == "crossfader" {
                Some(Command::Assign(0, Assign::B))
            } else {
                Some(command(ramp(block)))
            }
        };
        let out = moved_once_a_block(assign, settle + 30);
        let moving = &out[settle * 512..];
        let largest_jump = moving
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        let block_step = moving
            .chunks(512)
            .map(|b| (b[b.len() - 1] - b[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(block_step > 0.005, "{name}: it moves ({block_step})");
        assert!(
            largest_jump < block_step / 50.0,
            "{name}: a jump of {largest_jump} against {block_step} a block"
        );
    }
}

/// Where the impulse of channel 0 peaks in the master and in the cue bus.
fn impulse_positions(m: &mut Mixer) -> (usize, usize) {
    m.handle(Command::Cue(0, true));
    m.handle(Command::CueVolume(1.0));
    m.handle(Command::CueMix(0.0));
    let n = 1024;
    let mut input = vec![0.0f32; 2 * n];
    input[2 * 100] = 0.3;
    input[2 * 100 + 1] = 0.3;
    let (mut master, mut cue) = (vec![0.0; 2 * n], vec![0.0; 2 * n]);
    let mut refs: Vec<&mut [f32]> = vec![input.as_mut_slice()];
    m.process(&mut refs, &mut master, &mut cue);
    let at = |x: &[f32]| {
        (0..n)
            .max_by(|&a, &b| x[2 * a].abs().total_cmp(&x[2 * b].abs()))
            .unwrap()
    };
    (at(&master), at(&cue))
}

#[test]
fn the_cue_bus_lands_on_the_same_sample_as_the_master() {
    for (name, setup) in [
        ("limiter off", Command::Limiter(false)),
        ("limiter", Command::Limiter(true)),
        (
            "transparent",
            Command::LimiterModel(LimiterModel::Transparent),
        ),
        ("classic", Command::LimiterModel(LimiterModel::Classic)),
    ] {
        let mut m = quiet_mixer();
        m.handle(Command::Limiter(true));
        m.handle(setup);
        // Past the fade of a changed setting.
        let silence = vec![0.0f32; 2 * 512];
        let (mut master, mut cue) = (vec![0.0; 2 * 512], vec![0.0; 2 * 512]);
        for _ in 0..8 {
            let mut bufs = silence.clone();
            let mut refs: Vec<&mut [f32]> = vec![bufs.as_mut_slice()];
            m.process(&mut refs, &mut master, &mut cue);
        }
        let (in_master, in_cue) = impulse_positions(&mut m);
        assert_eq!(in_master, in_cue, "{name}");
    }
}

fn noise(frames: usize) -> Vec<f32> {
    let mut state = 0x1234_5678_u32;
    (0..frames * 2)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        })
        .collect()
}

/// The filter alone: noise through a settled `ChannelFilter` at `knob`.
fn filtered(model: FilterModel, knob: f32, input: &[f32]) -> Vec<f32> {
    let mut f = ChannelFilter::new(f64::from(RATE));
    f.set(knob);
    let mut warm = input.to_vec();
    for _ in 0..4 {
        f.process(&mut warm, model, 0.5, f64::from(RATE));
    }
    let mut out = input.to_vec();
    f.process(&mut out, model, 0.5, f64::from(RATE));
    out
}

fn rms_db(out: &[f32], input: &[f32]) -> f32 {
    let p = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
    10.0 * (p(out) / p(input)).max(1e-30).log10()
}

const MODELS: [FilterModel; 3] = [
    FilterModel::Standard,
    FilterModel::Ladder,
    FilterModel::Club,
];

#[test]
fn filter_is_silent_at_both_ends() {
    let input = noise(48_000);
    for model in MODELS {
        for knob in [-1.0, 1.0] {
            let out = filtered(model, knob, &input);
            assert!(
                out.iter().all(|v| v.is_finite() && v.abs() < 1e-9),
                "{model:?} {knob}"
            );
        }
    }
}

#[test]
fn filter_centre_is_a_bit_exact_bypass() {
    let input = noise(48_000);
    for model in MODELS {
        let out = filtered(model, 0.0, &input);
        let worst = out
            .iter()
            .zip(&input)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        if model == FilterModel::Ladder {
            // The ladder's own ramp leaves a rounding residue (about -134 dB).
            assert!(worst < 1e-6, "{model:?} {worst}");
        } else {
            assert!(out == input, "{model:?} {worst}");
        }
    }
}

#[test]
fn filter_closes_steadily_towards_the_ends() {
    let input = noise(48_000);
    for model in [FilterModel::Standard, FilterModel::Ladder] {
        for sign in [-1.0f32, 1.0] {
            let levels: Vec<f32> = [0.5, 0.8, 0.9, 0.95, 0.97, 0.99, 1.0]
                .map(|k| rms_db(&filtered(model, sign * k, &input), &input))
                .to_vec();
            assert!(
                levels.windows(2).all(|w| w[1] < w[0]),
                "{model:?} {sign}: {levels:?}"
            );
        }
    }
}

#[test]
fn filter_just_short_of_the_end_is_quiet() {
    let input = noise(48_000);
    for model in MODELS {
        for knob in [-0.99, 0.99] {
            let db = rms_db(&filtered(model, knob, &input), &input);
            assert!(db < -15.0, "{model:?} {knob}: {db}");
        }
    }
}

#[test]
fn filter_jumps_without_clicks() {
    let input = tone(200.0, 48_000, 0.5);
    let step = |x: &[f32]| {
        x.chunks(2)
            .zip(x.chunks(2).skip(1))
            .map(|(a, b)| (b[0] - a[0]).abs())
            .fold(0.0, f32::max)
    };
    let limit = 2.0 * step(&input);
    for model in MODELS {
        for (from, to) in [
            (0.0, -1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (1.0, 0.0),
            (-1.0, 0.0),
        ] {
            let mut f = ChannelFilter::new(f64::from(RATE));
            f.set(from);
            let mut warm = input.clone();
            f.process(&mut warm, model, 0.5, f64::from(RATE));
            f.set(to);
            let mut out = input.clone();
            f.process(&mut out, model, 0.5, f64::from(RATE));
            assert!(
                out.iter()
                    .all(|v| v.is_finite() && (*v == 0.0 || v.is_normal()))
            );
            assert!(
                step(&out) <= limit,
                "{model:?} {from}->{to}: {} > {limit}",
                step(&out)
            );
        }
    }
}

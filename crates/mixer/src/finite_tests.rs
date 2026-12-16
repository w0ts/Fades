//! One sample that is not a number costs the block it is in, nothing more:
//! the channel plays again right after, and the others never notice.

use super::*;

const RATE: u32 = 48_000;
const FRAMES: usize = 256;
/// Blocks a fault may be heard (as silence) in: its own, and the next when a
/// look-ahead holds it back.
const FAULT: usize = 2;
const BAD: [f32; 3] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

const EQS: [EqModel; 7] = [
    EqModel::Isolator,
    EqModel::FourBand,
    EqModel::WideIsolator,
    EqModel::Classic,
    EqModel::ThreeCentre,
    EqModel::SweepingShelves,
    EqModel::WideBands,
];
const FILTERS: [FilterModel; 3] = [
    FilterModel::Standard,
    FilterModel::Club,
    FilterModel::Ladder,
];

fn block(freq: f32, b: usize) -> Vec<f32> {
    (0..FRAMES)
        .flat_map(|i| {
            let t = (b * FRAMES + i) as f32 / RATE as f32;
            let v = (std::f32::consts::TAU * freq * t).sin() * 0.3;
            [v, -v]
        })
        .collect()
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|v| v.to_bits()).collect()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn finite(x: &[f32]) -> bool {
    x.iter().all(|v| v.is_finite())
}

/// Channel 0 filtered and with its bass down, on headphones; channel 1 plain.
fn mixer(eq: EqModel, filter: FilterModel, fader: f32) -> Mixer {
    let mut m = Mixer::new(RATE);
    for command in [
        Command::EqModel(eq),
        Command::FilterModel(filter),
        Command::Filter(0, -0.4),
        Command::Eq(0, Band::Low, 0.3),
        Command::Fader(0, fader),
    ] {
        m.handle(command);
    }
    m
}

/// Plays block `b` (channel 0's sample `at` replaced by `bad`).
fn play(m: &mut Mixer, b: usize, bad: Option<(usize, f32)>) -> (Vec<f32>, Vec<f32>) {
    let (mut a, mut c) = (block(220.0, b), block(330.0, b));
    if let Some((at, bad)) = bad {
        a[at] = bad;
    }
    let (mut master, mut cue) = (vec![0.0; 2 * FRAMES], vec![0.0; 2 * FRAMES]);
    m.process(&mut [&mut a, &mut c], &mut master, &mut cue);
    (master, cue)
}

#[test]
fn a_bad_sample_in_a_channel_costs_that_channel_one_block() {
    for eq in EQS {
        for filter in FILTERS {
            for bad in BAD {
                let mut m = mixer(eq, filter, 1.0);
                m.handle(Command::Cue(0, true));
                for b in 0..30 {
                    play(&mut m, b, None);
                }
                let (master, cue) = play(&mut m, 30, Some((100, bad)));
                assert!(finite(&master) && finite(&cue), "{eq:?} {filter:?} {bad}");
                assert!(peak(&master) > 0.05, "the other channel plays on");
                for b in 31..40 {
                    let (master, cue) = play(&mut m, b, None);
                    assert!(finite(&master) && finite(&cue), "{eq:?} {filter:?} {bad}");
                    assert!(peak(&cue) > 0.01, "{eq:?} {filter:?}: it plays again");
                }
                let state = m.state();
                assert!(state.channel_peaks.iter().all(|p| p.is_finite()));
                assert!(state.master_peak.iter().all(|p| p.is_finite()));
            }
        }
    }
}

#[test]
fn the_other_channels_do_not_change_by_a_bit() {
    for eq in EQS {
        // The bad channel's fader is down: the master is the other one's.
        let mut hurt = mixer(eq, FilterModel::Standard, 0.0);
        let mut well = mixer(eq, FilterModel::Standard, 0.0);
        for b in 0..40 {
            let bad = (b == 30).then_some((7, f32::NAN));
            let (got, _) = play(&mut hurt, b, bad);
            let (expected, _) = play(&mut well, b, None);
            assert!(bits(&got) == bits(&expected), "{eq:?} block {b}");
        }
    }
}

/// `finish` on a master and headphones block, with `bad` in one of them.
fn finish(m: &mut Mixer, b: usize, bad: Option<(bool, f32)>) -> (Vec<f32>, Vec<f32>) {
    let (mut master, mut cue) = (block(220.0, b), block(330.0, b));
    if let Some((in_master, bad)) = bad {
        let hurt = if in_master { &mut master } else { &mut cue };
        hurt[2 * FRAMES - 3] = bad;
    }
    m.finish(&mut master, &mut cue);
    (master, cue)
}

#[test]
fn a_bad_sample_on_the_master_or_the_headphones_is_over_after_the_look_ahead() {
    for dynamics in [
        Dynamics::Off,
        Dynamics::Limiter,
        Dynamics::CompressorLimiter,
    ] {
        for limiter in [
            LimiterModel::Standard,
            LimiterModel::Transparent,
            LimiterModel::Classic,
        ] {
            for bad in BAD {
                for in_master in [true, false] {
                    let case = format!("{dynamics:?} {limiter:?} {bad} master {in_master}");
                    let mut m = Mixer::new(RATE);
                    m.handle(Command::Dynamics(dynamics));
                    m.handle(Command::LimiterModel(limiter));
                    for b in 0..20 {
                        finish(&mut m, b, None);
                    }
                    for b in 20..40 {
                        let bad = (b == 20).then_some((in_master, bad));
                        let (master, cue) = finish(&mut m, b, bad);
                        assert!(finite(&master) && finite(&cue), "{case} block {b}");
                        if b > 20 + FAULT {
                            assert!(peak(&master) > 0.1 && peak(&cue) > 0.1, "{case} {b}");
                        }
                    }
                    let state = m.state();
                    assert!(state.master_peak.iter().all(|p| p.is_finite()), "{case}");
                    assert!(state.limiter_db.is_finite() && state.compressor_db.is_finite());
                }
            }
        }
    }
}

#[test]
fn a_change_of_limiter_under_way_survives_a_bad_sample() {
    let mut m = Mixer::new(RATE);
    for b in 0..20 {
        finish(&mut m, b, None);
    }
    m.handle(Command::LimiterModel(LimiterModel::Transparent));
    for b in 20..60 {
        let bad = (b == 21).then_some((true, f32::NAN));
        let (master, cue) = finish(&mut m, b, bad);
        assert!(finite(&master) && finite(&cue), "block {b}");
        if b > 21 + FAULT {
            assert!(peak(&master) > 0.1, "block {b}");
        }
    }
}

#[test]
fn an_external_mixer_gets_silence_for_a_bad_block_and_its_meter_moves_on() {
    for bad in BAD {
        let mut m = Mixer::new(RATE);
        let (mut a, mut c) = (block(220.0, 0), block(330.0, 0));
        a[9] = bad;
        m.finish_external(&mut [&mut a, &mut c]);
        assert_eq!(peak(&a), 0.0);
        assert!(finite(&c) && peak(&c) > 0.05, "the other output plays");
        assert!(m.state().master_peak.iter().all(|p| p.is_finite()));
    }
}

#[test]
fn a_stem_strip_and_a_stem_master_start_over_when_told() {
    use crate::stem_master::{StemMaster, StemMasterSettings};
    use crate::stem_strip::{STEMS, StemControls, StemStrip};
    for model in FILTERS {
        let mut strip = StemStrip::new(f64::from(RATE));
        strip.set(
            0,
            StemControls {
                filter: 0.3,
                ..StemControls::default()
            },
        );
        let mut heard = 0.0;
        for b in 0..30 {
            let mut stems: Vec<Vec<f32>> = (0..STEMS).map(|_| block(220.0, b)).collect();
            if b == 10 {
                stems[0][5] = f32::NAN;
            }
            let mut views: Vec<&mut [f32]> = stems.iter_mut().map(Vec::as_mut_slice).collect();
            let (mut out, mut skip) = (vec![0.0; 2 * FRAMES], vec![0.0; 2 * FRAMES]);
            strip.process(&mut views, &mut out, &mut skip, (model, 0.5));
            if b == 10 {
                assert!(!finite(&skip));
                strip.reset();
            } else {
                assert!(finite(&out) && finite(&skip), "{model:?} block {b}");
                heard = peak(&skip);
            }
        }
        assert!(heard > 0.1);
    }
    for limiter in [false, true] {
        let mut settings = StemMasterSettings::default();
        settings.compressor.enabled = true;
        settings.limiter.enabled = limiter;
        let mut master = StemMaster::new(&settings, f64::from(RATE));
        for x in [[0.3, 0.3], [f32::NAN, 0.3], [0.3, 0.3]] {
            for _ in 0..40 {
                master.tick(x);
            }
        }
        master.reset();
        for _ in 0..400 {
            assert!(finite(&master.tick([0.3, -0.3])));
        }
        assert!(peak(&master.tick([0.3, -0.3])) > 0.1);
    }
}

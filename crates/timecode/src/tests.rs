// SPDX-License-Identifier: GPL-3.0-only
//
// Tests of the decoder against the synthetic signal, for every format.
// Part of the timecode crate (see lib.rs): GPL-3.0-only.

use std::f64::consts::TAU;
use std::sync::{Arc, OnceLock};

use crate::{Config, Format, Generator, Output, Table, Timecoder};

const RATES: [u32; 3] = [44_100, 48_000, 96_000];
const PITCHES: [f64; 4] = [0.5, 1.0, 1.08, 1.5];
const BLOCK: usize = 256;
/// Peak of the white noise added to each channel in the noise test: about
/// 36 dB under the tones (RMS). Twice as much (30 dB) makes the 96 kHz
/// decoder read extra crossings and drop the lock now and then.
const NOISE: f64 = 0.01;

/// One table per format, shared by every test.
fn table(format: Format) -> Arc<Table> {
    static TABLES: [OnceLock<Arc<Table>>; Format::ALL.len()] =
        [const { OnceLock::new() }; Format::ALL.len()];
    TABLES[format as usize]
        .get_or_init(|| Arc::new(Table::build(format)))
        .clone()
}

/// A small deterministic noise source (xorshift), uniform in -1..1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

/// How the record moves: the needle's position in cycles and the speed
/// relative to the reference, at a time in seconds.
trait Motion {
    fn position(&self, t: f64) -> f64;
    fn speed(&self, t: f64) -> f64;
}

/// Steady play at `pitch` (negative: backward), from `start` cycles, with
/// an optional speed wobble of `wobble` (fraction) at `wobble_hz`.
struct Play {
    start: f64,
    resolution: f64,
    pitch: f64,
    wobble: f64,
    wobble_hz: f64,
}

impl Motion for Play {
    fn position(&self, t: f64) -> f64 {
        let w = TAU * self.wobble_hz;
        // The integral of pitch * (1 + wobble * sin(w t)).
        let wobble = self.wobble * (1.0 - (w * t).cos()) / w;
        self.start + self.resolution * self.pitch * (t + wobble)
    }

    fn speed(&self, t: f64) -> f64 {
        self.pitch * (1.0 + self.wobble * (TAU * self.wobble_hz * t).sin())
    }
}

/// The decoder's state after one block, with the truth at its end.
struct Step {
    time: f64,
    out: Output,
    position: f64,
    speed: f64,
}

/// Plays `motion` through the generator and the decoder for `seconds`,
/// with white noise of peak `noise` added to each channel.
fn run(format: Format, rate: u32, motion: &dyn Motion, seconds: f64, noise: f64) -> Vec<Step> {
    run_with(
        format,
        motion,
        seconds,
        noise,
        &Setup {
            config: Config::new(rate),
            ..Setup::default()
        },
    )
}

/// How a test signal is made and read.
#[derive(Clone, Copy)]
struct Setup {
    config: Config,
    /// The generator's depth.
    depth: f64,
    /// Only the half of the primary tone the definition reads carries the
    /// bits.
    one_half: bool,
    /// Both channels are inverted on the way.
    invert_input: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            config: Config::new(48_000),
            depth: 0.25,
            one_half: false,
            invert_input: false,
        }
    }
}

fn run_with(
    format: Format,
    motion: &dyn Motion,
    seconds: f64,
    noise: f64,
    setup: &Setup,
) -> Vec<Step> {
    let def = format.definition();
    let rate = setup.config.sample_rate;
    let ends = [motion.position(0.0), motion.position(seconds)];
    let low = ends[0].min(ends[1]) - 2.0 * f64::from(def.resolution);
    let high = ends[0].max(ends[1]) + 2.0 * f64::from(def.resolution);
    let high = high.min(f64::from(def.length - 1));
    let mut generator =
        Generator::new(format, low.max(0.0) as u32, high as u32).with_depth(setup.depth);
    if setup.one_half {
        generator = generator.with_one_half();
    }
    let sign = if setup.invert_input { -1.0 } else { 1.0 };
    let mut decoder = Timecoder::new(table(format), setup.config);
    let mut rng = Noise(0x9e37_79b9_7f4a_7c15);
    let frames = (seconds * f64::from(rate)) as usize;
    let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut steps = Vec::new();
    let mut n = 0;
    while n + BLOCK <= frames {
        for i in 0..BLOCK {
            let t = (n + i) as f64 / f64::from(rate);
            let (l, r) = generator.frame(motion.position(t));
            left[i] = sign * l + (noise * rng.next()) as f32;
            right[i] = sign * r + (noise * rng.next()) as f32;
        }
        n += BLOCK;
        let t = n as f64 / f64::from(rate);
        steps.push(Step {
            time: t,
            out: decoder.process(&left, &right),
            position: motion.position(t),
            speed: motion.speed(t),
        });
    }
    steps
}

/// What a run gave, measured after the first lock.
#[derive(Debug)]
struct Summary {
    /// Time of the first lock, in seconds.
    lock: f64,
    /// Blocks after the first lock without a position or in the wrong
    /// direction.
    lost: usize,
    /// Largest error of the position, in cycles, against the needle.
    position_error: f64,
    /// Mean and largest error of the pitch against the true speed, as a
    /// fraction of the speed, over the blocks from `settle` seconds.
    pitch_mean_error: f64,
    pitch_max_error: f64,
}

fn summarise(format: Format, steps: &[Step], settle: f64) -> Summary {
    let def = format.definition();
    let first = steps
        .iter()
        .position(|s| s.out.position.is_some())
        .unwrap_or_else(|| panic!("{} never locked", def.name));
    let (mut lost, mut position_error) = (0, 0.0f64);
    let mut previous: Option<u32> = None;
    for s in &steps[first..] {
        let forwards = s.speed > 0.0;
        match s.out.position {
            Some(p) if s.out.forwards == forwards => {
                // Forward, the table index trails the needle by bits - 1.
                let lag = if forwards {
                    f64::from(def.bits - 1)
                } else {
                    0.0
                };
                position_error = position_error.max((f64::from(p.cycle) + lag - s.position).abs());
                if let Some(prev) = previous {
                    assert!(
                        (p.cycle >= prev) == forwards || p.cycle == prev,
                        "{}: position went the wrong way",
                        def.name
                    );
                }
                previous = Some(p.cycle);
            }
            _ => lost += 1,
        }
    }
    let settled: Vec<f64> = steps
        .iter()
        .filter(|s| s.time >= settle)
        .map(|s| (s.out.pitch - s.speed) / s.speed.abs())
        .collect();
    let mean = settled.iter().sum::<f64>() / settled.len() as f64;
    Summary {
        lock: steps[first].time,
        lost,
        position_error,
        pitch_mean_error: mean.abs(),
        pitch_max_error: settled.iter().fold(0.0f64, |m, e| m.max(e.abs())),
    }
}

fn play(format: Format, start: f64, pitch: f64, wobble: f64) -> Play {
    Play {
        start,
        resolution: f64::from(format.definition().resolution),
        pitch,
        wobble,
        wobble_hz: 0.55,
    }
}

fn check(format: Format, rate: u32, pitch: f64, summary: &Summary, pitch_max: f64) {
    check_within(format, rate, pitch, summary, pitch_max, 2.0);
}

/// `check`, with the largest position error allowed, in cycles.
fn check_within(
    format: Format,
    rate: u32,
    pitch: f64,
    summary: &Summary,
    pitch_max: f64,
    position_max: f64,
) {
    let def = format.definition();
    let name = def.name;
    // The reference level starts high and settles over about 150 bits,
    // then 24 bits are verified.
    let lock_max = 300.0 / (f64::from(def.resolution) * pitch.abs());
    let ctx = format!("{name} at {rate} Hz: {summary:?}");
    assert!(summary.lock < lock_max, "slow lock, {ctx}");
    assert_eq!(summary.lost, 0, "lost the lock, {ctx}");
    assert!(
        summary.position_error <= position_max,
        "position off, {ctx}"
    );
    assert!(summary.pitch_mean_error < 0.002, "pitch off, {ctx}");
    assert!(summary.pitch_max_error < pitch_max, "pitch unsteady, {ctx}");
}

#[test]
fn every_format_locks_forward_at_every_rate_and_pitch() {
    for format in Format::ALL {
        for rate in RATES {
            for pitch in PITCHES {
                let motion = play(format, 4000.0, pitch, 0.0);
                let steps = run(format, rate, &motion, 1.5, 0.0);
                let summary = summarise(format, &steps, 1.0);
                check(format, rate, pitch, &summary, 0.01);
            }
        }
    }
}

#[test]
fn every_format_locks_in_reverse() {
    for format in Format::ALL {
        for rate in RATES {
            for pitch in PITCHES {
                let motion = play(format, 9000.0, -pitch, 0.0);
                let steps = run(format, rate, &motion, 1.5, 0.0);
                let summary = summarise(format, &steps, 1.0);
                check(format, rate, pitch, &summary, 0.01);
                assert!(steps.last().unwrap().out.pitch < 0.0);
            }
        }
    }
}

#[test]
fn survives_noise_and_wow() {
    for format in Format::ALL {
        for rate in RATES {
            for pitch in [1.0, -1.08] {
                // About -28 dB of noise under the tones, 0.3 % wobble.
                let motion = play(format, 9000.0, pitch, 0.003);
                let steps = run(format, rate, &motion, 3.0, NOISE);
                let summary = summarise(format, &steps, 1.0);
                check(format, rate, pitch, &summary, 0.015);
            }
        }
    }
}

#[test]
fn the_position_advances_with_time() {
    let format = Format::TraktorB;
    let motion = play(format, 1_000_000.0, 1.0, 0.0);
    let steps = run(format, 48_000, &motion, 2.0, 0.0);
    let locked: Vec<_> = steps
        .iter()
        .filter_map(|s| s.out.position.map(|p| (s.time, p)))
        .collect();
    let (t0, p0) = locked[0];
    let (t1, p1) = *locked.last().unwrap();
    let rate = (p1.seconds + p1.age - p0.seconds - p0.age) / (t1 - t0);
    assert!((rate - 1.0).abs() < 0.01, "{rate}");
    assert!((p1.seconds - 500.0 - 2.0).abs() < 0.02, "{}", p1.seconds);
    assert!(!p1.past_safe);
}

#[test]
fn the_label_area_is_past_safe() {
    let format = Format::Mixvibes7Inch;
    let def = format.definition();
    let motion = play(format, f64::from(def.safe) + 100.0, 1.0, 0.0);
    let steps = run(format, 44_100, &motion, 0.5, 0.0);
    let p = steps.last().unwrap().out.position.unwrap();
    assert!(p.past_safe);
}

#[test]
fn the_speed_setting_scales_the_pitch() {
    let format = Format::Serato2A;
    let motion = play(format, 4000.0, 1.35, 0.0);
    let generator = Generator::new(format, 3000, 8000);
    let mut config = Config::new(48_000);
    config.speed = crate::SPEED_45;
    let mut decoder = Timecoder::new(table(format), config);
    let frames: Vec<f32> = (0..96_000)
        .flat_map(|n| {
            let (l, r) = generator.frame(motion.position(f64::from(n) / 48_000.0));
            [l, r]
        })
        .collect();
    let out = decoder.process_interleaved(&frames);
    assert!((out.pitch - 1.0).abs() < 0.005, "{}", out.pitch);
}

#[test]
fn interleaved_and_planar_agree() {
    let format = Format::PioneerB;
    let generator = Generator::new(format, 100, 2000);
    let (left, right): (Vec<f32>, Vec<f32>) = (0..24_000)
        .map(|n| generator.frame(200.0 + f64::from(n) / 48.0))
        .unzip();
    let frames: Vec<f32> = left
        .iter()
        .zip(&right)
        .flat_map(|(&l, &r)| [l, r])
        .collect();
    let mut a = Timecoder::new(table(format), Config::new(48_000));
    let mut b = Timecoder::new(table(format), Config::new(48_000));
    assert_eq!(a.process(&left, &right), b.process_interleaved(&frames));
}

#[test]
fn phono_level_needs_the_phono_setting() {
    let format = Format::Serato2A;
    let generator = Generator::new(format, 100, 4000);
    // About -40 dB: under the line threshold, over the phono one.
    let quiet = |n: u32| {
        let (l, r) = generator.frame(200.0 + f64::from(n) / 48.0);
        (l * 0.005, r * 0.005)
    };
    let (left, right): (Vec<f32>, Vec<f32>) = (0..48_000).map(quiet).unzip();
    let mut line = Timecoder::new(table(format), Config::new(48_000));
    assert_eq!(line.process(&left, &right).position, None);
    let mut config = Config::new(48_000);
    config.phono = true;
    let mut phono = Timecoder::new(table(format), config);
    assert!(phono.process(&left, &right).position.is_some());
}

#[test]
fn a_different_record_does_not_lock() {
    let generator = Generator::new(Format::Serato2A, 100, 4000);
    let (left, right): (Vec<f32>, Vec<f32>) = (0..48_000)
        .map(|n| generator.frame(200.0 + f64::from(n) / 48.0))
        .unzip();
    let mut decoder = Timecoder::new(table(Format::PioneerA), Config::new(48_000));
    let mut ever = false;
    for (l, r) in left.chunks(BLOCK).zip(right.chunks(BLOCK)) {
        ever |= decoder.process(l, r).position.is_some();
    }
    assert!(!ever);
}

/// The share of blocks with a position, from the first one on (0 if it
/// never locked), and the time of the first lock.
fn lock_share(steps: &[Step]) -> (f64, Option<f64>) {
    let Some(first) = steps.iter().position(|s| s.out.position.is_some()) else {
        return (0.0, None);
    };
    let locked = steps[first..]
        .iter()
        .filter(|s| s.out.position.is_some())
        .count();
    (
        locked as f64 / (steps.len() - first) as f64,
        Some(steps[first].time),
    )
}

#[test]
fn interpolated_peaks_lock_a_shallow_fast_record_at_44_1_khz() {
    // A 45 rpm record at +8 %: about 15 samples per cycle at 44.1 kHz,
    // a shallow modulation, noise and wow.
    let format = Format::TraktorA;
    let pitch = crate::SPEED_45 * 1.08;
    let motion = play(format, 9000.0, pitch, 0.003);
    for depth in [0.15, 0.2] {
        let mut shares = [0.0; 2];
        for (share, interpolate) in shares.iter_mut().zip([false, true]) {
            let mut config = Config::new(44_100);
            config.interpolate = interpolate;
            config.invert = Some(false);
            let setup = Setup {
                config,
                depth,
                ..Setup::default()
            };
            *share = lock_share(&run_with(format, &motion, 4.0, NOISE, &setup)).0;
        }
        println!(
            "depth {depth}: locked {:.1} % reading the sample after the crossing, {:.1} % interpolated",
            shares[0] * 100.0,
            shares[1] * 100.0
        );
        assert!(shares[1] > 0.95, "depth {depth}: {shares:?}");
        assert!(shares[1] >= shares[0], "depth {depth}: {shares:?}");
    }
}

#[test]
fn every_format_locks_shallow_records_both_ways_at_every_rate() {
    for format in Format::ALL {
        for rate in RATES {
            for pitch in [1.0, -1.08] {
                let motion = play(format, 9000.0, pitch, 0.0);
                let setup = Setup {
                    config: Config::new(rate),
                    depth: 0.15,
                    ..Setup::default()
                };
                let steps = run_with(format, &motion, 1.5, 0.0, &setup);
                let summary = summarise(format, &steps, 1.0);
                check(format, rate, pitch, &summary, 0.01);
            }
        }
    }
}

#[test]
fn an_inverted_input_reads_only_when_the_decoder_knows_or_detects_it() {
    for format in [Format::TraktorA, Format::Serato2A, Format::PioneerA] {
        let motion = play(format, 9000.0, 1.0, 0.0);
        let read = |invert_input: bool, invert: Option<bool>| {
            let mut config = Config::new(44_100);
            config.invert = invert;
            let setup = Setup {
                config,
                one_half: true,
                invert_input,
                ..Setup::default()
            };
            run_with(format, &motion, 1.5, NOISE, &setup)
        };
        let name = format.definition().name;
        assert!(lock_share(&read(false, Some(false))).0 > 0.95, "{name}");
        let wrong = read(true, Some(false));
        // Read on the wrong half, the bits only leak through the zero
        // tracker (it follows the cycle's asymmetry within a millisecond):
        // mostly no lock.
        let wrong = lock_share(&wrong).0;
        println!(
            "{name}: locked {:.1} % with the wrong polarity",
            wrong * 100.0
        );
        assert!(wrong < 0.5, "{name}: {wrong}");
        let set = read(true, Some(true));
        assert!(lock_share(&set).0 > 0.95, "{name}");
        assert!(set.last().unwrap().out.inverted);
        let detected = read(true, None);
        assert!(lock_share(&detected).0 > 0.95, "{name}");
        assert!(detected.last().unwrap().out.inverted, "{name}");
        let plain = read(false, None);
        assert!(!plain.last().unwrap().out.inverted, "{name}");
        // The detected polarity locks as fast as the set one.
        let (fixed, auto) = (
            lock_share(&set).1.unwrap(),
            lock_share(&detected).1.unwrap(),
        );
        assert!(auto <= fixed + 0.01, "{name}: {auto} vs {fixed}");
    }
}

#[test]
fn every_format_locks_through_the_upsampler() {
    for upsample in [crate::Upsample::Twice, crate::Upsample::Four] {
        for format in Format::ALL {
            for rate in [44_100, 48_000] {
                for pitch in [1.0, -1.08] {
                    let mut config = Config::new(rate);
                    config.upsample = upsample;
                    let setup = Setup {
                        config,
                        ..Setup::default()
                    };
                    let motion = play(format, 9000.0, pitch, 0.003);
                    let steps = run_with(format, &motion, 3.0, NOISE, &setup);
                    let summary = summarise(format, &steps, 1.0);
                    // The upsampler delays the signal by 8 input samples
                    // (up to half a cycle at 3 kHz).
                    check_within(format, rate, pitch, &summary, 0.015, 2.5);
                }
            }
        }
    }
}

/// The two Traktor sides carry one shift register sequence: side A's code
/// is side B's, carried on 2 165 333 cycles after B's seed. Neither table
/// reaches into the other's stretch, so a side is never read as the other,
/// and side A is the short side (its code ends at 12.5 min at 33 rpm, B's
/// at 17.6 min), as measured on the User's record (side A runs into its
/// end groove after 750 s of code, side B ends at 1049 s).
#[test]
fn the_traktor_sides_are_apart_on_one_sequence_and_a_is_the_short_side() {
    const A_AFTER_B: u32 = 2_165_333;
    let (a, b) = (Format::TraktorA.definition(), Format::TraktorB.definition());
    assert_eq!((a.taps, a.bits), (b.taps, b.bits));
    let mut code = b.seed;
    let mut cycle = 0;
    while code != a.seed && cycle <= A_AFTER_B {
        code = crate::format::fwd(code, b);
        cycle += 1;
    }
    assert_eq!(cycle, A_AFTER_B, "side A's seed on side B's sequence");
    assert!(
        b.length < A_AFTER_B,
        "side B's table stops before side A's code"
    );
    assert!(
        u64::from(A_AFTER_B) + u64::from(a.length) < (1 << a.bits) - 1,
        "side A's table stops before side B's code comes round again"
    );
    assert!(a.length < b.length, "side A is the short side");
}

/// The two sides of the offset record carry one sequence of the 110-bit
/// register: side B's code starts 2 273 815 cycles after side A's seed
/// (measured on recordings of both sides), and side A's table stops before
/// it, so a side is never read as the other.
#[test]
fn the_offset_record_sides_are_apart_on_one_sequence() {
    const B_AFTER_A: u32 = 2_273_815;
    let (a, b) = (
        Format::TraktorMk2A.definition(),
        Format::TraktorMk2B.definition(),
    );
    let mut state = a.long_seed;
    for _ in 0..B_AFTER_A {
        state = crate::long_code::fwd(state);
    }
    assert_eq!(state, b.long_seed, "side B's seed on side A's sequence");
    assert!(a.length < B_AFTER_A, "side A's table stops before side B");
    assert_eq!(table(Format::TraktorMk2A).lookup_long(b.long_seed), None);
    assert_eq!(table(Format::TraktorMk2B).lookup_long(b.long_seed), Some(0));
}

#[test]
fn an_inverted_offset_record_reads_when_set_or_detected() {
    let format = Format::TraktorMk2B;
    let motion = play(format, 9000.0, 1.0, 0.0);
    let read = |invert_input: bool, invert: Option<bool>| {
        let mut config = Config::new(44_100);
        config.invert = invert;
        let setup = Setup {
            config,
            invert_input,
            ..Setup::default()
        };
        run_with(format, &motion, 1.5, NOISE, &setup)
    };
    let set = read(true, Some(true));
    assert!(lock_share(&set).0 > 0.95);
    assert!(set.last().unwrap().out.inverted);
    let detected = read(true, None);
    assert!(lock_share(&detected).0 > 0.95);
    assert!(detected.last().unwrap().out.inverted);
    let plain = read(false, None);
    assert!(lock_share(&plain).0 > 0.95);
    assert!(!plain.last().unwrap().out.inverted);
    assert_eq!(
        lock_share(&read(true, Some(false))).1,
        None,
        "wrong polarity"
    );
}

/// The offset record at 33 rpm (2500 Hz) and the other Traktor record at
/// 45 (2700 Hz) are close in pitch: neither decoder locks on the other.
#[test]
fn the_offset_record_and_the_older_one_at_45_are_told_apart() {
    for (played, decoder, pitch) in [
        (Format::TraktorMk2A, Format::TraktorA, 1.0),
        (Format::TraktorA, Format::TraktorMk2A, crate::SPEED_45),
    ] {
        let def = played.definition();
        let generator = Generator::new(played, 1000, 1000 + 4 * def.resolution * 2);
        let (left, right): (Vec<f32>, Vec<f32>) = (0..48_000)
            .map(|n| {
                generator
                    .frame(2000.0 + f64::from(n) * pitch * f64::from(def.resolution) / 48_000.0)
            })
            .unzip();
        let mut tc = Timecoder::new(table(decoder), Config::new(48_000));
        let ever = left
            .chunks(BLOCK)
            .zip(right.chunks(BLOCK))
            .any(|(l, r)| tc.process(l, r).position.is_some());
        assert!(!ever, "{} read as {}", def.name, decoder.definition().name);
    }
}

//! The estimator against the synthetic record, distorted by known levels,
//! a known mix of the channels and noise; the correction it gives makes
//! the picture round and the record read again.

use std::sync::Arc;

use super::super::correction::{Correction, Matrix};
use super::super::{Format, Generator, Table, decoder_config};
use super::{Estimate, Estimator, axes_ratio};

const RATE: f64 = 44_100.0;

/// A distortion: the left channel's gain, the right one's, and how many
/// degrees of the left leak into the right (the channels then sit that
/// much closer to in phase).
#[derive(Debug, Clone, Copy)]
struct Distortion {
    left: f64,
    right: f64,
    mix_deg: f64,
    /// Noise peak, on full scale.
    noise: f64,
}

/// A small, repeatable noise source (−1 to 1).
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

/// `seconds` of `format` at `speed`, distorted, interleaved.
fn signal(format: Format, speed: f64, seconds: f64, d: Distortion) -> (Vec<f32>, f64) {
    let def = format.definition();
    let generator = Generator::new(format, 0, def.length - 1);
    let step = f64::from(def.resolution) * speed / RATE;
    let (sin, cos) = d.mix_deg.to_radians().sin_cos();
    let mut noise = Noise(7);
    let frames = (seconds * RATE) as usize;
    let mut out = Vec::with_capacity(2 * frames);
    for n in 0..frames {
        let (l, r) = generator.frame(2000.0 + n as f64 * step);
        let (l, r) = (f64::from(l), f64::from(r));
        let left = d.left * l + d.noise * noise.next();
        let right = d.right * (r * cos + l * sin) + d.noise * noise.next();
        out.push(left as f32);
        out.push(right as f32);
    }
    (out, step)
}

fn corrected(stereo: &[f32], m: &Matrix) -> Vec<f32> {
    stereo
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|&[l, r]| {
            let (l, r) = m.frame((l, r));
            [l, r]
        })
        .collect()
}

fn estimate(stereo: &[f32], step: f64) -> Estimate {
    let mut e = Estimator::default();
    e.feed(stereo, step);
    e.estimate().expect("the tone was there")
}

/// The ellipse of interleaved frames (`axes_ratio`).
fn axes(stereo: &[f32]) -> f64 {
    axes_ratio(stereo.as_chunks::<2>().0)
}

const CASES: [Distortion; 4] = [
    Distortion {
        left: 1.0,
        right: 0.5,
        mix_deg: 60.0,
        noise: 0.01,
    },
    Distortion {
        left: 0.7,
        right: 1.0,
        mix_deg: -35.0,
        noise: 0.02,
    },
    Distortion {
        left: 1.0,
        right: 1.0,
        mix_deg: 0.0,
        noise: 0.0,
    },
    Distortion {
        left: 0.9,
        right: 0.6,
        mix_deg: 70.0,
        noise: 0.005,
    },
];

#[test]
fn it_recovers_known_levels_and_phases() {
    for format in [Format::TraktorA, Format::Serato2A, Format::TraktorMk2A] {
        for d in CASES {
            let (stereo, step) = signal(format, 1.0, 2.0, d);
            let c = estimate(&stereo, step).correction().expect("correctable");
            let balance = 20.0 * (d.left / d.right).log10();
            assert!(
                (f64::from(c.balance_db) - balance).abs() < 0.3,
                "{format:?} {d:?}: balance {} for {balance}",
                c.balance_db
            );
            assert!(
                (f64::from(c.phase_deg) - d.mix_deg).abs() < 1.5,
                "{format:?} {d:?}: phase {}",
                c.phase_deg
            );
        }
    }
}

#[test]
fn the_speed_does_not_need_to_be_exact() {
    let d = CASES[0];
    let (stereo, step) = signal(Format::TraktorA, 1.0, 2.0, d);
    // The frequency counted 3 % off (a pitch read late), backward too.
    let c = estimate(&stereo, -step * 1.03)
        .correction()
        .expect("correctable");
    assert!((f64::from(c.balance_db) - 6.02).abs() < 0.3, "{c:?}");
    assert!((f64::from(c.phase_deg) - 60.0).abs() < 1.5, "{c:?}");
}

#[test]
fn the_corrected_input_is_round_and_a_quarter_turn_apart() {
    for d in CASES {
        let (stereo, step) = signal(Format::TraktorA, 1.0, 2.0, d);
        let c = estimate(&stereo, step).correction().expect("correctable");
        let fixed = corrected(&stereo, &c.matrix());
        let after = estimate(&fixed, step);
        let ratio = axes(&fixed);
        let angle = after.correlation.acos().to_degrees();
        assert!(ratio < 1.08, "{d:?}: axes {ratio}");
        assert!((angle - 90.0).abs() < 1.5, "{d:?}: {angle}°");
        assert!(after.right_over_left_db.abs() < 0.3, "{d:?}: {after:?}");
        if d.mix_deg.abs() > 30.0 {
            assert!(axes(&stereo) > 2.0, "{d:?}: an ellipse before");
        }
    }
}

#[test]
fn a_dead_channel_or_a_mono_signal_is_not_corrected() {
    let mono = Distortion {
        left: 1.0,
        right: 1.0,
        mix_deg: 89.0,
        noise: 0.0,
    };
    let (stereo, step) = signal(Format::TraktorA, 1.0, 1.0, mono);
    assert_eq!(estimate(&stereo, step).correction(), None);
    let dead = Distortion {
        right: 0.05,
        mix_deg: 0.0,
        ..mono
    };
    let (stereo, step) = signal(Format::TraktorA, 1.0, 1.0, dead);
    assert_eq!(estimate(&stereo, step).correction(), None);
    let mut e = Estimator::default();
    e.feed(&vec![0.0; 8192], step);
    assert_eq!(e.estimate(), None, "silence measures nothing");
}

/// The share of 512-frame blocks whose position the decoder reads, after
/// a second to settle.
fn read_share(table: &Arc<Table>, format: Format, stereo: &[f32]) -> f64 {
    let config = decoder_config(format, RATE as u32, false, false);
    let mut decoder = fades_timecode::Timecoder::new(Arc::clone(table), config);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let (mut read, mut blocks) = (0usize, 0usize);
    for (n, block) in stereo.chunks(2 * 512).enumerate() {
        left.clear();
        right.clear();
        for &[l, r] in block.as_chunks::<2>().0 {
            left.push(l);
            right.push(r);
        }
        let out = decoder.process(&left, &right);
        if n * 512 >= RATE as usize {
            blocks += 1;
            read += usize::from(out.position.is_some());
        }
    }
    read as f64 / blocks as f64
}

#[test]
fn the_decoder_reads_a_distorted_record_once_corrected() {
    let format = Format::TraktorA;
    let table = Arc::new(Table::build(format));
    let thin = Distortion {
        left: 1.0,
        right: 0.5,
        mix_deg: 72.0,
        noise: 0.01,
    };
    let (stereo, step) = signal(format, 1.0, 4.0, thin);
    let before = read_share(&table, format, &stereo);
    let c: Correction = estimate(&stereo, step).correction().expect("correctable");
    let after = read_share(&table, format, &corrected(&stereo, &c.matrix()));
    let (clean, _) = signal(
        format,
        1.0,
        4.0,
        Distortion {
            left: 1.0,
            right: 1.0,
            mix_deg: 0.0,
            noise: 0.01,
        },
    );
    let reference = read_share(&table, format, &clean);
    eprintln!("read: distorted {before:.3}, corrected {after:.3}, clean {reference:.3}");
    // The correction lifts the right channel's noise (by 1/cos 72°, about
    // 3): a little under the clean record.
    assert!(after >= reference - 0.05, "{after} against {reference}");
    assert!(after > before + 0.2, "{before} -> {after}");
}

//! `tempo::estimate` gives what it gave before the tempo-change detection
//! came: its tempo and anchor on fixed synthetic tracks, recorded (as bits)
//! before that work started.

use super::super::signals::{breakdown, loose, ramp, steady, step};
use crate::onset::{envelopes, tests::kicks};
use crate::tempo::{BpmRange, estimate};

fn kick_track(bpm: f64, first: f64, seconds: f64) -> Vec<f32> {
    let period = 60.0 / bpm;
    let count = ((seconds - 0.3 - first) / period).ceil() as u32;
    let onsets: Vec<f64> = (0..count).map(|k| first + f64::from(k) * period).collect();
    kicks(&onsets, seconds)
}

fn found(signal: &[f32]) -> (f64, f64) {
    estimate(&envelopes(signal), BpmRange::AUTOMATIC).map_or((0.0, 0.0), |g| (g.bpm, g.anchor_s))
}

/// What the platforms' maths libraries (sin, exp, the FFT's twiddles) may
/// move the result by: measured between macOS, Linux and Windows, at most
/// 3e-8 BPM and 2e-9 s. A change of the method moves the tempo by whole
/// thousandths and the anchor by milliseconds, far beyond these.
const BPM_TOLERANCE: f64 = 1e-6;
const ANCHOR_TOLERANCE_S: f64 = 1e-6;

#[test]
fn estimate_gives_the_same_tempo_and_anchor_as_before() {
    let mut got = Vec::new();
    for (bpm, first) in [
        (128.0, 0.25),
        (136.0, 0.1),
        (174.0, 0.33),
        (122.5, 0.0),
        (70.0, 0.2),
    ] {
        got.push(found(&kick_track(bpm, first, 60.0)));
    }
    let constant = steady(0.3, 128.0, 256);
    let gap = breakdown(&steady(0.2, 126.0, 256), 128, 192);
    for clicks in [
        constant.onsets.clone(),
        ramp(0.3, 120.0, 126.0, 256).onsets,
        step(0.3, (124.0, 128), (128.0, 128)).onsets,
        loose(&constant, 0.008).onsets,
        gap.onsets,
    ] {
        let seconds = clicks.last().copied().unwrap_or(0.0) + 1.0;
        got.push(found(&kicks(&clicks, seconds)));
    }
    assert_eq!(got.len(), BEFORE.len());
    for (i, (one, (bpm, anchor))) in got.iter().zip(BEFORE).enumerate() {
        let (bpm, anchor) = (f64::from_bits(bpm), f64::from_bits(anchor));
        assert!(
            (one.0 - bpm).abs() <= BPM_TOLERANCE && (one.1 - anchor).abs() <= ANCHOR_TOLERANCE_S,
            "track {i}: found {one:?}, recorded ({bpm}, {anchor})"
        );
    }
}

/// Recorded on 2026-12-04, before this module existed.
const BEFORE: [(u64, u64); 10] = [
    (0x4060_0000_0000_0000, 0x3fcf_771f_ca78_0111), // 128 BPM from 0.24582288156671742 s
    (0x4061_0000_0000_0000, 0x3fb8_4418_aade_5c7c), // 136 BPM from 0.09478906795117042 s
    (0x4065_c000_0000_0000, 0x3fd4_d952_da3b_c2bd), // 174 BPM from 0.32576438247546574 s
    (0x405e_9f7c_ed91_6872, 0x3fde_f4df_3613_c22a), // 122.49199999999999 BPM from 0.4836957958314395 s
    (0x4061_8000_0000_0000, 0x3fc9_0e83_92e8_dc7f), // 140 BPM from 0.19575543092080136 s
    (0x4060_0000_0000_0000, 0x3fd2_ec8f_63f3_0089), // 128 BPM from 0.29568848381678287 s
    (0x405e_65d1_ffb8_1289, 0x3f93_4382_9e89_68b1), // 121.5909423158247 BPM from 0.018812218595805678 s
    (0x405f_0000_0000_0000, 0x3fd2_edd0_3aa3_531e), // 124 BPM from 0.29576497770658416 s
    (0x4060_0000_0000_0000, 0x3fd2_f714_6564_d088), // 128 BPM from 0.29633054639567336 s
    (0x405f_8000_0000_0000, 0x3fc9_0da1_9c56_935b), // 126 BPM from 0.1957284940118836 s
];

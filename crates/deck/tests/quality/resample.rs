//! Objective checks of playback without keylock (the deck's resampler).

use std::fmt::Write;

use fades_deck::Track;

use crate::common::{Play, RATE, mono_track, music, null, render, sine, tone_db, worst_spur};

const TONES_KHZ: [u32; 10] = [1, 2, 4, 6, 8, 10, 12, 14, 17, 20];
const SPEEDS: [f64; 2] = [1.06, 0.92];
const AMP: f64 = 0.5;

#[test]
fn resampler_nulls_at_unity_ratio() {
    let source = music(RATE, 4.0);
    let frames = RATE as usize;
    let (out, _) = render(
        mono_track(RATE, &source),
        2.5,
        frames,
        Play::new(1.0, false, 0.0),
        |_| {},
    );
    let start = (2.5 * f64::from(RATE)) as usize;
    let reference = crate::common::stereo(
        &source[start..start + frames],
        &source[start..start + frames],
    );
    let n = null(&reference, &out, RATE, 64);
    println!(
        "resampler null at ratio 1.0: {:.1} dB (low {:.1} / mid {:.1} / high {:.1}), lag {:.2} samples",
        n.overall_db, n.bands_db[0], n.bands_db[1], n.bands_db[2], n.lag
    );
    // Not bit-exact: the reader low-passes just below Nyquist even at ratio 1.0
    // (about -80 dB of ripple in band). Guard the audible bands.
    assert!(
        n.bands_db[0] < -75.0 && n.bands_db[1] < -75.0,
        "null only {:.1} / {:.1} dB below 4 kHz",
        n.bands_db[0],
        n.bands_db[1]
    );
    assert!(n.lag.abs() < 0.01, "output moved by {:.3} samples", n.lag);
}

struct ToneResult {
    level_db: f64,
    spur: (f64, f64),
}

fn tone(source_rate: u32, khz: u32, speed: f64) -> ToneResult {
    let freq = f64::from(khz) * 1000.0;
    let track = mono_track(source_rate, &sine(freq, source_rate, 5.0, AMP));
    let (out, _) = render(track, 3.0, 1 << 16, Play::new(speed, false, 0.0), |_| {});
    let left = crate::common::channel(&out, 0);
    let heard = freq * speed;
    ToneResult {
        level_db: tone_db(&left, heard, RATE) - 20.0 * AMP.log10(),
        spur: worst_spur(&left, RATE, heard, &[heard], 40.0, 20.0, 23_900.0),
    }
}

#[test]
#[ignore = "slow: 40 renders and spectra; run in release"]
fn resampler_aliasing_and_flatness() {
    let mut worst_spur_db = f64::MIN;
    let mut flat_16k = (f64::MAX, f64::MIN);
    for source_rate in [44_100, 48_000] {
        for speed in SPEEDS {
            let mut line = format!("source {source_rate} Hz, speed {speed}:");
            for khz in TONES_KHZ {
                let r = tone(source_rate, khz, speed);
                let _ = write!(
                    line,
                    " {khz}k level {:+.2} dB, spur {:.1} dB @ {:.0} Hz;",
                    r.level_db, r.spur.1, r.spur.0
                );
                if khz <= 17 {
                    worst_spur_db = worst_spur_db.max(r.spur.1);
                }
                if khz <= 16 {
                    flat_16k = (flat_16k.0.min(r.level_db), flat_16k.1.max(r.level_db));
                }
            }
            println!("{line}");
        }
    }
    println!(
        "worst spur up to 17 kHz {worst_spur_db:.1} dB; passband to 16 kHz {:+.2}..{:+.2} dB",
        flat_16k.0, flat_16k.1
    );
    assert!(
        worst_spur_db < -90.0,
        "aliasing up to {worst_spur_db:.1} dB"
    );
    assert!(
        flat_16k.0 > -0.05 && flat_16k.1 < 0.05,
        "passband {flat_16k:?} dB"
    );
}

#[test]
#[ignore = "timing: run in release"]
fn resampler_cpu() {
    let source = music(44_100, 16.0);
    let track = Track::from_stereo(44_100, crate::common::stereo(&source, &source));
    let frames = 10 * RATE as usize;
    let (_, spent) = render(track, 3.0, frames, Play::new(1.06, false, 0.0), |_| {});
    let ms = crate::common::cpu_ms_per_s(spent, frames);
    println!("resampler cpu at +6 %: {ms:.3} ms per s of audio");
    assert!(ms < 50.0);
}

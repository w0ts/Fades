use super::*;

const MAJ: &[u8] = &[0, 4, 7];
const MIN: &[u8] = &[0, 3, 7];
const DIM: &[u8] = &[0, 3, 6];

/// Chords (root as a MIDI note, intervals) and the tonality they make.
type Vamp = (&'static [(u8, &'static [u8])], Tonality);

fn hz(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

/// Stereo music at `rate`: each chord (root as a MIDI note, intervals) for
/// two seconds in turn, with harmonics, a bass on the chord's root and, with
/// `drums`, a kick on every beat (120 BPM) and noisy hats.
fn music(chords: &[(u8, &[u8])], seconds: f64, rate: u32, drums: bool) -> Vec<f32> {
    let rate = f64::from(rate);
    let mut seed = 7u64;
    let mut noise = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) as f64 / f64::from(1u32 << 31)) * 2.0 - 1.0
    };
    let tau = 2.0 * std::f64::consts::PI;
    (0..(seconds * rate) as usize)
        .flat_map(|i| {
            let t = i as f64 / rate;
            let (root, intervals) = chords[(t / 2.0) as usize % chords.len()];
            let mut x = 0.0;
            for &iv in intervals {
                let f = hz(f64::from(root + iv));
                for h in 1..=6 {
                    x += (tau * f * f64::from(h) * t).sin() / f64::from(h);
                }
            }
            x *= 0.08;
            x += 0.2 * (tau * hz(f64::from(root) - 24.0) * t).sin();
            if drums {
                let beat = t % 0.5;
                x += 0.5 * (-beat * 30.0).exp() * (tau * 50.0 * beat).sin();
                let off = (t + 0.25) % 0.5;
                x += 0.1 * (-off * 80.0).exp() * noise();
            }
            [x as f32; 2]
        })
        .collect()
}

/// The reading after feeding `stereo` in blocks of 512 frames.
fn follow(stereo: &[f32], rate: u32) -> Reading {
    let mut key = LiveKey::new(rate);
    let mut last = Reading::default();
    for block in stereo.chunks(1024) {
        if let Some(r) = key.feed(block) {
            last = r;
        }
    }
    last
}

fn tonality(root: u8, scale: Scale) -> Tonality {
    Tonality { root, scale }
}

#[test]
fn a_major_progression_reads_as_its_major_key() {
    // C C F G, at a device rate, so the resampling runs too.
    let song = music(
        &[(60, MAJ), (60, MAJ), (65, MAJ), (67, MAJ)],
        14.0,
        44_100,
        true,
    );
    let r = follow(&song, 44_100);
    assert_eq!(r.tonality, Some(tonality(0, Scale::Major)));
    assert!(r.steady);
}

#[test]
fn modal_vamps_with_a_bass_on_the_root_name_their_mode() {
    let rate = ANALYSIS_RATE;
    let cases: [Vamp; 6] = [
        (
            &[(62, MIN), (62, MIN), (62, MIN), (67, MAJ)],
            Tonality {
                root: 2,
                scale: Scale::Dorian,
            },
        ),
        (
            &[(64, MIN), (64, MIN), (64, MIN), (65, MAJ)],
            Tonality {
                root: 4,
                scale: Scale::Phrygian,
            },
        ),
        (
            &[(65, MAJ), (65, MAJ), (65, MAJ), (67, MAJ)],
            Tonality {
                root: 5,
                scale: Scale::Lydian,
            },
        ),
        (
            &[(67, MAJ), (67, MAJ), (67, MAJ), (65, MAJ)],
            Tonality {
                root: 7,
                scale: Scale::Mixolydian,
            },
        ),
        (
            &[(57, MIN), (57, MIN), (65, MAJ), (67, MAJ)],
            Tonality {
                root: 9,
                scale: Scale::Minor,
            },
        ),
        (
            &[(59, DIM), (59, DIM), (59, DIM), (60, MAJ)],
            Tonality {
                root: 11,
                scale: Scale::Locrian,
            },
        ),
    ];
    for (chords, expected) in cases {
        let r = follow(&music(chords, 14.0, rate, true), rate);
        assert_eq!(r.tonality, Some(expected), "{expected:?}");
    }
}

#[test]
fn silence_and_drums_alone_read_nothing() {
    let rate = ANALYSIS_RATE;
    assert_eq!(
        follow(&vec![0.0; 2 * 10 * rate as usize], rate),
        Reading::default()
    );
    let chords: &[(u8, &[u8])] = &[(57, MIN)];
    let with = music(chords, 10.0, rate, true);
    let without = music(chords, 10.0, rate, false);
    let drums: Vec<f32> = with.iter().zip(&without).map(|(a, b)| a - b).collect();
    assert_eq!(follow(&drums, rate).tonality, None);
}

#[test]
fn a_new_key_shows_only_after_estimates_agree() {
    let rate = ANALYSIS_RATE;
    let c = music(
        &[(60, MAJ), (60, MAJ), (65, MAJ), (67, MAJ)],
        14.0,
        rate,
        false,
    );
    // E major: E E A B.
    let e = music(
        &[(64, MAJ), (64, MAJ), (69, MAJ), (71, MAJ)],
        20.0,
        rate,
        false,
    );
    let mut key = LiveKey::new(rate);
    let mut readings: Vec<Reading> = c.chunks(1024).filter_map(|b| key.feed(b)).collect();
    let switch = readings.len();
    assert_eq!(
        readings[switch - 1].tonality,
        Some(tonality(0, Scale::Major))
    );
    readings.extend(e.chunks(1024).filter_map(|b| key.feed(b)));
    let first_e = readings
        .iter()
        .position(|r| r.tonality == Some(tonality(4, Scale::Major)))
        .expect("E major is read in the end");
    assert!(
        first_e >= switch + usize::from(AGREE) - 1,
        "held until {AGREE} estimates agree"
    );
    let last = readings.last().copied().unwrap_or_default();
    assert_eq!(last.tonality, Some(tonality(4, Scale::Major)));
    assert!(last.steady);
}

#[test]
fn an_unclear_root_keeps_only_major_or_minor() {
    // The bass as much on A as on C: the root is not clear.
    let mut all = [0.0f32; 12];
    for pc in [0, 2, 4, 5, 7, 9, 11] {
        all[pc] = 1.0 / 7.0;
    }
    let mut bass = [0.0f32; 12];
    bass[0] = 0.5;
    bass[9] = 0.5;
    let e = estimate(&all, &bass).expect("tonal");
    assert!(!e.clear);
    assert!(matches!(e.tonality.scale, Scale::Major | Scale::Minor));
}

#[test]
fn readings_pass_through_one_byte() {
    assert_eq!(
        Reading::decode(Reading::default().encode()),
        Reading::default()
    );
    for root in 0..12 {
        for scale in Scale::MODES {
            for steady in [false, true] {
                let r = Reading {
                    tonality: Some(tonality(root, scale)),
                    steady,
                };
                assert_eq!(Reading::decode(r.encode()), r);
            }
        }
    }
    assert_eq!(Reading::decode(0x7F), Reading::default());
}

#[test]
fn every_mode_has_its_quality() {
    use Scale::{Dorian, Locrian, Lydian, Major, Minor, Mixolydian, Phrygian};
    for (mode, quality) in [
        (Major, Major),
        (Lydian, Major),
        (Mixolydian, Major),
        (Minor, Minor),
        (Dorian, Minor),
        (Phrygian, Minor),
        (Locrian, Minor),
    ] {
        assert_eq!(mode.quality(), quality);
    }
}

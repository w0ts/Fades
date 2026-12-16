//! An absolute deck goes back with its record, on every record: pulled
//! back by hand, or the needle lifted and put down earlier (the input
//! silent or picking up hum and noise while it is in the air).

use super::knock::Noise;
use super::*;

/// The records compared: the first Traktor one and both sides of the
/// second.
pub(super) const RECORDS: [Format; 3] =
    [Format::TraktorA, Format::TraktorMk2A, Format::TraktorMk2B];

/// `seconds` of the needle in the air while the platter turns on: the
/// input carries hum and noise at `level` (0: silence).
pub(super) fn lift(rig: &mut Rig, seconds: f64, level: f32) {
    let mut noise = Noise(3);
    let mut n = 0usize;
    let blocks = (seconds * f64::from(RATE) / BLOCK as f64).round() as usize;
    for _ in 0..blocks {
        rig.block_of(1.0, true, |_, _| {
            n += 1;
            let hum = (n as f32 * 50.0 * std::f32::consts::TAU / RATE as f32).sin();
            (
                level * (hum + noise.next()),
                level * (0.8 * hum + noise.next()),
            )
        });
    }
}

#[test]
fn an_absolute_deck_goes_back_with_its_record() {
    // The User: "in absolute mode it never goes back in the track, always
    // same position or forward". The deck must be where the needle is
    // after each move, within 20 ms.
    let mut failures = Vec::new();
    for format in RECORDS {
        let cycles_s = f64::from(format.definition().resolution);
        for level in [0.0, 0.002, 0.03] {
            let mut rig = Rig::of(
                format,
                DeckTimecode {
                    mode: Mode::Absolute,
                    ..DeckTimecode::default()
                },
                false,
            );
            let mut check = |rig: &mut Rig, what: &str| {
                let (deck, needle) = (rig.position(), rig.cycles / cycles_s);
                if (deck - needle).abs() > 0.02 {
                    failures.push(format!(
                        "{format:?} noise {level}: {what}: deck {deck:.3} s, needle {needle:.3} s"
                    ));
                }
            };
            rig.play(2.0, |_| 1.0);
            check(&mut rig, "playing");
            rig.play(1.0, |_| -1.0);
            check(&mut rig, "pulled back");
            rig.play(1.0, |_| 1.0);
            for moved_s in [-20.0, 30.0, -5.0] {
                lift(&mut rig, 0.6, level);
                rig.cycles += moved_s * cycles_s;
                rig.play(0.5, |_| 1.0);
                check(&mut rig, &format!("put down {moved_s} s away"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

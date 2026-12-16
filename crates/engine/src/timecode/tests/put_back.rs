//! The needle lifted and put back close to where it left: the deck stops
//! when it is set to, with hum on the input too, and an absolute deck is
//! where the needle is afterwards.

use super::needle::{RECORDS, lift};
use super::*;

/// How long the needle is in the air.
const LIFT_S: f64 = 3.0;

#[test]
fn a_needle_put_back_near_where_it_left_places_an_absolute_deck() {
    // A DJ's report: "placing back the needle it does not place the
    // playhead correctly". Within a revolution of where it left, before
    // and after it, the deck lands at the needle within 20 ms.
    let mut failures = Vec::new();
    for format in RECORDS {
        let cycles_s = f64::from(format.definition().resolution);
        for lost in [LostSignal::Stop, LostSignal::Continue] {
            for (level, back_s) in [(0.0, -0.9), (0.0, -0.4), (0.002, 0.0), (0.01, 1.5)] {
                let mut rig = Rig::of(
                    format,
                    DeckTimecode {
                        mode: Mode::Absolute,
                        lost,
                        ..DeckTimecode::default()
                    },
                    false,
                );
                rig.play(2.0, |_| 1.0);
                let left_at = rig.cycles;
                lift(&mut rig, LIFT_S, level);
                rig.cycles = left_at + back_s * cycles_s;
                rig.play(1.0, |_| 1.0);
                let off = rig.position() - rig.cycles / cycles_s;
                if off.abs() > 0.02 {
                    failures.push(format!(
                        "{format:?} {lost:?} noise {level} back {back_s}: off by {off:.3} s"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_lifted_needle_stops_the_deck_with_hum_on_the_input_too() {
    // A DJ's report: the deck goes on after the needle is lifted. Set to
    // stop, it stops within 0.35 s and stays there, the input silent or
    // picking up hum and noise.
    let mut failures = Vec::new();
    for format in RECORDS {
        for mode in [Mode::Absolute, Mode::Relative] {
            for level in [0.0, 0.002, 0.01] {
                let mut rig = Rig::of(
                    format,
                    DeckTimecode {
                        mode,
                        lost: LostSignal::Stop,
                        ..DeckTimecode::default()
                    },
                    false,
                );
                rig.play(2.0, |_| 1.0);
                let from = rig.position();
                lift(&mut rig, 0.5, level);
                let ran_on = rig.position() - from;
                lift(&mut rig, LIFT_S, level);
                let crept = rig.position() - from - ran_on;
                if ran_on > 0.35 || crept.abs() > 0.005 {
                    failures.push(format!(
                        "{format:?} {mode:?} noise {level}: ran on {ran_on:.3} s, then {crept:.3} s"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

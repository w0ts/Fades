//! What is not a timecode record (music, hum) does not move its deck,
//! though the decoder finds bits in it; a record whose code does not read
//! for a while does.

use super::*;

/// One second of a sound that is not timecode: two tones that wander.
fn music(rig: &mut Rig, seconds: f64) {
    let blocks = (seconds * f64::from(RATE) / BLOCK as f64) as usize;
    let mut n = 0.0_f64;
    for _ in 0..blocks {
        rig.block_of(1.0, true, |_, _| {
            n += 1.0;
            let t = n / f64::from(RATE);
            let wander = 1.0 + 0.3 * (t * 9.0).sin();
            let l = (t * 900.0 * wander * std::f64::consts::TAU).sin() * 0.3;
            let r = (t * 1400.0 * wander * std::f64::consts::TAU).sin() * 0.3;
            (l as f32, r as f32)
        });
    }
}

fn rig(mode: Mode) -> Rig {
    Rig::new(DeckTimecode {
        mode,
        lost: LostSignal::Stop,
        ..DeckTimecode::default()
    })
}

#[test]
fn music_does_not_move_a_deck_before_its_code_was_read() {
    for mode in [Mode::Absolute, Mode::Relative] {
        let mut rig = rig(mode);
        music(&mut rig, 2.0);
        assert_eq!(rig.timecode().signal, Signal::Weak, "bits arrive");
        assert!(rig.position().abs() < 1e-6, "{mode:?}: {}", rig.position());
        assert!(!rig.controller.state().decks[0].playing, "{mode:?}");
        // A timecode record put on: it plays.
        rig.play(1.0, |_| 1.0);
        assert!(rig.controller.state().decks[0].playing, "{mode:?}");
    }
}

#[test]
fn a_music_record_put_on_after_a_timecode_one_does_not_move_the_deck() {
    let mut rig = rig(Mode::Relative);
    rig.play(2.0, |_| 1.0);
    rig.lift(1.0);
    let at = rig.position();
    music(&mut rig, 2.0);
    assert!(
        (rig.position() - at).abs() < 0.01,
        "{at} {}",
        rig.position()
    );
    assert!(!rig.controller.state().decks[0].playing);
}

#[test]
fn a_dirty_stretch_of_a_timecode_record_plays_on() {
    // The carrier is there but its bits do not verify: every cycle as loud
    // as the next, for two seconds.
    let mut rig = rig(Mode::Relative);
    rig.play(1.0, |_| 1.0);
    let at = rig.position();
    let blocks = (2.0 * f64::from(RATE) / BLOCK as f64) as usize;
    for _ in 0..blocks {
        rig.block_of(1.0, true, |_, cycles| {
            let turn = cycles.fract() * std::f64::consts::TAU;
            ((turn.sin() * 0.3) as f32, (turn.cos() * 0.3) as f32)
        });
    }
    assert_ne!(rig.timecode().signal, Signal::Ok);
    let moved = (rig.position() - at).abs();
    assert!(moved > 1.0, "it stopped: moved {moved} s");
    assert!(rig.controller.state().decks[0].playing);
}

#[test]
fn a_record_stopped_by_hand_is_followed_at_once_however_slowly_it_moves() {
    let mut rig = rig(Mode::Relative);
    rig.play(1.0, |_| 1.0);
    rig.play(0.4, |t| (1.0 - t / 0.4).max(0.0));
    rig.play(1.0, |_| 0.0);
    let at = rig.position();
    // A fifth of the speed for 0.05 s: 20 bits, too few to read the code.
    rig.play(0.05, |_| 0.2);
    rig.play(0.3, |_| 0.0);
    let moved = rig.position() - at;
    assert!((0.004..0.02).contains(&moved), "moved {moved} s");
}

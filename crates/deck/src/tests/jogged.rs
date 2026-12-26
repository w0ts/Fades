//! A jog wheel on a stopped deck moves it without a sound.

use super::*;

const RATE: u32 = 48_000;

/// A stopped deck at 2 s of a track that is loud everywhere.
fn stopped() -> Deck {
    let mut deck = Deck::new(RATE);
    deck.handle(Command::Load(ramp_at(RATE, 10)));
    deck.handle(Command::Seek { seconds: 2.0 });
    run(&mut deck, 512);
    deck
}

fn peak(out: &[f32]) -> f32 {
    out.iter().fold(0.0, |p, s| p.max(s.abs()))
}

/// Ten turns of 0.05 s, a block after each: the loudest sample.
fn turn(deck: &mut Deck) -> f32 {
    (0..10)
        .map(|_| {
            deck.handle(Command::ScratchMove(0.05));
            peak(&run(deck, 512))
        })
        .fold(0.0, f32::max)
}

#[test]
fn a_stopped_deck_follows_the_wheel_without_a_sound() {
    let mut deck = stopped();
    deck.handle(Command::JogStart);
    assert!(deck.state().scratching);
    assert!(turn(&mut deck) < f32::EPSILON);
    assert_near(deck.state().position_s, 2.5);
    deck.handle(Command::ScratchEnd);
    assert!(peak(&run(&mut deck, 512)) < f32::EPSILON);
    assert_near(deck.state().position_s, 2.5);
}

#[test]
fn other_scratches_of_a_stopped_deck_are_heard() {
    let mut deck = stopped();
    deck.handle(Command::JogStart);
    deck.handle(Command::ScratchEnd);
    deck.handle(Command::ScratchStart);
    assert!(turn(&mut deck) > 0.1, "a record or the mouse");
}

#[test]
fn a_playing_deck_under_the_wheel_is_heard() {
    let mut deck = stopped();
    deck.handle(Command::Play);
    run(&mut deck, 4_096);
    deck.handle(Command::JogStart);
    assert!(turn(&mut deck) > 0.1);
}

#[test]
fn play_pressed_under_the_wheel_is_heard_and_a_pause_there_falls_silent() {
    let mut deck = stopped();
    deck.handle(Command::JogStart);
    deck.handle(Command::Play);
    assert!(turn(&mut deck) > 0.1);
    deck.handle(Command::Pause);
    turn(&mut deck);
    assert!(turn(&mut deck) < f32::EPSILON);
}

/// The audio device is let go of after a while: nobody renders.
#[test]
fn the_wheel_moves_a_stopped_deck_that_nobody_renders() {
    let mut deck = stopped();
    deck.handle(Command::JogStart);
    deck.handle(Command::ScratchMove(0.5));
    deck.handle(Command::ScratchMove(-0.2));
    deck.handle(Command::ScratchEnd);
    assert_near(deck.state().position_s, 2.3);
}

#[test]
fn the_wheel_goes_round_an_active_loop() {
    let mut deck = stopped();
    deck.handle(Command::SetLoop(Some(LoopRange {
        start_s: 1.5,
        end_s: 2.5,
        active: true,
    })));
    deck.handle(Command::JogStart);
    deck.handle(Command::ScratchMove(0.7));
    assert_near(deck.state().position_s, 1.7);
}

/// The User, 2026-12-26 (a friend's report): a cue touched on a deck held
/// by its record, which stands still, made the deck sound: it slid from the
/// cue back to where the hand had it.
#[test]
fn a_jump_on_a_deck_held_still_lands_at_once_without_a_sound() {
    let jumps = [
        Command::Seek { seconds: 7.0 },
        Command::JumpToCue(HotcuePoint {
            start_s: 7.0,
            kind: CueKind::Cue,
            loop_s: None,
        }),
    ];
    for start in [Command::ScratchStart, Command::JogStart] {
        for jump in &jumps {
            // Held since the start, or braked by the hand while it played.
            for played in [false, true] {
                let what = format!("{start:?} {jump:?} played {played}");
                let mut deck = stopped();
                if played {
                    deck.handle(Command::Play);
                    run(&mut deck, 4_096);
                }
                deck.handle(start.clone());
                deck.handle(Command::ScratchMove(0.1));
                run(&mut deck, 4_096);
                deck.handle(Command::Pause);
                run(&mut deck, 24_000);
                deck.handle(jump.clone());
                let out = run(&mut deck, 48_000);
                assert!(peak(&out) < 1e-3, "{what}: heard {}", peak(&out));
                assert_near(deck.state().position_s, 7.0);
                // The hand moves on from there.
                deck.handle(Command::ScratchMove(0.5));
                run(&mut deck, 24_000);
                assert_near(deck.state().position_s, 7.5);
                deck.handle(Command::ScratchEnd);
                assert!(!deck.state().playing, "{what}: still stopped");
            }
        }
    }
}

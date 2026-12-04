//! Loops, beat jumps and quantized jumps on a grid whose tempo changes:
//! beats are counted where they are.

use fades_formats::tempo::{Anchor, TempoMap};

use super::*;

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

/// 120 BPM for 20 beats, then beats of 0.3 s (200 BPM) from 10 s on.
fn with_step_grid() -> Deck {
    let pin = |time_s, beat| Anchor { time_s, beat };
    let map = TempoMap::new(vec![pin(0.0, 0), pin(10.0, 20), pin(16.0, 40)], 120.0).unwrap();
    let mut deck = Deck::new(RATE);
    deck.handle(Command::Load(ramp(60)));
    deck.handle(Command::SetGrid(Some(Grid::shared(map))));
    deck
}

fn loop_s(deck: &Deck) -> (f64, f64) {
    let s = deck.state();
    (s.loop_start_s.unwrap(), s.loop_end_s.unwrap())
}

#[test]
fn an_auto_loop_holds_its_beats_across_a_tempo_change() {
    let mut deck = with_step_grid();
    deck.handle(Command::Seek { seconds: 9.5 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    let (start, end) = loop_s(&deck);
    close(start, 9.5);
    close(end, 10.0 + 3.0 * 0.3);
    // The same size again: the loop's own length, so it goes off.
    deck.handle(Command::AutoLoop { beats: 4.0 });
    assert!(!deck.state().loop_active);
}

#[test]
fn the_shortest_loops_are_beats_of_the_tempo_there() {
    let mut deck = with_step_grid();
    deck.handle(Command::Seek { seconds: 12.0 });
    deck.handle(Command::LoopIn);
    deck.handle(Command::LoopOut);
    close(loop_s(&deck).1, 12.3);
    deck.handle(Command::LoopScale(0.001));
    close(loop_s(&deck).1, 12.0 + 0.3 / 32.0);
}

#[test]
fn a_loop_moves_by_the_beats_at_each_end() {
    let mut deck = with_step_grid();
    deck.handle(Command::Seek { seconds: 9.0 });
    deck.handle(Command::AutoLoop { beats: 2.0 });
    close(loop_s(&deck).1, 10.0);
    deck.handle(Command::MoveLoop {
        edge: LoopEdge::Both,
        beats: Some(1.0),
        steps: 1,
    });
    let (start, end) = loop_s(&deck);
    close(start, 9.5);
    close(end, 10.3);
    deck.handle(Command::MoveLoop {
        edge: LoopEdge::Out,
        beats: Some(0.5),
        steps: -2,
    });
    close(loop_s(&deck).1, 10.0);
}

#[test]
fn a_quantized_jump_keeps_the_phase_in_beats() {
    let mut deck = with_step_grid();
    deck.handle(Command::SetQuantize(true));
    deck.handle(Command::Seek { seconds: 13.0 });
    deck.handle(Command::Hotcue(2));
    deck.handle(Command::Seek { seconds: 1.1 });
    deck.handle(Command::Play);
    run(&mut deck, 10);
    let before = wrap_phase(deck.beat_position().unwrap());
    deck.handle(Command::Hotcue(2));
    run(&mut deck, 30);
    let after = wrap_phase(deck.beat_position().unwrap());
    // 30 ms more at beats of 0.3 s, against 10 ms at 0.5 s before.
    let moved = 0.030 / 0.3;
    assert!(
        (after - before - moved).abs() < 0.02,
        "phase {before} became {after}"
    );
}

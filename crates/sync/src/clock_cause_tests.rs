//! The clock names what moved its beat on each pass (`SyncState::moved`).

use std::sync::Arc;

use fades_deck::{Command as DeckCommand, Grid, Track};

use super::*;

const RATE: u32 = 1_000;
const BLOCK: usize = 64;

fn deck(bpm: f64) -> Deck {
    let mut d = Deck::new(RATE);
    let samples = vec![0.25f32; 2 * RATE as usize * 600];
    d.handle(DeckCommand::Load(Arc::new(Track::from_stereo(
        RATE, samples,
    ))));
    d.handle(DeckCommand::SetGrid(Some(Grid::new(bpm, 0.0))));
    d
}

/// One pass and its block; what moved the clock on that pass.
fn pass(sync: &mut Sync, decks: &mut [Deck]) -> ClockCause {
    let mut out = vec![0.0f32; 2 * BLOCK];
    sync.update(decks, &[true; MAX_DECKS], BLOCK, RATE);
    for d in decks.iter_mut() {
        d.process(&mut out);
    }
    sync.state().moved
}

fn passes(sync: &mut Sync, decks: &mut [Deck], n: usize) -> ClockCause {
    (0..n).fold(ClockCause::Counted, |_, _| pass(sync, decks))
}

#[test]
fn a_master_s_start_jump_and_hand_over_are_each_named_once() {
    let mut decks = [deck(120.0), deck(120.0)];
    let mut sync = Sync::default();
    sync.handle(Command::SetSync(1, false));
    decks[0].handle(DeckCommand::Play);
    assert_eq!(
        pass(&mut sync, &mut decks),
        ClockCause::MasterChanged { from: None, to: 0 }
    );
    assert_eq!(passes(&mut sync, &mut decks, 20), ClockCause::Counted);
    decks[0].handle(DeckCommand::Seek { seconds: 200.0 });
    let jumped = (0..20)
        .map(|_| pass(&mut sync, &mut decks))
        .collect::<Vec<_>>();
    assert_eq!(
        jumped
            .iter()
            .filter(|&&m| m == ClockCause::MasterJumped(0))
            .count(),
        1,
        "{jumped:?}"
    );
    decks[1].handle(DeckCommand::Seek { seconds: 37.3 });
    decks[1].handle(DeckCommand::Play);
    passes(&mut sync, &mut decks, 20);
    let before = sync.state().clock_beat;
    decks[0].handle(DeckCommand::Pause);
    let handed = (0..40)
        .map(|_| pass(&mut sync, &mut decks))
        .collect::<Vec<_>>();
    assert_eq!(sync.state().master, Some(1));
    assert!(
        handed.contains(&ClockCause::MasterChanged {
            from: Some(0),
            to: 1
        }),
        "{handed:?}"
    );
    assert!(
        (sync.state().clock_beat - before).abs() > 100.0,
        "the clock took the new master's beat, hundreds of beats away"
    );
    assert_eq!(passes(&mut sync, &mut decks, 5), ClockCause::Counted);
}

#[test]
fn the_link_session_s_pull_and_a_set_clock_are_named() {
    let mut decks = [deck(120.0)];
    let mut sync = Sync::default();
    sync.handle(Command::SetLink(true));
    sync.follow_link(0.5);
    assert_eq!(pass(&mut sync, &mut decks), ClockCause::Link);
    assert_eq!(pass(&mut sync, &mut decks), ClockCause::Counted);
    sync.handle(Command::SetClock {
        bpm: 124.0,
        beat: 64.0,
    });
    assert_eq!(sync.state().moved, ClockCause::Set, "at once");
    assert_eq!(pass(&mut sync, &mut decks), ClockCause::Set);
    assert_eq!(pass(&mut sync, &mut decks), ClockCause::Counted);
}

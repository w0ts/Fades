//! A record's deck synced to another one that ends (or hands the lead
//! over): the record's deck leads on at the tempo it had.

use super::*;
use crate::{Grid, SyncCommand};

/// Deck 0 (the record's, 122.449 BPM) synced to deck 1 (120 BPM): it plays
/// at -2 % while the platter turns at its normal speed.
const FOLLOWED: f64 = 0.98;

fn following(mode: Mode) -> Rig {
    let mut rig = Rig::new(DeckTimecode {
        mode,
        ..DeckTimecode::default()
    });
    synced_to_a_master(&mut rig);
    let grid = Grid::new(120.0 / FOLLOWED, 0.0);
    for command in [
        Command::Deck(0, DeckCommand::SetGrid(Some(grid))),
        Command::Sync(SyncCommand::SetAutoMaster(true)),
    ] {
        rig.controller.send(command).unwrap();
    }
    rig.play(8.0, |_| 1.0);
    let state = rig.controller.state();
    assert_eq!(state.sync.master, Some(1));
    assert!((state.decks[0].tempo - FOLLOWED).abs() < 0.001);
    rig
}

fn tempo(rig: &mut Rig) -> f64 {
    rig.controller.state().decks[0].tempo
}

#[test]
fn a_synced_record_keeps_its_tempo_when_the_master_ends() {
    // A DJ's report: deck A at -2 % for the sync with deck B; when B's
    // track ends, A went back to its track's own tempo.
    for mode in [Mode::Relative, Mode::Absolute] {
        let mut rig = following(mode);
        let jumps = rig.controller.state().decks[0].jumps;
        let pause = Command::Deck(1, DeckCommand::Pause);
        rig.controller.send(pause).unwrap();
        rig.play(0.1, |_| 1.0);
        assert_eq!(rig.controller.state().sync.master, Some(0), "{mode:?}");
        let from = rig.position();
        rig.play(5.0, |_| 1.0);
        let played = rig.position() - from;
        let now = tempo(&mut rig);
        assert!((now - FOLLOWED).abs() < 0.002, "{mode:?}: tempo {now}");
        assert!(
            (played - 5.0 * FOLLOWED).abs() < 0.02,
            "{mode:?}: moved {played} s in 5 s"
        );
        let jumped = rig.controller.state().decks[0].jumps - jumps;
        assert_eq!(jumped, 0, "{mode:?}: no jump to the needle");
    }
}

#[test]
fn the_platter_s_pitch_still_moves_a_deck_that_took_the_lead() {
    let mut rig = following(Mode::Relative);
    let pause = Command::Deck(1, DeckCommand::Pause);
    rig.controller.send(pause).unwrap();
    rig.play(1.0, |_| 1.0);
    // The turntable's pitch fader up by 3 %.
    rig.play(2.0, |_| 1.03);
    let now = tempo(&mut rig);
    assert!((now - FOLLOWED * 1.03).abs() < 0.002, "tempo {now}");
    // Held by hand for a moment, let go: the same tempo.
    rig.play(1.0, |_| 0.0);
    rig.play(2.0, |_| 1.0);
    let now = tempo(&mut rig);
    assert!((now - FOLLOWED).abs() < 0.002, "after a stop: tempo {now}");
    // SYNC off: the platter's own speed.
    let off = Command::Sync(SyncCommand::SetSync(0, false));
    rig.controller.send(off).unwrap();
    rig.play(1.0, |_| 1.0);
    let now = tempo(&mut rig);
    assert!((now - 1.0).abs() < 0.002, "SYNC off: tempo {now}");
}

#[test]
fn a_synced_record_started_alone_plays_at_the_platter_s_speed() {
    // Nothing else plays: the record leads from its start, whatever tempo
    // the clock stood at.
    let mut rig = Rig::new(DeckTimecode::default());
    for command in [
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(130.0, 0.0)))),
        Command::Sync(SyncCommand::SetAutoMaster(true)),
        Command::Sync(SyncCommand::SetClockBpm(120.0)),
        Command::Sync(SyncCommand::SetSync(0, true)),
    ] {
        rig.controller.send(command).unwrap();
    }
    rig.play(0.5, |_| 0.0);
    rig.play(3.0, spin_up);
    assert_eq!(rig.controller.state().sync.master, Some(0));
    let now = tempo(&mut rig);
    assert!((now - 1.0).abs() < 0.002, "tempo {now}");
}

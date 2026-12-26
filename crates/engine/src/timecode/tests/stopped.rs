//! A deck whose record gives no signal (the platter stopped, the needle
//! lifted) is a stopped deck: it has no phase, and does not lead.

use super::*;

fn stopping(mode: Mode, lost: LostSignal) -> Rig {
    Rig::new(DeckTimecode {
        mode,
        lost,
        needle: NeedleMap::Adaptive,
        ..DeckTimecode::default()
    })
}

#[test]
fn a_deck_without_a_signal_is_stopped_and_its_phase_rests() {
    for mode in [Mode::Absolute, Mode::Relative] {
        // SYNC on, or off with the meter against the master all the same.
        for synced in [true, false] {
            let mut rig = stopping(mode, LostSignal::Stop);
            synced_to_a_master(&mut rig);
            if !synced {
                rig.controller
                    .send(Command::Sync(crate::SyncCommand::SetSync(0, false)))
                    .unwrap();
            }
            rig.play(2.0, |_| 1.0);
            let case = format!("{mode:?} synced {synced}");
            assert!(rig.controller.state().decks[0].playing, "{case}");
            rig.silent = true;
            rig.play(0.5, |_| 1.0);
            let at = rig.position();
            for _ in 0..20 {
                rig.play(0.07, |_| 1.0);
                let state = rig.controller.state();
                assert!(!state.decks[0].playing, "{case}: still playing");
                assert!(
                    state.sync.phase[0] == 0.0,
                    "{case}: {}",
                    state.sync.phase[0]
                );
            }
            assert!((rig.position() - at).abs() < 0.01, "{case}: it moved");
            // The needle back on the turning record: it plays, on the
            // clock's phase when synced.
            rig.silent = false;
            rig.play(1.0, |_| 1.0);
            let state = rig.controller.state();
            assert!(state.decks[0].playing, "{case}: it plays again");
            if synced {
                let phase = state.sync.phase[0];
                assert!(phase.abs() < 0.02, "{case}: out of phase by {phase}");
            }
        }
    }
}

#[test]
fn a_platter_stopped_and_moved_by_hand_moves_a_stopped_deck() {
    let mut rig = stopping(Mode::Relative, LostSignal::Stop);
    rig.play(1.0, |_| 1.0);
    rig.play(0.5, |t| (1.0 - 2.0 * t).max(0.0));
    rig.play(0.5, |_| 0.0);
    assert!(!rig.controller.state().decks[0].playing);
    let at = rig.position();
    // Turned back by hand, slowly, to look for a place: no start.
    rig.play(1.0, |_| -0.4);
    let moved = rig.position() - at;
    assert!((moved + 0.4).abs() < 0.05, "moved {moved} s");
    assert!(!rig.controller.state().decks[0].playing);
    rig.play(1.0, spin_up);
    assert!(rig.controller.state().decks[0].playing);
}

#[test]
fn a_leading_record_that_stops_gives_the_lead_to_the_deck_that_plays() {
    let mut rig = stopping(Mode::Relative, LostSignal::Stop);
    synced_to_a_master(&mut rig);
    rig.play(1.0, |_| 1.0);
    rig.controller
        .send(Command::Sync(crate::SyncCommand::SetMaster(Some(0))))
        .unwrap();
    rig.play(2.0, |_| 1.0);
    assert_eq!(rig.controller.state().sync.master, Some(0));
    rig.silent = true;
    rig.play(0.5, |_| 1.0);
    assert_eq!(rig.controller.state().sync.master, Some(1));
}

#[test]
fn a_lifted_needle_set_to_play_on_keeps_the_deck_playing() {
    let mut rig = stopping(Mode::Relative, LostSignal::Continue);
    rig.play(1.0, |_| 1.0);
    rig.lift(1.0);
    assert!(rig.timecode().coasting);
    assert!(rig.controller.state().decks[0].playing);
}

/// The User, 2026-12-26 (a friend's report): touching a cue on a deck whose
/// record stands still made it sound.
#[test]
fn a_cue_touched_under_a_standing_record_moves_the_deck_in_silence() {
    for (mode, braked) in [
        (Mode::Absolute, false),
        (Mode::Absolute, true),
        (Mode::Relative, false),
        (Mode::Relative, true),
    ] {
        let mut rig = stopping(mode, LostSignal::Stop);
        if braked {
            rig.play(1.5, |_| 1.0);
            rig.play(1.0, |t| (1.0 - 2.0 * t).max(0.0));
        }
        rig.play(0.5, |_| 0.0);
        rig.controller
            .send(Command::Deck(0, DeckCommand::Seek { seconds: 30.0 }))
            .unwrap();
        let mut peak = 0.0_f32;
        for _ in 0..200 {
            peak = rig
                .standing_block()
                .iter()
                .fold(peak, |p, v| p.max(v.abs()));
        }
        assert!(peak < 1e-3, "{mode:?} braked {braked}: heard {peak}");
        assert!(
            (rig.position() - 30.0).abs() < 0.01,
            "{mode:?} braked {braked}"
        );
        // The record turned plays on from the cue.
        rig.play(1.0, spin_up);
        let at = rig.position();
        assert!(
            (30.0..31.1).contains(&at),
            "{mode:?} braked {braked}: at {at}"
        );
    }
}

//! Moves (beat jumps) of a synced deck while both decks play: whole beats
//! keep it on the master's beat, a part of a beat leaves the phase lock.

use std::sync::Arc;

use fades_engine::{
    Command, Controller, DeckCommand, Grid, KeylockEngine, Renderer, SyncCommand, Track, channel,
};

const RATE: u32 = 48_000;
const SOURCE_RATE: u32 = 44_100;
const BLOCK: usize = 256;
const MOVES: [f64; 8] = [1.0, 4.0, 16.0, -16.0, -4.0, -1.0, 32.0, -32.0];

fn track() -> Arc<Track> {
    let frames = SOURCE_RATE as usize * 90;
    let samples = (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * 0.05).sin() * 0.3;
            [v, v]
        })
        .collect();
    Arc::new(Track::from_stereo(SOURCE_RATE, samples))
}

fn send(controller: &mut Controller, command: Command) {
    controller.send(command).unwrap();
}

fn render(renderer: &mut Renderer, blocks: usize) {
    let mut out = vec![0.0; 2 * BLOCK];
    for _ in 0..blocks {
        renderer.render(&mut out, 2, None);
    }
}

/// Deck B's place in its beat against the master deck A's, −0.5 … 0.5
/// (A at 128 BPM, B at 122: B plays faster than its own tempo).
fn phase(controller: &mut Controller) -> f64 {
    let state = controller.state();
    let beat = |i: usize| {
        let deck = &state.decks[i];
        deck.grid.unwrap().beat
    };
    (beat(1) - beat(0) + 0.5).rem_euclid(1.0) - 0.5
}

/// A plays; B, synced, starts after it and settles on its beat.
fn playing(keylock: Option<KeylockEngine>, quantize: bool, b_grid: Grid) -> (Renderer, Controller) {
    let (mut renderer, mut controller) = channel(RATE);
    let track = track();
    for (deck, grid) in [(0, Grid::new(128.0, 0.1)), (1, b_grid)] {
        let commands = [
            DeckCommand::Load(Arc::clone(&track)),
            DeckCommand::SetGrid(Some(grid)),
            DeckCommand::SetQuantize(quantize),
        ];
        for command in commands {
            send(&mut controller, Command::Deck(deck, command));
        }
        if let Some(engine) = keylock {
            if let Some(command) = controller.keylock_command(deck, engine) {
                send(&mut controller, command);
            }
            send(
                &mut controller,
                Command::Deck(deck, DeckCommand::SetKeylock(true)),
            );
        }
    }
    send(
        &mut controller,
        Command::Deck(0, DeckCommand::Seek { seconds: 20.0 }),
    );
    send(
        &mut controller,
        Command::Deck(1, DeckCommand::Seek { seconds: 25.0 }),
    );
    send(&mut controller, Command::Deck(0, DeckCommand::Play));
    render(&mut renderer, 20);
    send(
        &mut controller,
        Command::Sync(SyncCommand::SetSync(1, true)),
    );
    send(&mut controller, Command::Deck(1, DeckCommand::Play));
    render(&mut renderer, 200);
    (renderer, controller)
}

fn jump(controller: &mut Controller, beats: f64) {
    let command = DeckCommand::BeatJump {
        beats,
        stay_in_loop: false,
    };
    send(controller, Command::Deck(1, command));
}

/// Moves B through the track, a few blocks apart and now and then two at
/// once, and returns how far off A's beat it got at worst, block by block.
fn worst_after_moves(renderer: &mut Renderer, controller: &mut Controller) -> f64 {
    let mut worst: f64 = 0.0;
    for (n, &beats) in MOVES.iter().cycle().take(3 * MOVES.len()).enumerate() {
        jump(controller, beats);
        if n % 5 == 0 {
            jump(controller, beats);
        }
        for _ in 0..=n % 3 {
            render(renderer, 1);
            worst = worst.max(phase(controller).abs());
        }
    }
    worst
}

#[test]
fn whole_beat_moves_keep_a_synced_deck_on_the_masters_beat() {
    for keylock in [None, Some(KeylockEngine::Light), Some(KeylockEngine::Fine)] {
        for quantize in [false, true] {
            let case = format!("keylock {keylock:?}, quantize {quantize}");
            let (mut renderer, mut controller) = playing(keylock, quantize, Grid::new(122.0, 0.37));
            assert!(phase(&mut controller).abs() < 1e-6, "{case}: settled");
            let worst = worst_after_moves(&mut renderer, &mut controller);
            assert!(worst < 1e-6, "{case}: off the beat by {worst}");
            let sync = controller.state().sync;
            assert!(sync.synced[1] && sync.phase_locked[1], "{case}: {sync:?}");
        }
    }
}

#[test]
fn whole_beat_moves_count_the_beats_of_a_grid_with_tempo_markers() {
    let grid = Grid::new(122.0, 0.37).with_markers(&[30.003, 61.2]);
    let (mut renderer, mut controller) = playing(None, false, grid);
    assert!(phase(&mut controller).abs() < 1e-6, "settled");
    let worst = worst_after_moves(&mut renderer, &mut controller);
    // Within sync's own tolerance: crossing a marker the beat length
    // changes inside a block.
    assert!(worst < 1e-3, "off the beat by {worst}");
}

#[test]
fn a_move_by_part_of_a_beat_leaves_the_phase_lock_instead_of_being_pulled_back() {
    let (mut renderer, mut controller) = playing(None, false, Grid::new(122.0, 0.37));
    jump(&mut controller, 0.5);
    render(&mut renderer, 300);
    let gap = phase(&mut controller).abs();
    assert!((gap - 0.5).abs() < 1e-6, "moved half a beat: {gap}");
    let sync = controller.state().sync;
    assert!(sync.synced[1] && !sync.phase_locked[1], "tempo sync only");
    send(
        &mut controller,
        Command::Sync(SyncCommand::SetSync(1, true)),
    );
    render(&mut renderer, 20);
    assert!(
        phase(&mut controller).abs() < 1e-6,
        "SYNC locks the beat again"
    );
}

#[test]
fn the_follower_stays_on_the_beat_of_a_master_that_jumps() {
    use fades_engine::{CueKind, HotcuePoint};
    let jump = |beats| DeckCommand::BeatJump {
        beats,
        stay_in_loop: false,
    };
    // The auto master, with its SYNC off and on.
    for master_synced in [false, true] {
        let (mut renderer, mut controller) = playing(None, false, Grid::new(122.0, 0.37));
        if master_synced {
            send(
                &mut controller,
                Command::Sync(SyncCommand::SetSync(0, true)),
            );
            render(&mut renderer, 20);
        }
        assert_eq!(controller.state().sync.master, Some(0));
        let moves = [
            jump(0.25),
            jump(0.5),
            jump(1.0),
            jump(4.0),
            jump(-0.25),
            DeckCommand::Seek { seconds: 33.3 },
            DeckCommand::JumpToCue(HotcuePoint {
                start_s: 41.17,
                kind: CueKind::Cue,
                loop_s: None,
            }),
        ];
        for command in moves {
            let case = format!("master synced {master_synced}, {command:?}");
            send(&mut controller, Command::Deck(0, command));
            render(&mut renderer, 3);
            let gap = phase(&mut controller).abs();
            assert!(gap < 1e-6, "{case}: off the master's beat by {gap}");
            let sync = controller.state().sync;
            assert_eq!(sync.master, Some(0), "{case}");
            assert!(sync.synced[1] && sync.phase_locked[1], "{case}");
            render(&mut renderer, 20);
        }
    }
}

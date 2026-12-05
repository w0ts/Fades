//! Sync on tempo maps: a master whose tempo ramps or steps leads the clock
//! beat for beat, followers keep within a millisecond of it, and a synced
//! deck keeps its multiple while the tempo drifts.

use std::sync::Arc;

use fades_deck::{Command as DeckCommand, Grid, Track};
use fades_formats::tempo::{Anchor, TempoMap};

use super::midi_clock::{ClockSender, TICK};
use super::*;

/// 5.25 ms blocks, as a 256-frame block at 48 kHz.
const RATE: u32 = 8_000;
const BLOCK: usize = 42;
const TRACK_S: usize = 150;
/// Where the tempo maps start: their beat 0.
const START_S: f64 = 0.2;

/// Pins at the beats given with the tempo of the stretch each one starts;
/// the last tempo goes on after the last pin.
fn map(stretches: &[(i64, f64)]) -> TempoMap {
    let mut anchors = vec![Anchor {
        time_s: START_S,
        beat: 0,
    }];
    let mut bpm = stretches[0].1;
    for &(beat, next) in &stretches[1..] {
        let last = anchors[anchors.len() - 1];
        anchors.push(Anchor {
            time_s: last.time_s + (beat - last.beat) as f64 * 60.0 / bpm,
            beat,
        });
        bpm = next;
    }
    let last = anchors[anchors.len() - 1];
    anchors.push(Anchor {
        time_s: last.time_s + 60.0 / bpm,
        beat: last.beat + 1,
    });
    TempoMap::new(anchors, stretches[0].1).unwrap()
}

/// `from` until `at` beats, then a rise to `to` over `beats` beats, a
/// pin a beat; then `to`.
fn ramp(from: f64, to: f64, at: i64, beats: i64) -> Grid {
    let mut stretches = vec![(0, from)];
    stretches
        .extend((1..=beats).map(|k| (at + k - 1, from + (to - from) * k as f64 / beats as f64)));
    Grid::shared(map(&stretches))
}

/// `from` until `at` beats, then `to`.
fn step(from: f64, to: f64, at: i64) -> Grid {
    Grid::shared(map(&[(0, from), (at, to)]))
}

fn constant(bpm: f64) -> Grid {
    Grid::shared(TempoMap::constant(bpm, START_S).unwrap())
}

fn deck(grid: Grid) -> Deck {
    let mut d = Deck::new(RATE);
    let samples = vec![0.25f32; 2 * RATE as usize * TRACK_S];
    d.handle(DeckCommand::Load(Arc::new(Track::from_stereo(
        RATE, samples,
    ))));
    d.handle(DeckCommand::SetGrid(Some(grid)));
    d
}

fn block(sync: &mut Sync, decks: &mut [Deck]) {
    let mut out = vec![0.0f32; 2 * BLOCK];
    sync.update(decks, &[true; MAX_DECKS], BLOCK, RATE);
    for d in decks.iter_mut() {
        d.process(&mut out);
    }
}

/// How far deck `i` is off the master's (deck 0) beat, in ms of its own
/// beats as it plays them.
fn error_ms(sync: &Sync, decks: &[Deck], i: usize) -> f64 {
    let m = sync.multiple[i].unwrap();
    let master = decks[0].beat_position().unwrap();
    let error = wrap_phase(master * m - decks[i].beat_position().unwrap());
    error * 60.0 / (sync.state.clock_bpm * m) * 1e3
}

/// Master on deck 0 from `master_s`, deck 1 synced from `follower_s`.
fn start(master: Grid, follower: Grid, master_s: f64, follower_s: f64) -> (Sync, [Deck; 2]) {
    let mut decks = [deck(master), deck(follower)];
    let mut sync = Sync::default();
    sync.handle(Command::SetMaster(Some(0)));
    decks[0].handle(DeckCommand::Seek { seconds: master_s });
    decks[1].handle(DeckCommand::Seek {
        seconds: follower_s,
    });
    decks[0].handle(DeckCommand::Play);
    block(&mut sync, &mut decks);
    sync.handle(Command::SetSync(1, true));
    decks[1].handle(DeckCommand::Play);
    // The follower lines up (a jump after a declick) and settles.
    for _ in 0..40 {
        block(&mut sync, &mut decks);
    }
    (sync, decks)
}

/// The worst error over `seconds`, block by block, and the master's beats
/// played.
fn worst_over(sync: &mut Sync, decks: &mut [Deck; 2], seconds: f64) -> (f64, f64) {
    let blocks = (seconds * f64::from(RATE) / BLOCK as f64) as usize;
    let first = decks[0].beat_position().unwrap();
    let mut worst: f64 = 0.0;
    for _ in 0..blocks {
        block(sync, decks);
        worst = worst.max(error_ms(sync, decks, 1).abs());
    }
    (worst, decks[0].beat_position().unwrap() - first)
}

#[test]
fn a_follower_keeps_to_a_master_ramping_from_120_to_130_over_16_bars() {
    // The ramp from beat 16 (8.2 s) to beat 80.
    let (mut sync, mut decks) = start(ramp(120.0, 130.0, 16, 64), constant(124.0), 1.0, 7.0);
    let (worst, beats) = worst_over(&mut sync, &mut decks, 60.0);
    assert!(beats > 100.0, "the run crosses the ramp: {beats} beats");
    assert!(worst < 1.0, "off the master's beat by {worst} ms");
    assert!((sync.state.clock_bpm - 130.0).abs() < 1e-9);
    assert!((decks[1].state().tempo * 124.0 - 130.0).abs() < 0.2);
}

#[test]
fn a_follower_keeps_to_a_master_stepping_from_120_to_128() {
    let (mut sync, mut decks) = start(step(120.0, 128.0, 32), constant(125.0), 10.0, 3.0);
    let (worst, _) = worst_over(&mut sync, &mut decks, 30.0);
    assert!(worst < 1.0, "off the master's beat by {worst} ms");
    assert!((sync.state.clock_bpm - 128.0).abs() < 1e-9);
}

#[test]
fn a_variable_follower_keeps_to_a_steady_master() {
    let (mut sync, mut decks) = start(constant(122.0), ramp(118.0, 126.0, 8, 48), 5.0, 2.0);
    let (worst, _) = worst_over(&mut sync, &mut decks, 40.0);
    assert!(worst < 1.0, "off the master's beat by {worst} ms");
    let (mut sync, mut decks) = start(constant(122.0), step(119.0, 127.0, 24), 5.0, 2.0);
    let (worst, _) = worst_over(&mut sync, &mut decks, 30.0);
    assert!(worst < 1.0, "off the master's beat by {worst} ms (step)");
}

#[test]
fn two_variable_decks_keep_together() {
    let (mut sync, mut decks) = start(step(120.0, 128.0, 32), ramp(121.0, 131.0, 20, 64), 8.0, 4.0);
    let (worst, _) = worst_over(&mut sync, &mut decks, 50.0);
    assert!(worst < 1.0, "off the master's beat by {worst} ms");
}

#[test]
fn loops_and_beat_jumps_across_a_tempo_change_stay_on_the_beat() {
    // The follower's tempo steps at its beat 64 (32.2 s).
    let (mut sync, mut decks) = start(constant(124.0), step(120.0, 128.0, 64), 5.0, 29.0);
    let (worst, _) = worst_over(&mut sync, &mut decks, 2.0);
    assert!(worst < 1.0, "settled: {worst} ms");
    // Eight beats from beat 62: across the step, played round a few times.
    let loop_start = decks[1].grid().unwrap().time_of(62.0);
    while decks[1].state().position_s < loop_start {
        block(&mut sync, &mut decks);
    }
    decks[1].handle(DeckCommand::SetSnap(true));
    decks[1].handle(DeckCommand::AutoLoop { beats: 8.0 });
    let state = decks[1].state();
    let grid = decks[1].grid().unwrap();
    let beats = grid.beat_at(state.loop_end_s.unwrap()) - grid.beat_at(state.loop_start_s.unwrap());
    assert!((beats - 8.0).abs() < 1e-9, "a loop of {beats} beats");
    let (worst, _) = worst_over(&mut sync, &mut decks, 12.0);
    assert!(worst < 1.0, "looping: {worst} ms");
    decks[1].handle(DeckCommand::LoopToggle);
    for beats in [16.0, -16.0, 4.0, -8.0, 32.0] {
        sync.jumped(1, beats);
        decks[1].handle(DeckCommand::BeatJump {
            beats,
            stay_in_loop: false,
        });
        let (worst, _) = worst_over(&mut sync, &mut decks, 1.5);
        assert!(worst < 1.0, "jump of {beats}: {worst} ms");
        assert!(sync.state.phase_locked[1]);
    }
}

#[test]
fn a_drift_of_3_percent_never_flips_the_multiple() {
    // The master swings ±3 % around 120 every two bars; 85 × √2 is 120.2,
    // so the nearest multiple of an 85 BPM follower changes with each swing.
    let swings: Vec<(i64, f64)> = (0..40)
        .map(|k| (k * 8, if k % 2 == 0 { 116.4 } else { 123.6 }))
        .collect();
    let master = Grid::shared(map(&swings));
    let nearest: Vec<f64> = [116.4, 123.6]
        .iter()
        .map(|&bpm| grid_multiple(bpm, 85.0))
        .collect();
    assert_ne!(
        nearest[0], nearest[1],
        "the swing crosses the halfway point"
    );
    let (mut sync, mut decks) = start(master, constant(85.0), 1.0, 3.0);
    let held = sync.multiple[1].unwrap();
    let mut tempo = decks[1].state().tempo;
    for _ in 0..(60 * RATE as usize / BLOCK) {
        block(&mut sync, &mut decks);
        assert_eq!(sync.multiple[1], Some(held), "the multiple flipped");
        let now = decks[1].state().tempo;
        assert!(
            (now / tempo - 1.0).abs() < 0.08,
            "tempo jumped {tempo} → {now}"
        );
        tempo = now;
        assert!(error_ms(&sync, &decks, 1).abs() < 1.0);
    }
}

#[test]
fn the_held_multiple_changes_only_well_past_the_halfway_point() {
    assert_eq!(held_multiple(None, 120.0, 85.0), 1.0);
    assert_eq!(held_multiple(None, 120.4, 85.0), 0.5);
    assert_eq!(held_multiple(Some(1.0), 124.0, 85.0), 1.0);
    assert_eq!(held_multiple(Some(0.5), 116.0, 85.0), 0.5);
    assert_eq!(held_multiple(Some(1.0), 135.0, 85.0), 0.5, "far past");
    assert_eq!(held_multiple(Some(2.0), 120.0, 120.0), 1.0, "far off");
}

#[test]
fn the_clock_and_midi_clock_follow_the_masters_local_tempo_exactly() {
    let (mut sync, mut decks) = start(ramp(120.0, 130.0, 8, 64), constant(126.0), 2.0, 2.0);
    let mut sender = ClockSender::default();
    sender.set_send(true, |_, _| {});
    let first = decks[0].beat_position().unwrap();
    let mut ticks = 0;
    let mut started = None;
    for _ in 0..(50 * RATE as usize / BLOCK) {
        let beat = sync.state.clock_beat;
        // The master's tempo where the block starts: its local tempo.
        let master = decks[0].local_bpm().unwrap() * decks[0].state().tempo;
        let master_beat = decks[0].beat_position().unwrap();
        block(&mut sync, &mut decks);
        let clock = sync.state().clock_bpm;
        // Link and MIDI clock send this tempo as it is.
        assert_eq!(clock.to_bits(), master.to_bits(), "{clock} for {master}");
        // The clock's beat is the master's, not a count that drifts off it.
        assert_eq!(sync.state.clock_beat.to_bits(), master_beat.to_bits());
        sender.block(clock, beat, BLOCK, RATE, |_, byte| {
            if byte == TICK {
                ticks += 1;
            } else {
                started.get_or_insert(beat);
            }
        });
    }
    let played = decks[0].beat_position().unwrap() - first;
    let start = started.expect("the clock started") - first;
    let beats = f64::from(ticks) / 24.0;
    assert!(
        (beats - (played - start)).abs() < 0.1,
        "{beats} beats of MIDI clock for {} beats played",
        played - start
    );
}

#[test]
fn a_seek_on_a_synced_deck_keeps_its_multiple() {
    // 88 BPM against 120 then 128.57: the nearest multiple is 1, then 2.
    assert_eq!(grid_multiple(88.0, 120.0), 1.0);
    assert_eq!(grid_multiple(88.0, 128.57), 2.0);
    let (mut sync, mut decks) = start(constant(88.0), step(120.0, 128.57, 32), 1.0, 1.0);
    assert_eq!(sync.multiple[1], Some(1.0));
    // A click into the faster stretch, as a drag on the overview sends.
    let into = START_S + 32.0 * 60.0 / 120.0 + 8.0 * 60.0 / 128.57;
    decks[1].handle(DeckCommand::Seek { seconds: into });
    for _ in 0..40 {
        block(&mut sync, &mut decks);
    }
    assert!(decks[1].position_s().unwrap() > into - 2.0, "it went there");
    assert_eq!(sync.multiple[1], Some(1.0), "the multiple flipped");
    let tempo = decks[1].state().tempo;
    assert!((tempo - 88.0 / 128.57).abs() < 0.01, "tempo {tempo}");
    assert!(error_ms(&sync, &decks, 1).abs() < 1.0);
}

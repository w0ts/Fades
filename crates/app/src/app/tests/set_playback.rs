//! A set played back: the recorded moves, carried out by the lane on the
//! same frames with the same tracks, sound as they sounded, bit for bit,
//! every time it plays.

use std::time::{Duration, Instant};

use fades_control::{Action, Trigger};

use super::{Harness, RATE, WAIT, write_wav};
use crate::features::Feature;
use crate::set_file;

pub(super) const BLOCK: usize = 256;

/// A track whose every sample differs: any offset or change shows.
pub(super) fn tone(h: &Harness, name: &str, step: f32) -> std::path::PathBuf {
    let samples: Vec<i16> = (0..3 * RATE as usize)
        .flat_map(|i| {
            let v = ((i as f32 * step).sin() * 12_000.0) as i16;
            [v, v / 2]
        })
        .collect();
    write_wav(&h.dir, name, &samples)
}

/// One callback into `heard`, then a frame of the interface.
pub(super) fn tick(h: &mut Harness, heard: &mut Vec<f32>) {
    let mut out = vec![0.0; 2 * BLOCK];
    h.renderer.render(&mut out, 2, None);
    heard.extend_from_slice(&out);
    h.ui_frame();
}

pub(super) fn ticks(h: &mut Harness, heard: &mut Vec<f32>, n: usize) {
    for _ in 0..n {
        tick(h, heard);
    }
}

pub(super) fn mixer(h: &mut Harness, action: Action, value: f32) {
    let mut out = Vec::new();
    h.app.mixer.apply(action, Trigger::Set(value), &mut out);
    h.app.outbox.extend(out);
    h.app.flush();
}

/// Records a scripted set: two tracks, played, mixed, a load over a
/// playing deck. Returns the set and what it sounded like.
pub(super) fn record(h: &mut Harness) -> (std::path::PathBuf, Vec<f32>) {
    record_with(h, false)
}

/// Fine keylock on deck 0, a delay on channel 0 through FX unit 1, and the
/// channel's filter turned: the state those carry plays back too.
fn stateful_moves(h: &mut Harness) {
    use fades_engine::{Command, EffectKind, FxCommand, KeylockEngine, create_effect, keylock_of};
    let rate = h.app.output_rate();
    h.app.outbox.extend([
        Command::Keylock(0, keylock_of(KeylockEngine::Fine, rate)),
        Command::Fx(FxCommand::SetEffect {
            unit: 0,
            slot: 0,
            effects: std::array::from_fn(|_| create_effect(EffectKind::Delay, rate)),
        }),
        Command::Fx(FxCommand::SetAmount(0, 0, 0.8)),
        Command::Fx(FxCommand::SetDryWet(0, 0.6)),
        Command::Fx(FxCommand::Assign {
            channel: 0,
            unit: 0,
            on: true,
        }),
        Command::Fx(FxCommand::SetOn(0, true)),
    ]);
    h.app.flush();
    mixer(h, Action::Filter { channel: 0 }, 0.3);
}

fn record_with(h: &mut Harness, stateful: bool) -> (std::path::PathBuf, Vec<f32>) {
    let files = [tone(h, "A", 0.031), tone(h, "B", 0.017)];
    let ids = h.app.browser.add_files(&files);
    h.app.toggle_set_recording();
    // The set starts at the callback that takes the press: the recording
    // runs once the interface has the engine's state from it.
    let mut heard = Vec::new();
    while h.app.set.recording.is_none() {
        tick(h, &mut heard);
    }
    if stateful {
        stateful_moves(h);
    }
    h.app.load_from_library(0, ids[0]);
    while !h.app.engine_state().decks[0].loaded {
        tick(h, &mut heard);
    }
    ticks(h, &mut heard, 4);
    h.press(Action::PlayPause { deck: 0 });
    ticks(h, &mut heard, 30);
    mixer(h, Action::Volume { channel: 0 }, 0.6);
    ticks(h, &mut heard, 10);
    mixer(h, Action::Crossfader, 0.2);
    h.app.load_from_library(1, ids[1]);
    while !h.app.engine_state().decks[1].loaded {
        tick(h, &mut heard);
    }
    h.press(Action::PlayPause { deck: 1 });
    ticks(h, &mut heard, 20);
    mixer(h, Action::Volume { channel: 1 }, 0.3);
    ticks(h, &mut heard, 10);
    // Over the playing deck: it waits for the deck's fade.
    h.app.load_from_library(0, ids[1]);
    ticks(h, &mut heard, 30);
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    (sets[0].clone(), heard)
}

/// Plays the set and renders as many frames as `length`, each callback
/// only once the feeder put its moves in the lane.
fn play(h: &mut Harness, set: &std::path::Path, length: usize) -> Vec<f32> {
    play_with(h, set, length, |_| {})
}

/// [`play`], `before` run before each callback (what arrives from outside).
pub(super) fn play_with(
    h: &mut Harness,
    set: &std::path::Path,
    length: usize,
    mut before: impl FnMut(&mut Harness),
) -> Vec<f32> {
    h.app.play_set(set);
    assert!(h.app.set_playing());
    let start = Instant::now();
    while !h.app.set_playback_fed(0) {
        assert!(start.elapsed() < WAIT, "timed out: the lane goes in");
        // The decks fall silent before it.
        h.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut played = Vec::new();
    while played.len() < length {
        let next = (played.len() / 2 + BLOCK) as u64;
        while !h.app.set_playback_fed(next) {
            assert!(start.elapsed() < WAIT, "timed out: the feeder");
            std::thread::sleep(Duration::from_millis(2));
        }
        before(h);
        tick(h, &mut played);
    }
    played.truncate(length);
    played
}

/// Whether `played` is `heard` bit for bit, but for the one known
/// difference: until the set first sounds, the recording holds the
/// limiter's anti-denormal offset its engine carried from before the set
/// (exactly `LIMITER_OFFSET`), where the playback's fresh limiter holds
/// nothing yet. The first frame that differs otherwise.
pub(super) fn difference_but_the_limiter_offset(
    heard: &[f32],
    played: &[f32],
) -> Option<(usize, f32, f32)> {
    let sounds = heard
        .iter()
        .position(|x| x.abs() > 1e-6)
        .unwrap_or(heard.len());
    heard
        .iter()
        .zip(played)
        .enumerate()
        .position(|(i, (x, y))| {
            let offset = i < sounds && *y == 0.0 && *x == fades_engine::LIMITER_OFFSET;
            x.to_bits() != y.to_bits() && !offset
        })
        .map(|i| (i / 2, heard[i], played[i]))
}

#[test]
fn a_recorded_set_plays_back_bit_for_bit_every_time() {
    let mut h = Harness::new("set-play-bits");
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (set, heard) = record(&mut h);
    assert!(heard.iter().any(|x| x.abs() > 0.05), "the set sounded");
    for run in 0..2 {
        let played = play(&mut h, &set, heard.len());
        assert_eq!(
            difference_but_the_limiter_offset(&heard, &played),
            None,
            "run {run}: the first frame that differs (frame, recorded, played)"
        );
        h.until("the playback ends", |app| !app.set_playing());
    }
}

#[test]
fn a_set_with_fine_keylock_fx_and_filter_plays_back_bit_for_bit() {
    let mut h = Harness::new("set-play-state");
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (set, heard) = record_with(&mut h, true);
    assert!(heard.iter().any(|x| x.abs() > 0.05), "the set sounded");
    let played = play(&mut h, &set, heard.len());
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "the first frame that differs (frame, recorded, played)"
    );
}

/// A move of the User's (a gesture), as the interface or a controller
/// sends it.
pub(super) fn gesture(h: &mut Harness, action: Action, value: f32) {
    h.app.gestures.begin(h.app.outbox.len());
    let mut out = Vec::new();
    h.app.mixer.apply(action, Trigger::Set(value), &mut out);
    h.app.outbox.extend(out);
    h.app.gestures.end(h.app.outbox.len());
    h.app.flush();
}

#[test]
fn while_a_set_plays_the_users_move_takes_the_control_and_the_apps_logic_does_not() {
    use fades_engine::takeover::Key;
    let mut h = Harness::new("set-play-take");
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.frame();
    let (set, _) = record(&mut h);
    mixer(&mut h, Action::Crossfader, 0.9);
    let mut heard = Vec::new();
    ticks(&mut h, &mut heard, 4);
    h.app.play_set(&set);
    h.until("the set plays", |app| {
        app.set_played().is_some_and(|f| f > 0)
    });
    // The app's own logic for a control the set holds waits: no touch.
    // (The set's crossfader stands at 0.5 here.)
    mixer(&mut h, Action::Crossfader, 0.45);
    ticks(&mut h, &mut heard, 2);
    assert!((h.app.engine_state().mixer.crossfader - 0.45).abs() > 1e-3);
    assert_eq!(h.app.taken_keys(), [], "the app's logic never takes");
    // The User's move takes it.
    gesture(&mut h, Action::Crossfader, 0.7);
    ticks(&mut h, &mut heard, 2);
    assert!((h.app.engine_state().mixer.crossfader - 0.7).abs() < 1e-3);
    assert_eq!(h.app.taken_keys(), [Key::Crossfader]);
    // Given back, the set's value is back at once.
    h.app.give_back(Key::Crossfader);
    ticks(&mut h, &mut heard, 2);
    assert_eq!(h.app.taken_keys(), []);
    assert!((h.app.engine_state().mixer.crossfader - 0.7).abs() > 1e-3);
    h.app.stop_set_playback();
    assert!(!h.app.set_playing());
    ticks(&mut h, &mut heard, 4);
    let state = h.app.engine_state();
    assert!((0..fades_engine::DECKS).all(|d| !state.decks[d].playing));
    // What the User had before the set is back.
    assert!(
        (state.mixer.crossfader - 0.9).abs() < 1e-3,
        "{}",
        state.mixer.crossfader
    );
    assert!((h.app.mixer.crossfader() - 0.9).abs() < 1e-3);
    // What the User played is kept as a take of the set.
    h.until("the take is written", |app| !app.take_closing());
    let takes = set_file::read(&set).expect("the set reads").takes;
    assert_eq!(takes.len(), 1);
    assert_eq!(takes[0].keys(), [Key::Crossfader]);
    assert!(takes[0].ranges[0].given_back);
}

use super::*;

mod cue_landing;
mod growing_parking;
mod jogged;
mod loop_resize;
mod reverse_switch;
mod scratch_switch;
mod streamed_play;
mod variable_grid;

const RATE: u32 = 1_000;

fn ramp_at(rate: u32, seconds: u32) -> Arc<Track> {
    let frames = (rate * seconds) as usize;
    let samples = (0..frames)
        .flat_map(|i| [i as f32 / frames as f32, 1.0])
        .collect();
    Arc::new(Track::from_stereo(rate, samples))
}

fn ramp(seconds: u32) -> Arc<Track> {
    ramp_at(RATE, seconds)
}

fn loaded() -> Deck {
    let mut deck = Deck::new(RATE);
    deck.handle(Command::Load(ramp(10)));
    deck
}

fn run(deck: &mut Deck, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    deck.process(&mut out);
    out
}

#[track_caller]
fn assert_near(a: f64, b: f64) {
    assert!((a - b).abs() < 0.02, "{a} != {b}");
}

#[test]
fn empty_deck_is_silent_and_ignores_transport() {
    let mut deck = Deck::new(RATE);
    deck.handle(Command::Play);
    assert!(run(&mut deck, 16).iter().all(|&s| s == 0.0));
    assert!(!deck.state().loaded && !deck.state().playing);
}

#[test]
fn play_advances_and_fades_in() {
    let mut deck = loaded();
    deck.handle(Command::Play);
    let out = run(&mut deck, 1_000);
    assert!(out[1] < 0.5, "first frame must be ramped, got {}", out[1]);
    assert!((out[2 * 999 + 1] - 1.0).abs() < 1e-6);
    assert_near(deck.state().position_s, 1.0);
}

#[test]
fn pause_fades_out_then_stops() {
    let mut deck = loaded();
    deck.handle(Command::Play);
    run(&mut deck, 500);
    deck.handle(Command::Pause);
    assert!(!deck.state().playing);
    let out = run(&mut deck, 100);
    assert!(out[1] > 0.0 && out[1] < 1.0, "fade-out expected");
    assert_eq!(out[2 * 99 + 1], 0.0);
    let stopped_at = deck.state().position_s;
    run(&mut deck, 100);
    assert!((deck.state().position_s - stopped_at).abs() < f64::EPSILON);
}

#[test]
fn resamples_to_output_rate() {
    let mut deck = Deck::new(2 * RATE);
    deck.handle(Command::Load(ramp(10)));
    deck.handle(Command::Play);
    run(&mut deck, 2_000);
    assert_near(deck.state().position_s, 1.0);
}

#[test]
fn interpolation_is_exact_on_lines() {
    let track = ramp(1);
    let [l, r] = interpolate(Layers::Tracks(std::slice::from_ref(&*track)), 0, 100.25);
    assert!((l - 100.25 / 1_000.0).abs() < 1e-6);
    assert!((r - 1.0).abs() < 1e-6);
}

#[test]
fn seek_while_stopped_is_immediate() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 3.0 });
    assert_near(deck.state().position_s, 3.0);
    deck.handle(Command::Seek { seconds: 99.0 });
    assert_near(deck.state().position_s, 10.0);
}

#[test]
fn seek_while_playing_jumps_after_fade_and_keeps_playing() {
    let mut deck = loaded();
    deck.handle(Command::Play);
    run(&mut deck, 100);
    deck.handle(Command::Seek { seconds: 5.0 });
    run(&mut deck, 100);
    assert!(deck.state().playing);
    assert!(deck.state().position_s > 5.0 && deck.state().position_s < 5.2);
}

#[test]
fn cue_while_paused_sets_point_and_previews_while_held() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::CueDown);
    assert_near(deck.state().cue_s, 2.0);
    assert!(deck.state().playing);
    run(&mut deck, 500);
    assert_near(deck.state().position_s, 2.5);
    deck.handle(Command::CueUp);
    run(&mut deck, 50);
    let s = deck.state();
    assert!(!s.playing);
    assert_near(s.position_s, 2.0);
}

#[test]
fn cue_while_playing_returns_to_cue_and_pauses() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::CueDown);
    deck.handle(Command::CueUp);
    run(&mut deck, 10);
    deck.handle(Command::Play);
    run(&mut deck, 2_000);
    deck.handle(Command::CueDown);
    run(&mut deck, 50);
    let s = deck.state();
    assert!(!s.playing);
    assert_near(s.position_s, 1.0);
    deck.handle(Command::CueUp);
    assert!(!deck.state().playing);
}

#[test]
fn play_during_cue_preview_keeps_playing_on_release() {
    let mut deck = loaded();
    deck.handle(Command::CueDown);
    run(&mut deck, 100);
    deck.handle(Command::Play);
    deck.handle(Command::CueUp);
    run(&mut deck, 100);
    assert!(deck.state().playing);
    assert_near(deck.state().position_s, 0.2);
}

#[test]
fn toggle_play_during_cue_preview_keeps_playing_on_release() {
    let mut deck = loaded();
    deck.handle(Command::CueDown);
    run(&mut deck, 100);
    deck.handle(Command::TogglePlay);
    run(&mut deck, 100);
    assert!(deck.state().playing);
    deck.handle(Command::CueUp);
    run(&mut deck, 100);
    assert!(deck.state().playing);
    assert_near(deck.state().position_s, 0.3);
}

#[test]
fn cup_jumps_to_cue_and_plays_on_release() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::CueDown);
    deck.handle(Command::CueUp);
    deck.handle(Command::Seek { seconds: 7.0 });
    deck.handle(Command::Play);
    run(&mut deck, 100);
    deck.handle(Command::CupDown);
    run(&mut deck, 50);
    assert!(!deck.state().playing);
    assert_near(deck.state().position_s, 4.0);
    deck.handle(Command::CupUp);
    run(&mut deck, 100);
    assert!(deck.state().playing);
    assert_near(deck.state().position_s, 4.1);
}

#[test]
fn stops_at_end_and_play_restarts_from_cue() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 9.9 });
    deck.handle(Command::Play);
    run(&mut deck, 200);
    let s = deck.state();
    assert!(!s.playing);
    assert_near(s.position_s, 10.0);
    deck.handle(Command::Play);
    run(&mut deck, 100);
    assert!(deck.state().playing);
    assert_near(deck.state().position_s, 0.1);
}

#[test]
fn load_returns_previous_track_and_resets() {
    let mut deck = loaded();
    deck.handle(Command::SetGrid(Some(Grid::new(120.0, 0.0))));
    deck.handle(Command::Hotcue(0));
    let generation = deck.state().generation;
    let old = deck.handle(Command::Load(ramp(1)));
    assert!(old.is_some());
    let s = deck.state();
    assert_eq!(s.generation, generation + 1);
    assert_near(s.duration_s, 1.0);
    assert_eq!((s.grid, s.hotcues[0]), (None, None));
    assert!(deck.handle(Command::Unload).is_some());
    assert!(!deck.state().loaded);
}

#[test]
fn tempo_scales_playback_speed() {
    let mut deck = loaded();
    deck.handle(Command::SetTempo(1.5));
    deck.handle(Command::Play);
    run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 1.5);
    deck.handle(Command::SetTempo(9.0));
    assert!((deck.state().tempo - MAX_TEMPO).abs() < f64::EPSILON);
}

#[test]
fn effective_bpm_follows_tempo() {
    let mut deck = loaded();
    deck.handle(Command::SetGrid(Some(Grid::new(128.0, 0.0))));
    deck.handle(Command::SetTempo(1.05));
    assert!((deck.state().effective_bpm().unwrap() - 134.4).abs() < 1e-9);
}

#[test]
fn keylock_keeps_position_in_step_with_tempo() {
    let rate = 44_100;
    let mut deck = Deck::new(rate);
    deck.handle(Command::Load(ramp_at(rate, 20)));
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::SetTempo(1.2));
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::Play);
    let out = run(&mut deck, rate as usize);
    let s = deck.state();
    assert!(s.keylock && s.playing);
    assert!((s.position_s - 3.2).abs() < 0.01, "{}", s.position_s);
    let tail = &out[out.len() - 2_000..];
    let level = tail.iter().skip(1).step_by(2).sum::<f32>() / 1_000.0;
    assert!((level - 1.0).abs() < 0.1, "level {level}");
}

#[test]
fn keylock_switches_off_outside_its_range() {
    let rate = 44_100;
    let mut deck = Deck::new(rate);
    deck.handle(Command::Load(ramp_at(rate, 20)));
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::Play);
    run(&mut deck, rate as usize / 2);
    deck.handle(Command::SetTempo(0.3));
    run(&mut deck, rate as usize / 2);
    deck.handle(Command::SetTempo(1.1));
    let out = run(&mut deck, rate as usize);
    let s = deck.state();
    assert!(
        (s.position_s - (0.5 + 0.15 + 1.1)).abs() < 0.02,
        "{}",
        s.position_s
    );
    let tail = &out[out.len() - 2_000..];
    let level = tail.iter().skip(1).step_by(2).sum::<f32>() / 1_000.0;
    assert!((level - 1.0).abs() < 0.1, "level {level}");
}

#[test]
fn key_adjust_is_clamped_and_kept_across_loads() {
    let mut deck = loaded();
    deck.handle(Command::SetKeyAdjust(3.0));
    assert!((deck.state().key_adjust - 3.0).abs() < f32::EPSILON);
    deck.handle(Command::SetKeyAdjust(20.0));
    assert!((deck.state().key_adjust - MAX_KEY_ADJUST).abs() < f32::EPSILON);
    deck.handle(Command::SetKeyAdjust(f32::NAN));
    deck.handle(Command::Load(ramp(5)));
    assert!((deck.state().key_adjust - MAX_KEY_ADJUST).abs() < f32::EPSILON);
}

#[test]
fn toggling_keylock_while_playing_fades_and_keeps_position() {
    let rate = 44_100;
    let mut deck = Deck::new(rate);
    deck.handle(Command::Load(ramp_at(rate, 20)));
    deck.handle(Command::Play);
    run(&mut deck, rate as usize);
    deck.handle(Command::SetKeylock(true));
    assert!(deck.state().keylock);
    run(&mut deck, rate as usize);
    assert!((deck.state().position_s - 2.0).abs() < 0.02);
}

fn with_grid(bpm: f64, anchor_s: f64) -> Deck {
    let mut deck = loaded();
    deck.handle(Command::SetGrid(Some(Grid::new(bpm, anchor_s))));
    deck
}

#[test]
fn snap_moves_cue_to_nearest_beat() {
    let mut deck = with_grid(120.0, 0.1);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 1.25 });
    deck.handle(Command::CueDown);
    assert_near(deck.state().cue_s, 1.1);
    deck.handle(Command::CueUp);
    run(&mut deck, 20);
    assert_near(deck.state().position_s, 1.1);
}

#[test]
fn quantized_hotcue_jump_keeps_phase() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::SetQuantize(true));
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::Hotcue(2));
    assert_eq!(deck.state().hotcues[2].map(|h| h.start_s), Some(4.0));
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::Play);
    run(&mut deck, 120);
    deck.handle(Command::Hotcue(2));
    run(&mut deck, 20);
    let pos = deck.state().position_s;
    let grid = deck.grid().unwrap();
    assert!(pos > 4.1 && pos < 4.2, "{pos}");
    assert!(
        (grid.offset_from_beat(pos) - 0.14).abs() < 0.02,
        "phase lost: {pos}"
    );
}

#[test]
fn hotcues_store_jump_and_delete() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 3.0 });
    deck.handle(Command::Hotcue(0));
    deck.handle(Command::Seek { seconds: 6.0 });
    deck.handle(Command::Hotcue(0));
    assert_near(deck.state().position_s, 3.0);
    assert_near(deck.state().cue_s, 3.0);
    deck.handle(Command::DeleteHotcue(0));
    assert_eq!(deck.state().hotcues[0], None);
    deck.handle(Command::Hotcue(99));
}

#[test]
fn manual_loop_repeats() {
    let mut deck = loaded();
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::LoopIn);
    deck.handle(Command::Seek { seconds: 1.5 });
    deck.handle(Command::LoopOut);
    deck.handle(Command::Play);
    run(&mut deck, 700);
    let s = deck.state();
    assert!(s.loop_active);
    assert!(
        s.position_s >= 1.0 && s.position_s < 1.5,
        "{}",
        s.position_s
    );
    assert_near(s.position_s, 1.2);
}

#[test]
fn a_snapped_out_point_behind_the_playhead_still_loops() {
    // 120 BPM: beats every 0.5 s. OUT at 2.1 s snaps back to 2.0 s,
    // behind the playhead; the loop must still play.
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::LoopIn);
    deck.handle(Command::Seek { seconds: 2.1 });
    deck.handle(Command::LoopOut);
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(1.0), Some(2.0)));
    assert!(
        s.position_s >= 1.0 && s.position_s < 2.0,
        "{}",
        s.position_s
    );
    deck.handle(Command::Play);
    run(&mut deck, 2000);
    let s = deck.state();
    assert!(s.loop_active);
    assert!(
        s.position_s >= 1.0 && s.position_s < 2.0,
        "{}",
        s.position_s
    );
}

#[test]
fn auto_loop_uses_beats_and_toggles() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 2.1 });
    deck.handle(Command::AutoLoop { beats: 2.0 });
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(2.0), Some(3.0)));
    deck.handle(Command::LoopScale(0.5));
    assert_eq!(deck.state().loop_end_s, Some(2.5));
    deck.handle(Command::AutoLoop { beats: 1.0 });
    assert!(!deck.state().loop_active, "same size toggles off");
    deck.handle(Command::Seek { seconds: 6.0 });
    deck.handle(Command::LoopToggle);
    assert!(deck.state().loop_active);
    assert_near(deck.state().position_s, 2.0);
}

#[test]
fn snapped_loops_start_on_the_nearest_beat() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 2.4 });
    deck.handle(Command::AutoLoop { beats: 2.0 });
    assert_eq!(deck.state().loop_start_s, Some(2.5));
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetQuantize(true));
    deck.handle(Command::Seek { seconds: 2.4 });
    deck.handle(Command::AutoLoop { beats: 2.0 });
    assert_near(deck.state().loop_start_s.unwrap(), 2.4);
}

#[test]
fn fast_loop_leaves_the_loop_then_sets_a_new_one_where_the_playhead_is() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::FastLoop { beats: 1.0 });
    assert_eq!(deck.state().loop_start_s, Some(2.0));
    deck.handle(Command::FastLoop { beats: 1.0 });
    assert!(!deck.state().loop_active, "inside the loop: leaves it");
    deck.handle(Command::Seek { seconds: 6.0 });
    deck.handle(Command::FastLoop { beats: 1.0 });
    let s = deck.state();
    assert!(s.loop_active);
    assert_eq!(s.loop_start_s, Some(6.0), "a new loop, not the old one");
    assert_near(s.position_s, 6.0);
}

#[test]
fn scratching_back_and_reverse_stay_inside_the_loop() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::AutoLoop { beats: 2.0 });
    deck.handle(Command::Play);
    run(&mut deck, 100);
    deck.handle(Command::ScratchStart);
    deck.handle(Command::ScratchMove(-3.0));
    run(&mut deck, 3_000);
    let pos = deck.state().position_s;
    assert!((2.0..3.0).contains(&pos), "backspin left the loop: {pos}");
    deck.handle(Command::ScratchMove(4.0));
    run(&mut deck, 3_000);
    let pos = deck.state().position_s;
    assert!(
        (2.0..3.0).contains(&pos),
        "forward spin left the loop: {pos}"
    );
    deck.handle(Command::ScratchEnd);
    deck.handle(Command::Reverse(true));
    run(&mut deck, 2_500);
    let pos = deck.state().position_s;
    assert!((2.0..3.0).contains(&pos), "reverse left the loop: {pos}");
}

#[test]
fn keylocked_loop_repeats() {
    let rate = 44_100;
    let mut deck = Deck::new(rate);
    deck.handle(Command::Load(ramp_at(rate, 20)));
    deck.handle(Command::SetGrid(Some(Grid::new(120.0, 0.0))));
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::AutoLoop { beats: 1.0 });
    deck.handle(Command::Play);
    run(&mut deck, 2 * rate as usize);
    let pos = deck.state().position_s;
    assert!((4.0..4.5).contains(&pos), "{pos}");
}

#[test]
fn beat_jump_moves_the_playhead_but_not_the_loop() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::BeatJump {
        beats: 4.0,
        stay_in_loop: false,
    });
    assert_near(deck.state().position_s, 4.0);
    deck.handle(Command::AutoLoop { beats: 1.0 });
    deck.handle(Command::BeatJump {
        beats: -2.0,
        stay_in_loop: false,
    });
    let s = deck.state();
    assert_near(s.position_s, 3.0);
    assert_eq!(s.loop_start_s, Some(4.0));
}

#[test]
fn beat_jumps_that_come_before_the_last_one_landed_add_up() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::Play);
    let mut out = vec![0.0; 2 * 500];
    deck.process(&mut out);
    let before = deck.state().position_s;
    for _ in 0..4 {
        deck.handle(Command::BeatJump {
            beats: 1.0,
            stay_in_loop: false,
        });
    }
    deck.process(&mut out);
    let played = 500.0 / f64::from(RATE);
    let moved = deck.state().position_s - before - played;
    assert!((moved - 2.0).abs() < 1e-6, "{moved} s of 4 beats");
}

#[test]
fn whole_beat_jumps_land_on_the_beat_of_a_grid_with_tempo_markers() {
    let mut deck = Deck::new(RATE);
    deck.handle(Command::Load(ramp(60)));
    // 120 BPM, then beats of 0.49 s from 10 s on (a marker 20 beats on).
    let grid = Grid::new(120.0, 0.0).with_markers(&[10.0, 19.8]);
    deck.handle(Command::SetGrid(Some(grid)));
    deck.handle(Command::Seek { seconds: 8.1 });
    let phase = |deck: &Deck| wrap_phase(deck.beat_position().unwrap());
    let before = phase(&deck);
    for beats in [4.0, 16.0, -1.0, 32.0, -8.0, 1.0] {
        deck.handle(Command::BeatJump {
            beats,
            stay_in_loop: false,
        });
        let gap = phase(&deck) - before;
        assert!(gap.abs() < 1e-9, "{beats} beats: off the beat by {gap}");
    }
}

#[test]
fn fine_beat_jump_stays_inside_the_active_loop() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 4.25 });
    deck.handle(Command::AutoLoop { beats: 1.0 });
    deck.handle(Command::Seek { seconds: 4.5 });
    deck.handle(Command::BeatJump {
        beats: 0.75,
        stay_in_loop: true,
    });
    assert_near(deck.state().position_s, 4.375);
}

#[test]
fn moving_the_loop_folds_the_playhead_into_it() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    deck.handle(Command::Seek { seconds: 4.25 });
    deck.handle(Command::MoveLoop {
        edge: LoopEdge::Both,
        beats: Some(1.0),
        steps: 1,
    });
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(4.5), Some(6.5)));
    assert_near(s.position_s, 6.25);
    deck.handle(Command::MoveLoop {
        edge: LoopEdge::Out,
        beats: None,
        steps: -1,
    });
    assert_eq!(deck.state().loop_end_s, Some(5.5));
    deck.handle(Command::MoveLoop {
        edge: LoopEdge::In,
        beats: Some(4.0),
        steps: 1,
    });
    assert_eq!(deck.state().loop_start_s, Some(4.5));
}

#[test]
fn shrinking_the_loop_folds_the_playhead_into_it() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    deck.handle(Command::Seek { seconds: 5.25 });
    deck.handle(Command::LoopScale(0.5));
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(4.0), Some(5.0)));
    assert_near(s.position_s, 4.25);
    deck.handle(Command::LoopScale(4.0));
    assert_near(deck.state().position_s, 4.25);
}

#[test]
fn resizing_an_active_loop_never_leaves_the_playhead_outside_it() {
    // The playhead was already outside the loop (a seek past its end), then
    // the loop is resized or moved: it comes into the new loop, at the
    // same place in the bar, instead of running away.
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 4.0 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    deck.handle(Command::Seek { seconds: 8.25 });
    deck.handle(Command::LoopScale(0.5));
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(4.0), Some(5.0)));
    assert_near(s.position_s, 4.25);
    // Before the loop, and moved by its edges.
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::LoopScale(2.0));
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(4.0), Some(6.0)));
    assert_near(s.position_s, 5.0);
    deck.handle(Command::Seek { seconds: 9.5 });
    deck.handle(Command::MoveLoop {
        edge: LoopEdge::Both,
        beats: Some(1.0),
        steps: 1,
    });
    let s = deck.state();
    let (start, end) = (s.loop_start_s.unwrap(), s.loop_end_s.unwrap());
    assert!(
        (start..=end).contains(&s.position_s),
        "{start} {end} {}",
        s.position_s
    );
    // An inactive loop leaves the playhead alone.
    deck.handle(Command::LoopToggle);
    deck.handle(Command::Seek { seconds: 10.0 });
    deck.handle(Command::LoopScale(0.5));
    assert_near(deck.state().position_s, 10.0);
}

#[test]
fn shift_beats_aligns_phase() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.shift_beats(0.25);
    assert_near(deck.state().position_s, 2.125);
    assert!((deck.beat_position().unwrap() - 4.25).abs() < 1e-6);
}

#[test]
fn restores_stored_cues() {
    let mut deck = loaded();
    let point = |start_s, kind, loop_s| {
        Some(HotcuePoint {
            start_s,
            kind,
            loop_s,
        })
    };
    let mut hotcues = [None; HOTCUES];
    hotcues[1] = point(3.0, CueKind::FadeIn, None);
    hotcues[4] = point(5.0, CueKind::Loop, Some(0.5));
    hotcues[5] = point(6.0, CueKind::Load, Some(0.5));
    deck.handle(Command::RestoreCues {
        cue_s: Some(2.0),
        hotcues,
    });
    let s = deck.state();
    assert_near(s.cue_s, 2.0);
    assert_near(s.position_s, 2.0);
    assert_eq!(s.hotcues[1], hotcues[1]);
    assert_eq!(s.hotcues[4], hotcues[4]);
    assert_eq!(s.hotcues[5], point(6.0, CueKind::Load, None));
    deck.handle(Command::Hotcue(5));
    assert!(!deck.state().loop_active);
    assert_near(deck.state().position_s, 6.0);
    deck.handle(Command::Hotcue(4));
    assert!(deck.state().loop_active);
}

#[test]
fn hotcues_can_be_replaced_and_cues_jumped_to() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::CueDown);
    deck.handle(Command::CueUp);
    let mut hotcues = [None; HOTCUES];
    hotcues[3] = Some(HotcuePoint {
        start_s: 4.0,
        kind: CueKind::Load,
        loop_s: None,
    });
    deck.handle(Command::SetHotcues(hotcues, 7));
    let s = deck.state();
    assert_eq!(s.hotcues, hotcues);
    assert_eq!(s.hotcue_sets, 7, "shows which set it took");
    assert_near(s.cue_s, 1.0);
    assert_near(s.position_s, 1.0);
    deck.handle(Command::JumpToCue(HotcuePoint {
        start_s: 2.0,
        kind: CueKind::Loop,
        loop_s: Some(1.0),
    }));
    let s = deck.state();
    assert_near(s.position_s, 2.0);
    assert_near(s.cue_s, 2.0);
    assert!(s.loop_active);
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(2.0), Some(3.0)));
}

#[test]
fn stored_hotcues_are_cues_or_loops() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::Hotcue(0));
    deck.handle(Command::AutoLoop { beats: 4.0 });
    deck.handle(Command::Hotcue(1));
    let s = deck.state();
    assert_eq!(
        s.hotcues[0].map(|h| (h.kind, h.loop_s)),
        Some((CueKind::Cue, None))
    );
    assert_eq!(
        s.hotcues[1].map(|h| (h.kind, h.loop_s)),
        Some((CueKind::Loop, Some(2.0)))
    );
}

#[test]
fn scratch_follows_the_platter_even_while_paused() {
    let mut deck = loaded();
    deck.handle(Command::ScratchStart);
    assert!(deck.state().scratching);
    deck.handle(Command::ScratchMove(0.5));
    let out = run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 0.5);
    assert!(out.iter().skip(1).step_by(2).any(|&r| r > 0.5), "audible");
    deck.handle(Command::ScratchMove(-0.3));
    run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 0.2);
    deck.handle(Command::ScratchEnd);
    assert!(!deck.state().scratching && !deck.state().playing);
}

#[test]
fn scratch_then_release_keeps_playing() {
    let mut deck = loaded();
    deck.handle(Command::Play);
    run(&mut deck, 1_000);
    deck.handle(Command::ScratchStart);
    run(&mut deck, 500);
    assert_near(deck.state().position_s, 1.0);
    deck.handle(Command::ScratchEnd);
    run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 2.0);
}

#[test]
fn nudge_moves_ahead_of_the_transport() {
    let mut deck = loaded();
    deck.handle(Command::Play);
    deck.handle(Command::Nudge(0.1));
    run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 1.1);
    let mut paused = loaded();
    paused.handle(Command::Nudge(0.1));
    run(&mut paused, 100);
    assert_near(paused.state().position_s, 0.0);
}

#[test]
fn a_spin_runs_the_track_on_fast() {
    let mut deck = loaded();
    deck.handle(Command::Play);
    deck.handle(Command::Nudge(3.0));
    run(&mut deck, 500);
    assert_near(deck.state().position_s, 3.5);
}

#[test]
fn nudge_and_scratch_work_with_keylock() {
    let mut deck = loaded();
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::Play);
    run(&mut deck, 500);
    deck.handle(Command::Nudge(0.1));
    run(&mut deck, 500);
    assert_near(deck.state().position_s, 1.1);
    deck.handle(Command::ScratchStart);
    deck.handle(Command::ScratchMove(-0.5));
    run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 0.6);
    deck.handle(Command::ScratchEnd);
    let out = run(&mut deck, 1_000);
    assert_near(deck.state().position_s, 1.6);
    assert!(out.iter().all(|s| s.is_finite()));
}

#[test]
fn a_backspin_with_keylock_sounds_as_without() {
    let rate = 44_100;
    let decks = [true, false].map(|keylock| {
        let mut deck = Deck::new(rate);
        deck.handle(Command::Load(ramp_at(rate, 20)));
        deck.handle(Command::SetKeylock(keylock));
        deck.handle(Command::Play);
        deck
    });
    let [mut locked, mut plain] = decks;
    for deck in [&mut locked, &mut plain] {
        run(deck, rate as usize);
        deck.handle(Command::Nudge(-2.0));
    }
    for _ in 0..10 {
        let a = run(&mut locked, 256);
        let b = run(&mut plain, 256);
        for (x, y) in a.iter().zip(&b).step_by(2) {
            assert!((x - y).abs() < 0.01, "{x} != {y}");
        }
    }
}

#[test]
fn scratch_goes_before_the_start_but_not_past_the_end_and_load_clears_it() {
    let mut deck = loaded();
    deck.handle(Command::ScratchStart);
    deck.handle(Command::ScratchMove(-5.0));
    run(&mut deck, 1_000);
    assert_near(deck.state().position_s, -5.0);
    let mut out = vec![0.0f32; 2 * 64];
    deck.process(&mut out);
    assert!(out.iter().all(|v| v.abs() < 1e-6));
    deck.handle(Command::ScratchMove(55.0));
    run(&mut deck, 2_000);
    assert_near(deck.state().position_s, 10.0);
    deck.handle(Command::Load(ramp(10)));
    assert!(!deck.state().scratching);
}

fn playing_at(at_s: f64) -> Deck {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: at_s });
    deck.handle(Command::Play);
    run(&mut deck, 100);
    deck
}

#[test]
fn slip_loop_exit_continues_where_the_track_would_be() {
    for slip in [false, true] {
        let mut deck = playing_at(2.0);
        deck.handle(Command::SetSlip(slip));
        let start = deck.state().position_s;
        deck.handle(Command::AutoLoop { beats: 1.0 });
        assert_eq!(deck.state().slip_position_s.is_some(), slip);
        run(&mut deck, 2_000);
        deck.handle(Command::LoopToggle);
        run(&mut deck, 100);
        let s = deck.state();
        assert_eq!(s.slip_position_s, None);
        if slip {
            assert_near(s.position_s, start + 2.1);
        } else {
            assert!(s.position_s < 3.0, "stays where the loop left it");
        }
    }
}

#[test]
fn reverse_plays_backwards_then_continues_like_censor() {
    let mut deck = playing_at(5.0);
    let start = deck.state().position_s;
    deck.handle(Command::Reverse(true));
    run(&mut deck, 1_000);
    let s = deck.state();
    assert!(s.reverse);
    assert_near(s.position_s, start - 1.0);
    assert_near(s.slip_position_s.unwrap(), start + 1.0);
    deck.handle(Command::Reverse(false));
    run(&mut deck, 100);
    let s = deck.state();
    assert!(!s.reverse && s.playing);
    assert_near(s.position_s, start + 1.1);
}

#[test]
fn reverse_needs_a_playing_deck() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: 3.0 });
    deck.handle(Command::Reverse(true));
    assert!(!deck.state().reverse);
    run(&mut deck, 500);
    assert_near(deck.state().position_s, 3.0);
}

fn gridded() -> Deck {
    let mut deck = loaded();
    deck.handle(Command::SetGrid(Some(Grid::new(120.0, 0.0))));
    deck
}

fn slice(deck: &mut Deck, slice: usize, pressed: bool) {
    deck.handle(Command::FreezeSlice { slice, pressed });
}

#[test]
fn freeze_starts_at_the_nearest_beat_and_slices_by_size() {
    let mut deck = gridded();
    deck.handle(Command::Seek { seconds: 2.2 });
    deck.handle(Command::SetFreeze {
        on: true,
        loop_beats: 4.0,
    });
    let view = deck.state().freeze.unwrap();
    assert_near(view.bounds_s[0], 2.0);
    assert_near(view.bounds_s[1], 2.5);
    assert_near(view.bounds_s[SLICES], 6.0);
    assert_eq!(view.current, Some(0));
}

#[test]
fn a_slice_jumps_there_and_plays_on_from_there() {
    let mut deck = gridded();
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::Play);
    deck.handle(Command::SetFreeze {
        on: true,
        loop_beats: 4.0,
    });
    run(&mut deck, 100);
    slice(&mut deck, 4, true);
    run(&mut deck, 100);
    assert_near(deck.state().position_s, 4.1);
    run(&mut deck, 400);
    slice(&mut deck, 4, false);
    run(&mut deck, 10);
    assert_near(deck.state().position_s, 4.51);
}

#[test]
fn slices_need_freeze_mode() {
    let mut deck = gridded();
    slice(&mut deck, 3, true);
    assert_eq!(deck.state().position_s, 0.0);
    assert!(deck.state().freeze.is_none());
}

#[test]
fn with_a_loop_slices_loop_and_release_restores_it() {
    let mut deck = gridded();
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    deck.handle(Command::SetFreeze {
        on: true,
        loop_beats: 4.0,
    });
    slice(&mut deck, 2, true);
    slice(&mut deck, 3, true);
    let s = deck.state();
    assert_near(s.loop_start_s.unwrap(), 1.5);
    assert_near(s.loop_end_s.unwrap(), 2.0);
    slice(&mut deck, 2, false);
    slice(&mut deck, 3, false);
    let s = deck.state();
    assert_near(s.loop_start_s.unwrap(), 1.0);
    assert_near(s.loop_end_s.unwrap(), 3.0);
}

#[test]
fn a_beatjump_out_of_the_region_ends_freeze() {
    let mut deck = gridded();
    deck.handle(Command::SetFreeze {
        on: true,
        loop_beats: 4.0,
    });
    deck.handle(Command::BeatJump {
        beats: 8.0,
        stay_in_loop: false,
    });
    assert!(deck.state().freeze.is_some(), "inside region + 2 beats");
    deck.handle(Command::BeatJump {
        beats: 8.0,
        stay_in_loop: false,
    });
    assert!(deck.state().freeze.is_none());
}

#[test]
fn play_resumes_where_it_stopped() {
    let mut deck = loaded();
    deck.handle(Command::SetSlip(true));
    deck.handle(Command::Play);
    run(&mut deck, 1_000);
    deck.handle(Command::Pause);
    run(&mut deck, 2_000);
    deck.handle(Command::Play);
    run(&mut deck, 10);
    assert_near(deck.state().position_s, 1.01);
}

fn stem_tracks() -> [Track; STEMS] {
    std::array::from_fn(|k| {
        let frames = (RATE * 10) as usize;
        let samples = (0..frames)
            .flat_map(|i| {
                let x = (i as f32 * (k + 1) as f32 / frames as f32).fract();
                [x, 0.25 * (k + 1) as f32]
            })
            .collect();
        Track::from_stereo(RATE, samples)
    })
}

#[test]
fn every_stem_plays_exactly_like_its_own_deck() {
    let tracks = stem_tracks();
    let mut stem_deck = Deck::with_stems(RATE);
    stem_deck.handle(Command::LoadStems(Arc::new(Stems(tracks.clone()))));
    let mut decks: Vec<Deck> = tracks
        .iter()
        .map(|t| {
            let mut d = Deck::new(RATE);
            d.handle(Command::Load(Arc::new(t.clone())));
            d
        })
        .collect();
    let script = [
        Command::Play,
        Command::SetTempo(1.3),
        Command::AutoLoop { beats: 2.0 },
        Command::SetKeylock(true),
        Command::LoopToggle,
        Command::ScratchStart,
        Command::ScratchMove(0.3),
        Command::ScratchEnd,
        Command::Reverse(true),
        Command::Reverse(false),
        Command::Seek { seconds: 4.0 },
    ];
    for command in script {
        stem_deck.handle(command.clone());
        for d in &mut decks {
            d.handle(command.clone());
        }
        let mut layers = vec![vec![0.0; 2 * 300]; STEMS];
        let played = {
            let mut outs: Vec<&mut [f32]> = layers.iter_mut().map(Vec::as_mut_slice).collect();
            stem_deck.process_layers(&mut outs)
        };
        assert_eq!(played, STEMS);
        for (k, d) in decks.iter_mut().enumerate() {
            assert_eq!(run(d, 300), layers[k], "stem {k}");
        }
        assert_eq!(stem_deck.state().position_s, decks[0].state().position_s);
    }
}

#[test]
fn a_stem_deck_mixes_its_stems_and_plain_decks_refuse_them() {
    let tracks = stem_tracks();
    let stems = Arc::new(Stems(tracks));
    let mut plain = Deck::new(RATE);
    assert!(matches!(
        plain.handle(Command::LoadStems(Arc::clone(&stems))),
        Some(Material::Stems(_))
    ));
    assert!(!plain.state().loaded, "no room for stems");

    let mut a = Deck::with_stems(RATE);
    let mut b = Deck::with_stems(RATE);
    for d in [&mut a, &mut b] {
        d.handle(Command::LoadStems(Arc::clone(&stems)));
        d.handle(Command::Play);
    }
    let mixed = run(&mut a, 500);
    let mut layers = vec![vec![0.0; 1_000]; STEMS];
    let mut outs: Vec<&mut [f32]> = layers.iter_mut().map(Vec::as_mut_slice).collect();
    b.process_layers(&mut outs);
    for (i, &m) in mixed.iter().enumerate() {
        let sum: f32 = layers.iter().map(|l| l[i]).sum();
        assert!((m - sum).abs() < 1e-6, "{i}: {m} vs {sum}");
    }
    assert!((a.state().duration_s - 10.0).abs() < 1e-9);
}

#[test]
fn a_plain_track_on_a_stem_deck_fills_the_first_layer_only() {
    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::Load(ramp(10)));
    deck.handle(Command::Play);
    let mut layers = vec![vec![1.0; 200]; STEMS];
    let mut outs: Vec<&mut [f32]> = layers.iter_mut().map(Vec::as_mut_slice).collect();
    assert_eq!(deck.process_layers(&mut outs), 1);
    assert!(layers[0].iter().any(|&s| s != 0.0));
    assert!(layers[1..].iter().all(|l| l.iter().all(|&s| s == 0.0)));
}

#[test]
fn seeking_and_jumping_back_go_before_the_start() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::Seek { seconds: -2.0 });
    assert_near(deck.state().position_s, -2.0);
    deck.handle(Command::Seek { seconds: 0.5 });
    deck.handle(Command::BeatJump {
        beats: -4.0,
        stay_in_loop: false,
    });
    assert_near(deck.state().position_s, -1.5);
    deck.handle(Command::Play);
    run(&mut deck, 2_000);
    assert!(deck.state().position_s > 0.0);
}

fn sine_deck(rate: u32, engine: KeylockEngine) -> Deck {
    let frames = rate as usize * 20;
    let samples = (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
            [v, v]
        })
        .collect();
    let mut deck = Deck::new(rate);
    deck.handle(Command::Load(Arc::new(Track::from_stereo(rate, samples))));
    deck.set_keylock_engine(keylock(&deck, engine));
    deck
}

/// `engine` for `deck`, its Fine engines built here.
pub(crate) fn keylock(deck: &Deck, engine: KeylockEngine) -> Keylock {
    match engine {
        KeylockEngine::Light => Keylock::Light,
        KeylockEngine::Fine => Keylock::Fine(deck.fine_keylock()),
    }
}

/// The longest run of frames (in windows of 100) that stays under 0.25.
fn longest_quiet(out: &[f32]) -> usize {
    let left: Vec<f32> = out.chunks(2).map(|c| c[0]).collect();
    left.windows(100)
        .map(|w| w.iter().fold(0.0f32, |a, b| a.max(b.abs())))
        .fold((0, 0), |(run, longest), peak| {
            let run = if peak < 0.25 { run + 1 } else { 0 };
            (run, longest.max(run))
        })
        .1
}

#[test]
fn a_keylocked_jump_while_playing_has_no_gap() {
    let rate = 44_100;
    for engine in [KeylockEngine::Light, KeylockEngine::Fine] {
        let mut deck = sine_deck(rate, engine);
        deck.handle(Command::SetTempo(1.05));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::Play);
        run(&mut deck, rate as usize);
        deck.handle(Command::Seek {
            seconds: deck.state().position_s + 0.5,
        });
        let quiet = longest_quiet(&run(&mut deck, rate as usize / 4));
        assert!(
            quiet < rate as usize / 100,
            "{engine:?}: {quiet} quiet frames"
        );
    }
}

#[test]
fn switching_keylock_engine_while_playing_fades_and_keeps_position() {
    let rate = 44_100;
    let mut deck = sine_deck(rate, KeylockEngine::Light);
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::Seek { seconds: 1.0 });
    deck.handle(Command::Play);
    run(&mut deck, rate as usize / 2);
    deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
    let out = run(&mut deck, rate as usize / 2);
    let left: Vec<f32> = out.chunks(2).map(|c| c[0]).collect();
    // A 440 Hz sine at 0.5 moves at most 0.031 a frame: a hard switch would click.
    let steepest = left
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(steepest < 0.05, "a step of {steepest}");
    assert!(longest_quiet(&out) < rate as usize / 100);
    deck.set_keylock_engine(Keylock::Light);
    run(&mut deck, rate as usize / 2);
    assert!((deck.state().position_s - 2.5).abs() < 0.01);
}

#[test]
fn a_keylock_engine_picked_while_stopped_plays_at_once() {
    let rate = 44_100;
    let mut deck = sine_deck(rate, KeylockEngine::Light);
    deck.handle(Command::SetKeylock(true));
    deck.handle(Command::SetTempo(0.9));
    deck.set_keylock_engine(keylock(&deck, KeylockEngine::Fine));
    deck.handle(Command::Play);
    let out = run(&mut deck, rate as usize / 2);
    // Only the declick fade-in is quiet.
    assert!(longest_quiet(&out) < rate as usize / 100);
    assert!((deck.state().position_s - 0.45).abs() < 0.01);
}

#[test]
fn snapped_short_loops_hold_the_playhead() {
    for beats in [0.5, 0.25, 0.125, 1.0 / 16.0, 1.0 / 32.0] {
        let mut deck = with_grid(120.0, 0.0);
        deck.handle(Command::SetSnap(true));
        deck.handle(Command::Seek { seconds: 2.15 });
        deck.handle(Command::AutoLoop { beats });
        let s = deck.state();
        let (start, end) = (s.loop_start_s.unwrap(), s.loop_end_s.unwrap());
        assert_near(end - start, beats * 0.5);
        deck.handle(Command::Play);
        run(&mut deck, 1_000);
        let pos = deck.state().position_s;
        assert!(
            (start..=end).contains(&pos),
            "{beats}: {pos} left {start}..{end}"
        );
    }
}

#[test]
fn keylocked_short_loops_play_only_the_loop() {
    let rate = 44_100;
    for beats in [0.5, 0.25, 1.0 / 16.0] {
        let mut deck = Deck::new(rate);
        deck.handle(Command::Load(ramp_at(rate, 20)));
        deck.handle(Command::SetGrid(Some(Grid::new(120.0, 0.0))));
        deck.handle(Command::SetKeylock(true));
        deck.handle(Command::Seek { seconds: 4.0 });
        deck.handle(Command::Play);
        run(&mut deck, rate as usize / 10);
        deck.handle(Command::AutoLoop { beats });
        let s = deck.state();
        let (start, end) = (s.loop_start_s.unwrap(), s.loop_end_s.unwrap());
        let out = run(&mut deck, 2 * rate as usize);
        let heard = out[rate as usize * 2..]
            .iter()
            .step_by(2)
            .map(|&l| f64::from(l) * 20.0);
        let (lo, hi) = heard.fold((f64::MAX, f64::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
        assert!(
            lo > start - 0.05 && hi < end + 0.05,
            "{beats}: heard {lo}..{hi}, loop {start}..{end}"
        );
    }
}

#[test]
fn new_size_on_an_active_loop_keeps_its_start() {
    let mut deck = with_grid(120.0, 0.0);
    deck.handle(Command::SetSnap(true));
    deck.handle(Command::Seek { seconds: 2.0 });
    deck.handle(Command::AutoLoop { beats: 8.0 });
    deck.handle(Command::Seek { seconds: 4.6 });
    deck.handle(Command::AutoLoop { beats: 4.0 });
    let s = deck.state();
    assert_eq!((s.loop_start_s, s.loop_end_s), (Some(2.0), Some(4.0)));
    assert!(s.loop_active);
    assert_near(s.position_s, 2.6);
    deck.handle(Command::AutoLoop { beats: 8.0 });
    assert_eq!(deck.state().loop_end_s, Some(6.0));
}

#[test]
fn halving_a_tiny_loop_never_lets_go() {
    let rate = 44_100;
    let beat = 60.0 / 128.0;
    for keylock in [false, true] {
        for via_scale in [false, true] {
            for wait in (0..20).map(|i| 200 + i * 73) {
                let mut deck = Deck::new(rate);
                deck.handle(Command::Load(ramp_at(rate, 20)));
                deck.handle(Command::SetGrid(Some(Grid::new(128.0, 0.0))));
                deck.handle(Command::SetSnap(true));
                deck.handle(Command::SetKeylock(keylock));
                deck.handle(Command::Seek { seconds: 4.0 });
                deck.handle(Command::Play);
                run(&mut deck, 2_000);
                deck.handle(Command::AutoLoop { beats: 1.0 / 8.0 });
                run(&mut deck, wait);
                deck.handle(if via_scale {
                    Command::LoopScale(0.5)
                } else {
                    Command::AutoLoop { beats: 1.0 / 16.0 }
                });
                run(&mut deck, wait % 150);
                deck.handle(if via_scale {
                    Command::LoopScale(0.5)
                } else {
                    Command::AutoLoop { beats: 1.0 / 32.0 }
                });
                run(&mut deck, rate as usize / 4);
                let s = deck.state();
                let (start, end) = (s.loop_start_s.unwrap(), s.loop_end_s.unwrap());
                assert!(s.loop_active);
                assert!((end - start - beat / 32.0).abs() < 1e-6);
                assert!(
                    (start..=end).contains(&s.position_s),
                    "keylock {keylock}, scale {via_scale}, wait {wait}: {} left {start}..{end}",
                    s.position_s
                );
            }
        }
    }
}

/// A mix of `blocks` growing blocks whose right channel is 2, and stems
/// whose right channels are 0.1, 0.2, 0.3 and 0.4.
fn growing_mix(blocks: usize) -> Arc<GrowingStems> {
    let frames = blocks * growing::BLOCK;
    let samples = (0..frames).flat_map(|_| [0.5, 2.0]).collect();
    Arc::new(GrowingStems::new(Arc::new(Track::from_stereo(
        RATE, samples,
    ))))
}

fn fill(g: &GrowingStems, b: usize) {
    let len = g.block_frames(b).len();
    let block = StemBlock::new(std::array::from_fn(|s| {
        (0..len)
            .flat_map(|_| [0.0, 0.1 * (s + 1) as f32])
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }));
    assert!(g.publish(b, Arc::new(block)));
}

fn growing_deck(g: &Arc<GrowingStems>) -> Deck {
    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::Load(Arc::clone(g.mix_arc())));
    assert!(
        deck.handle(Command::Grow(Arc::clone(g))).is_some(),
        "the old track"
    );
    deck
}

/// Right channels of the four stem slots and the mix slot, `frames` long.
fn layer_run(deck: &mut Deck, frames: usize) -> Vec<Vec<f32>> {
    let mut layers = vec![vec![0.0; 2 * frames]; STEMS + 1];
    let mut outs: Vec<&mut [f32]> = layers.iter_mut().map(Vec::as_mut_slice).collect();
    deck.process_layers(&mut outs);
    layers
        .iter()
        .map(|l| l.iter().skip(1).step_by(2).copied().collect())
        .collect()
}

#[test]
fn growing_starts_only_on_the_track_it_was_made_from() {
    let g = growing_mix(2);
    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::Load(ramp(10)));
    assert!(matches!(
        deck.handle(Command::Grow(Arc::clone(&g))),
        Some(Material::Growing(_))
    ));
    assert!(!deck.is_growing());
    let mut small = Deck::new(RATE);
    small.handle(Command::Load(Arc::clone(g.mix_arc())));
    assert!(small.handle(Command::Grow(Arc::clone(&g))).is_some());
    assert!(!small.is_growing(), "no room for the mix and four stems");

    let mut deck = Deck::with_stems(RATE);
    deck.handle(Command::Load(Arc::clone(g.mix_arc())));
    deck.handle(Command::Play);
    run(&mut deck, 500);
    let before = deck.state();
    assert!(matches!(
        deck.handle(Command::Grow(Arc::clone(&g))),
        Some(Material::Track(_))
    ));
    let after = deck.state();
    assert!(deck.is_growing() && deck.has_stems() && after.stems);
    assert_eq!(after.position_s, before.position_s, "keeps playing");
    assert_eq!(after.generation, before.generation);
    assert!(after.playing);
}

#[test]
fn the_mix_plays_until_the_stems_are_ready() {
    let g = growing_mix(3);
    let mut deck = growing_deck(&g);
    deck.handle(Command::Play);
    let out = layer_run(&mut deck, 2_000);
    assert!(out[..STEMS].iter().all(|l| l.iter().all(|&s| s == 0.0)));
    assert!((out[STEMS][1_999] - 2.0).abs() < 1e-6, "the mix plays");
    let plain = run(&mut growing_deck(&g), 10);
    assert!(plain.iter().all(|&s| s == 0.0), "stopped");
}

#[test]
fn ready_stems_take_over_from_the_mix_with_a_short_fade() {
    let g = growing_mix(3);
    let mut deck = growing_deck(&g);
    deck.handle(Command::Play);
    layer_run(&mut deck, 1_000);
    fill(&g, 0);
    let out = layer_run(&mut deck, 1_000);
    let last = 999;
    for s in 0..STEMS {
        let want = 0.1 * (s + 1) as f32;
        assert!(
            (out[s][last] - want).abs() < 1e-6,
            "stem {s}: {}",
            out[s][last]
        );
    }
    assert!(out[STEMS][last].abs() < 1e-6, "the mix is gone");
    // The mix fades out no faster than the declick ramp.
    let step = 1.0 / (DECLICK_S * f64::from(RATE)) as f32;
    let mix = &out[STEMS];
    assert!(mix.windows(2).all(|w| (w[0] - w[1]) / 2.0 <= step + 1e-6));
    let mut whole = growing_deck(&g);
    whole.handle(Command::Play);
    let summed = run(&mut whole, 1_000);
    let total = 0.1 + 0.2 + 0.3 + 0.4;
    assert!(
        (summed[2 * 999 + 1] - total).abs() < 1e-5,
        "{}",
        summed[2 * 999 + 1]
    );
}

#[test]
fn the_mix_returns_before_the_stems_run_out() {
    let g = growing_mix(3);
    fill(&g, 0);
    let mut deck = growing_deck(&g);
    let lead = 10_000;
    deck.handle(Command::Seek {
        seconds: (growing::BLOCK - lead) as f64 / f64::from(RATE),
    });
    deck.handle(Command::Play);
    let out = layer_run(&mut deck, lead + 5_000);
    assert!(
        out[STEMS][lead / 2].abs() < 1e-6,
        "stems play well before the edge"
    );
    assert!(
        (out[STEMS][lead] - 2.0).abs() < 1e-6,
        "only the mix at the edge"
    );
    // Never a gap: stems (1 in all) and mix (2) cross-fade, nothing drops.
    for i in 10..lead + 5_000 {
        let heard: f32 = out.iter().map(|l| l[i]).sum();
        assert!(heard > 0.999, "frame {i}: {heard}");
    }
}

#[test]
fn a_jump_into_a_part_not_separated_plays_the_mix_at_once() {
    let g = growing_mix(3);
    fill(&g, 0);
    let mut deck = growing_deck(&g);
    deck.handle(Command::Play);
    layer_run(&mut deck, 1_000);
    let ready = layer_run(&mut deck, 100);
    assert!(ready[STEMS][99].abs() < 1e-6, "stems at the start");
    deck.handle(Command::Seek {
        seconds: 2.5 * growing::BLOCK as f64 / f64::from(RATE),
    });
    let out = layer_run(&mut deck, 1_000);
    assert!((out[STEMS][999] - 2.0).abs() < 1e-6);
    assert!(out[..STEMS].iter().all(|l| l[999] == 0.0));
}

#[test]
fn a_jump_between_stems_and_the_mix_cross_fades_without_a_gap() {
    let g = growing_mix(3);
    fill(&g, 0);
    let mut deck = growing_deck(&g);
    deck.handle(Command::Play);
    layer_run(&mut deck, 1_000);
    // Into the part not separated, and back.
    for blocks in [2.5, 0.5] {
        deck.handle(Command::Seek {
            seconds: blocks * growing::BLOCK as f64 / f64::from(RATE),
        });
        let out = layer_run(&mut deck, 1_000);
        for i in 0..1_000 {
            let heard: f32 = out.iter().map(|l| l[i]).sum();
            assert!(heard > 0.999, "{blocks} blocks, frame {i}: {heard}");
        }
    }
}

/// `track` as a decoding track with blocks `ready` there.
fn partial(track: &Track, ready: impl Fn(usize) -> bool) -> Arc<GrowingTrack> {
    let p = GrowingTrack::new(track.sample_rate(), track.frames(), 1);
    for b in (0..p.blocks()).filter(|&b| ready(b)) {
        let frames = p.block_frames(b);
        let block = track.samples()[2 * frames.start..2 * frames.end].into();
        assert!(p.publish(b, vec![block].into()));
    }
    Arc::new(p)
}

#[test]
fn a_decoded_partial_track_plays_exactly_like_the_track() {
    let track = ramp(200);
    let mut whole = Deck::new(RATE);
    whole.handle(Command::Load(Arc::clone(&track)));
    let mut growing = Deck::new(RATE);
    let p = partial(&track, |_| true);
    growing.handle(Command::LoadPartial(Arc::clone(&p)));
    let script = [
        Command::Play,
        Command::SetTempo(1.3),
        Command::SetKeylock(true),
        Command::Seek { seconds: 150.0 },
        Command::Reverse(true),
        Command::Reverse(false),
    ];
    for command in script {
        whole.handle(command.clone());
        growing.handle(command);
        assert_eq!(run(&mut growing, 300), run(&mut whole, 300));
    }
    let wrong = growing.handle(Command::Complete {
        id: p.id() + 1,
        material: Material::Track(Arc::clone(&track)),
    });
    assert!(matches!(wrong, Some(Material::Track(_))), "not this track");
    let before = growing.state();
    let old = growing.handle(Command::Complete {
        id: p.id(),
        material: Material::Track(Arc::clone(&track)),
    });
    assert!(matches!(old, Some(Material::Partial(_))));
    let after = growing.state();
    assert_eq!(
        (after.position_s, after.playing, after.generation),
        (before.position_s, before.playing, before.generation)
    );
    assert_eq!(run(&mut growing, 300), run(&mut whole, 300));
}

#[test]
fn a_partial_track_holds_where_it_is_not_decoded_yet() {
    let track = ramp(200);
    let p = partial(&track, |b| b == 0);
    let mut deck = Deck::new(RATE);
    deck.handle(Command::LoadPartial(Arc::clone(&p)));
    assert!(deck.state().loaded && !deck.state().stems);
    assert_near(deck.state().duration_s, 200.0);
    deck.handle(Command::Play);
    assert!(
        run(&mut deck, 1_000).iter().any(|&s| s != 0.0),
        "block 0 plays"
    );
    assert_near(deck.state().position_s, 1.0);
    deck.handle(Command::Seek { seconds: 140.0 });
    run(&mut deck, 200); // fades out where it was, then jumps
    let held = deck.state().position_s;
    assert!((140.0..140.1).contains(&held), "{held}");
    for _ in 0..3 {
        assert!(run(&mut deck, 500).iter().all(|&s| s == 0.0), "silent");
        assert_eq!(deck.state().position_s, held, "waits");
    }
    let frames = p.block_frames(2);
    assert!(p.publish(
        2,
        vec![track.samples()[2 * frames.start..2 * frames.end].into()].into()
    ));
    let out = run(&mut deck, 1_000);
    assert!(out[1].abs() < 0.5, "fades back in");
    assert!((out[2 * 999 + 1] - 1.0).abs() < 1e-6);
    assert_near(deck.state().position_s, held + 1.0);
}

#[test]
fn ungrow_goes_back_to_the_plain_mix_unless_the_deck_plays() {
    let g = growing_mix(2);
    let mut deck = growing_deck(&g);
    deck.handle(Command::Play);
    assert!(deck.handle(Command::Ungrow).is_none() && deck.is_growing());
    deck.handle(Command::Pause);
    run(&mut deck, 10);
    let old = deck.handle(Command::Ungrow);
    assert!(matches!(old, Some(Material::Growing(_))));
    assert!(!deck.is_growing() && !deck.has_stems());
    assert!(deck.handle(Command::Ungrow).is_none(), "nothing to let go");
    assert!(deck.handle(Command::Grow(Arc::clone(&g))).is_some());
    assert!(deck.is_growing(), "it can grow again");
}

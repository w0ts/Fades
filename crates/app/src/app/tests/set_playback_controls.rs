//! While a set plays, the FX units and the deck panel's own controls show
//! the set's values as they are replayed; when it ends, the User's FX are
//! back.

use fades_control::{Action, Trigger};
use fades_engine::Command;

use super::Harness;
use super::set_playback::{difference_but_the_limiter_offset, play_with, tick, ticks, tone};
use crate::App;
use crate::features::Feature;
use crate::set_file;

/// A move of the User's through `send`, as the interface makes it.
fn gesture(h: &mut Harness, send: impl FnOnce(&mut App, &mut Vec<Command>)) {
    h.app.gestures.begin(h.app.outbox.len());
    let mut out = Vec::new();
    send(&mut h.app, &mut out);
    h.app.outbox.extend(out);
    h.app.gestures.end(h.app.outbox.len());
    h.app.flush();
}

fn fx(h: &mut Harness, action: Action, trigger: Trigger) {
    gesture(h, |app, out| {
        app.fx.apply(action, trigger, out);
    });
}

/// What the FX row and deck A's own controls show.
type Shown = (Vec<crate::fx_view::UnitStatus>, f32, f64);

fn shown(app: &App) -> Shown {
    (
        app.fx.status().to_vec(),
        app.decks[0].tempo_fader_position(),
        app.decks[0].loop_beats(),
    )
}

/// Records a set with FX, tempo fader and loop size moves; returns it,
/// what it sounded like, and what the controls showed at its end.
fn record(h: &mut Harness) -> (std::path::PathBuf, Vec<f32>, Shown) {
    let file = tone(h, "A", 0.023);
    let id = h.app.browser.add_files(&[file])[0];
    h.app.toggle_set_recording();
    let mut heard = Vec::new();
    while h.app.set.recording.is_none() {
        tick(h, &mut heard);
    }
    h.app.load_from_library(0, id);
    while !h.app.engine_state().decks[0].loaded {
        tick(h, &mut heard);
    }
    ticks(h, &mut heard, 4);
    h.press(Action::PlayPause { deck: 0 });
    ticks(h, &mut heard, 10);
    fx(h, Action::FxOn { unit: 0 }, Trigger::Set(1.0));
    fx(h, Action::FxDryWet { unit: 0 }, Trigger::Set(0.35));
    fx(h, Action::FxKnob { unit: 0, knob: 1 }, Trigger::Set(0.8));
    fx(
        h,
        Action::FxButton { unit: 0, button: 2 },
        Trigger::Set(1.0),
    );
    ticks(h, &mut heard, 10);
    gesture(h, |app, out| {
        app.decks[0].apply_relative_tempo(30.0, out);
    });
    h.press(Action::LoopSize {
        deck: 0,
        beats: 2.0,
    });
    ticks(h, &mut heard, 20);
    let at_end = shown(&h.app);
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    (sets[0].clone(), heard, at_end)
}

#[test]
fn the_fx_and_the_decks_own_controls_show_the_sets_values() {
    let mut h = Harness::new("set-play-controls");
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (set, heard, recorded) = record(&mut h);
    assert!(recorded.1.abs() > 0.1, "the tempo fader moved");
    // The User moves on after the set: other FX, tempo and loop size.
    fx(&mut h, Action::FxDryWet { unit: 0 }, Trigger::Set(0.9));
    fx(&mut h, Action::FxOn { unit: 0 }, Trigger::Set(0.0));
    gesture(&mut h, |app, out| {
        app.decks[0].apply_relative_tempo(-50.0, out);
    });
    h.app.decks[0].set_loop_beats(8.0);
    let users = h.app.fx.status();
    let mut last = None;
    let played = play_with(&mut h, &set, heard.len(), |h| {
        last = Some(shown(&h.app));
    });
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "reflecting sends nothing: the first frame that differs"
    );
    let last = last.expect("the set played");
    assert_eq!(last.0, recorded.0, "the FX units show the set's");
    assert!(
        (last.1 - recorded.1).abs() < 1e-4,
        "the tempo fader shows the set's: {} against {}",
        last.1,
        recorded.1
    );
    assert!((last.2 - recorded.2).abs() < 1e-9, "the loop size");
    h.until("the playback ends", |app| !app.set_playing());
    assert_eq!(h.app.fx.status(), users, "the User's FX are back");
}

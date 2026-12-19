//! The audio device is let go of when nothing needs it, and taken again for
//! what will sound (`app::audio_rest`). The clock and the engine are fakes
//! (`Idle::advance`, `Engine::offline`, `Engine::offline_resting`): no
//! device is opened.

use std::time::Duration;

use eframe::egui;
use fades_engine::{Command, DeckCommand, Engine, SyncCommand};

use super::Harness;
use crate::App;
use crate::audio_rest::REST_AFTER;
use crate::idle_sleep::IDLE_AFTER;
use crate::power_source;
use crate::sync_host::overall::Reading;

fn resting(app: &App) -> bool {
    app.engine.as_ref().is_ok_and(Engine::resting)
}

/// A frame, the half minute, a frame.
fn half_a_minute(h: &mut Harness) {
    h.frame();
    h.app.idle.advance(REST_AFTER);
    h.frame();
}

/// A harness whose engine rests, its renderer inside, a track loaded on
/// deck A that stands at 5 s.
fn resting_at_five(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.engine = Ok(Engine::offline_resting(44_100));
    super::cues::loaded(&mut h);
    h.until("the whole track is on the deck", |app| {
        app.decks[0].audio().is_some()
    });
    h.ui_frame();
    assert!(!resting(&h.app), "a load opens the streams early");
    assert!(h.app.close_audio());
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::Seek { seconds: 5.0 }));
    h.ui_frame();
    assert!(resting(&h.app), "a seek makes no sound");
    let at = h.app.engine_state().decks[0].position_s;
    assert!((at - 5.0).abs() < 0.2, "the screen shows it: {at}");
    h
}

#[test]
fn half_a_minute_without_sound_lets_go_of_the_device_while_the_app_is_used() {
    let mut h = Harness::new("rest-touched");
    // The real time these frames take counts too: 10 s are left for a busy machine.
    for _ in 0..20 {
        h.press_key(egui::Key::F12);
        h.app.idle.advance(Duration::from_secs(1));
    }
    h.press_key(egui::Key::F12);
    assert!(!resting(&h.app), "not yet");
    h.app.idle.advance(Duration::from_secs(10));
    h.press_key(egui::Key::F12);
    assert!(resting(&h.app));
    assert!(!h.app.idle.asleep(), "the app runs on");
    assert!(!h.app.audio_device.told_lost, "nothing was lost");
}

#[test]
fn what_needs_the_device_keeps_it() {
    type Needs = (&'static str, fn(&mut Harness));
    let needs: [Needs; 9] = [
        ("metronome", |h| {
            h.app.outbox.push(Command::MasterTick(true));
        }),
        ("recording", |h| h.app.toggle_recording()),
        ("set recording", |h| {
            h.app.toggle_set_recording();
            h.until("the set records", |app| app.set.recording.is_some());
        }),
        ("set playback", |h| {
            h.frame();
            let (set, _) = super::set_playback::record(h);
            h.app.play_set(&set);
            h.until("the set plays", App::set_playing);
        }),
        ("inputs", |h| {
            let state = h.app.engine_state();
            h.app.set_live(1, true, &state);
        }),
        ("timecode", |h| h.app.settings.timecode.decks[0].on = true),
        ("performance test", |h| {
            h.app.device_test.run = Some(crate::device_test::Handle::silent());
        }),
        ("outside clock", |h| {
            let on = Command::Sync(SyncCommand::SetExternal(true));
            h.app.outbox.push(on);
        }),
        ("clock out", |h| h.app.midi_clock.pretend_sending()),
    ];
    for (name, start) in needs {
        let mut h = Harness::new(&format!("rest-needed-{name}"));
        start(&mut h);
        h.frame();
        half_a_minute(&mut h);
        half_a_minute(&mut h);
        assert!(!resting(&h.app), "{name}");
    }
}

/// Copying holds the device on a phone or tablet only. The sync host has no
/// node here and forgets its traffic each frame, so the rule is asked
/// straight after the bytes moved.
#[test]
fn copying_audio_files_keeps_it_on_a_phone_or_tablet() {
    for mobile in [true, false] {
        let mut h = Harness::new(&format!("rest-copying-{mobile}"));
        h.app.sync.borrow_mut().pretend_mobile(mobile);
        h.frame();
        h.app.idle.advance(REST_AFTER);
        let reading = Reading {
            comparing: false,
            incoming: None,
            outgoing: None,
        };
        h.app
            .sync
            .borrow_mut()
            .hear_progress("A", reading, ("fades-audio-X", 1_000_000, 0));
        h.app.follow_audio_use();
        assert_eq!(resting(&h.app), !mobile, "mobile: {mobile}");
        half_a_minute(&mut h);
        assert!(resting(&h.app), "half a minute after the copy");
    }
}

#[test]
fn a_playing_deck_keeps_it_and_half_a_minute_after_the_stop_it_goes() {
    let mut h = Harness::new("rest-playing");
    super::cues::loaded(&mut h);
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.until_engine("playing", |s| s.decks[0].playing);
    half_a_minute(&mut h);
    assert!(!resting(&h.app), "it plays");
    h.app.outbox.push(Command::Deck(0, DeckCommand::Pause));
    h.until_engine("silent", |s| {
        !s.decks[0].playing && crate::audio_rest::need_of(s).is_none()
    });
    half_a_minute(&mut h);
    assert!(resting(&h.app));
}

#[test]
fn a_start_takes_the_device_again_and_the_deck_stands_until_then() {
    let mut h = resting_at_five("rest-play");
    h.app.idle.advance(Duration::from_secs(600));
    h.app.outbox.push(Command::Deck(0, DeckCommand::TogglePlay));
    h.ui_frame();
    assert!(!resting(&h.app), "asked for in the same frame");
    let deck = h.app.engine_state().decks[0];
    assert!(deck.playing, "the press is kept");
    assert!((deck.position_s - 5.0).abs() < 0.2, "{}", deck.position_s);
}

#[test]
fn a_start_waits_for_a_busy_worker() {
    let mut h = resting_at_five("rest-busy");
    let (release, blocked) = std::sync::mpsc::sync_channel::<()>(0);
    assert!(h.app.audio_device.worker.submit("a call", move || {
        let _ = blocked.recv();
        crate::audio_watch::Done::Closed
    }));
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.ui_frame();
    assert!(resting(&h.app), "the device is still being closed");
    release.send(()).unwrap();
    h.until("the streams are asked for", |app| !resting(app));
    let deck = h.app.engine_state().decks[0];
    assert!(deck.playing && (deck.position_s - 5.0).abs() < 0.2);
}

#[test]
fn using_the_app_does_not_take_the_device_again() {
    let mut h = resting_at_five("rest-browsing");
    for _ in 0..40 {
        h.app.idle.advance(Duration::from_secs(5));
        h.press_key(egui::Key::F12);
        assert!(resting(&h.app));
    }
    assert!(!h.app.audio_device.worker.busy(), "nothing asked of it");
}

#[test]
fn a_changed_device_waits_for_the_next_stream() {
    let mut h = resting_at_five("rest-device");
    h.app.settings.device = Some("Another Interface".into());
    h.app.change_audio();
    h.ui_frame();
    assert!(resting(&h.app));
    assert!(!h.app.audio_device.worker.busy() && !h.app.audio_device.change_waits);
    assert!(h.app.engine.is_ok() && !h.app.audio_device.told_lost);
}

#[test]
fn the_app_sleeps_and_wakes_with_the_device_let_go_of() {
    let mut h = resting_at_five("rest-sleep");
    h.app.idle.power = power_source::battery;
    h.ui_frame();
    h.app.idle.advance(IDLE_AFTER);
    h.ui_frame();
    h.app.idle.advance(IDLE_AFTER);
    h.ui_frame();
    assert!(h.app.idle.asleep());
    assert!(resting(&h.app));
    h.press_key(egui::Key::F12);
    assert!(!h.app.idle.asleep());
    assert!(resting(&h.app), "a wake alone needs no sound");
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.ui_frame();
    assert!(!resting(&h.app));
}

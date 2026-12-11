//! Idle sleep on battery: what the app does when the rule says sleep and
//! when something wakes it. The clock, the power source and the engine are
//! fakes (`Idle::advance`, `power_source::battery`, `Engine::offline`).

use std::time::Duration;

use eframe::egui;
use fades_control::{Input, InputEvent};

use super::Harness;
use crate::app::sleep::sound_playing;
use crate::idle_sleep::{HEARTBEAT, IDLE_AFTER};
use crate::power_source;

fn on_battery(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.idle.power = power_source::battery;
    h
}

/// A frame; how soon it asks for the next.
pub(super) fn frame_delay(h: &mut Harness) -> Duration {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or(Duration::MAX, |v| v.repaint_delay)
}

/// A frame with `events` as the input.
fn frame_with(h: &mut Harness, events: Vec<egui::Event>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        events,
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Quiet for the whole of the five minutes, then a frame: asleep.
fn put_to_sleep(h: &mut Harness) {
    h.frame();
    h.app.idle.advance(IDLE_AFTER);
    h.frame();
    assert!(h.app.idle.asleep(), "five quiet minutes on battery");
}

#[test]
fn five_minutes_idle_on_battery_put_the_app_to_sleep() {
    let mut h = on_battery("idle-sleeps");
    h.frame();
    h.app.idle.advance(Duration::from_secs(295));
    h.frame();
    assert!(!h.app.idle.asleep(), "not yet");
    h.app.idle.advance(Duration::from_secs(10));
    h.frame();
    assert!(h.app.idle.asleep());
}

#[test]
fn on_the_charger_it_never_sleeps() {
    let mut h = Harness::new("idle-mains");
    h.frame();
    h.app.idle.advance(Duration::from_secs(3_600));
    h.frame();
    assert!(!h.app.idle.asleep());
}

#[test]
fn a_running_performance_test_keeps_it_awake() {
    let mut h = on_battery("idle-device-test");
    h.app.device_test.run = Some(crate::device_test::Handle::silent());
    h.frame();
    h.app.idle.advance(IDLE_AFTER);
    h.frame();
    assert!(!h.app.idle.asleep(), "the test plays decks nobody touches");
    h.app.device_test.run = None;
    h.frame();
    h.app.idle.advance(IDLE_AFTER);
    h.frame();
    assert!(h.app.idle.asleep(), "five quiet minutes after the test");
}

#[test]
fn a_touch_every_four_minutes_keeps_it_awake() {
    let mut h = on_battery("idle-touched");
    h.frame();
    for _ in 0..5 {
        h.app.idle.advance(Duration::from_secs(240));
        frame_with(
            &mut h,
            vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))],
        );
        assert!(!h.app.idle.asleep());
    }
}

#[test]
fn a_controller_message_counts_as_input_when_awake() {
    let mut h = on_battery("idle-controller-awake");
    h.frame();
    h.app.idle.advance(Duration::from_secs(250));
    send_from_controller(&mut h);
    h.frame();
    h.app.idle.advance(Duration::from_secs(100));
    h.frame();
    assert!(
        !h.app.idle.asleep(),
        "the five minutes started at the message"
    );
}

fn send_from_controller(h: &mut Harness) {
    let event = InputEvent {
        input: Input::Key("F11".into()),
        value: 1.0,
        raw: 0,
        pressed: Some(true),
    };
    h.app
        .controls
        .as_ref()
        .expect("detached controls")
        .route("test-controller", event);
}

#[test]
fn sleeping_holds_the_background_work_and_the_sync_node() {
    let mut h = on_battery("idle-holds");
    assert!(!h.app.browser.background_held());
    put_to_sleep(&mut h);
    assert!(
        h.app.browser.background_held(),
        "analysis, stems and the rest wait"
    );
    assert!(h.app.idle.sync_paused(), "no Fades Sync node while asleep");
    h.press_key(egui::Key::F12);
    assert!(!h.app.idle.asleep());
    assert!(!h.app.browser.background_held(), "they go on at the wake");
    assert!(!h.app.idle.sync_paused());
}

#[test]
fn asleep_the_screen_only_beats_and_awake_it_runs_on() {
    let mut h = on_battery("idle-heartbeat");
    let awake = frame_delay(&mut h);
    assert!(awake <= Duration::from_millis(100), "awake: {awake:?}");
    h.app.idle.advance(IDLE_AFTER);
    // The frame that goes to sleep, and one for egui to settle the new
    // screen; then the beats.
    frame_delay(&mut h);
    assert!(h.app.idle.asleep());
    frame_delay(&mut h);
    for _ in 0..3 {
        let beat = frame_delay(&mut h);
        assert!(h.app.idle.asleep());
        assert!(
            beat > Duration::from_millis(500) && beat <= HEARTBEAT,
            "asleep: about a second, got {beat:?}"
        );
    }
}

#[test]
fn a_key_wakes_it_in_the_same_frame_and_is_carried_out() {
    let mut h = on_battery("idle-wake-key");
    put_to_sleep(&mut h);
    let before: Vec<_> = h.app.decks.iter().map(|d| d.parts().position).collect();
    frame_with(&mut h, vec![key(egui::Key::M)]);
    assert!(!h.app.idle.asleep(), "awake at once");
    let after: Vec<_> = h.app.decks.iter().map(|d| d.parts().position).collect();
    assert_ne!(before, after, "the key that woke it moved the big view");
}

#[test]
fn a_controller_wakes_it_and_its_message_is_not_lost() {
    let mut h = on_battery("idle-wake-controller");
    put_to_sleep(&mut h);
    send_from_controller(&mut h);
    h.frame();
    assert!(!h.app.idle.asleep());
    assert!(
        h.app.idle.take_stashed().is_empty(),
        "the first frame awake took what the controller sent"
    );
}

#[test]
fn a_press_that_wakes_it_is_given_to_the_screen_it_builds() {
    let mut h = on_battery("idle-wake-press");
    put_to_sleep(&mut h);
    let press = egui::Event::PointerButton {
        pos: egui::pos2(40.0, 40.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    frame_with(&mut h, vec![press.clone(), key(egui::Key::F12)]);
    assert!(!h.app.idle.asleep());
    assert_eq!(
        h.app.idle.take_replay(),
        vec![press],
        "the pointer's events only"
    );
}

#[test]
fn plugging_in_wakes_it() {
    let mut h = on_battery("idle-wake-charger");
    put_to_sleep(&mut h);
    h.app.idle.power = power_source::mains;
    h.frame();
    assert!(
        h.app.idle.asleep(),
        "the source is read every 15 s, not every beat"
    );
    h.app.idle.advance(crate::idle_sleep::POWER_CHECK);
    h.frame();
    assert!(!h.app.idle.asleep());
}

#[test]
fn the_power_source_is_read_now_and_then_not_every_frame() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static READS: AtomicUsize = AtomicUsize::new(0);
    fn counted() -> bool {
        READS.fetch_add(1, Ordering::SeqCst);
        true
    }
    let mut h = Harness::new("idle-power-reads");
    h.app.idle.power = counted;
    for _ in 0..30 {
        h.frame();
    }
    assert_eq!(READS.load(Ordering::SeqCst), 1);
    h.app.idle.advance(crate::idle_sleep::POWER_CHECK);
    h.frame();
    assert_eq!(READS.load(Ordering::SeqCst), 2);
}

#[test]
fn a_recording_is_finished_when_it_sleeps() {
    let mut h = on_battery("idle-recording");
    h.app.toggle_recording();
    h.frame();
    assert!(h.app.recorder.recording(), "recording");
    put_to_sleep(&mut h);
    assert!(!h.app.recorder.recording(), "stopped, as if the person did");
}

#[test]
fn a_busy_audio_worker_delays_the_sleep_to_the_next_frame() {
    let mut h = on_battery("idle-busy-worker");
    let (release, blocked) = std::sync::mpsc::sync_channel::<()>(0);
    assert!(h.app.audio_device.worker.submit("a call", move || {
        let _ = blocked.recv();
        crate::audio_watch::Done::Present(false)
    }));
    h.frame();
    h.app.idle.advance(IDLE_AFTER);
    h.frame();
    assert!(
        !h.app.idle.asleep(),
        "the streams cannot be handed over yet"
    );
    release.send(()).unwrap();
    h.until("the call returns", |app| !app.audio_device.worker.busy());
    h.frame();
    assert!(h.app.idle.asleep());
}

#[test]
fn after_a_wake_the_streams_open_again() {
    let mut h = on_battery("idle-reopen");
    put_to_sleep(&mut h);
    h.app.idle.pretend_closed();
    assert!(!h.app.idle.streams_open());
    h.press_key(egui::Key::F12);
    h.frame();
    assert!(h.app.idle.streams_open(), "the reopen was asked for");
}

#[test]
fn a_deck_playing_or_a_loop_running_is_not_idle() {
    let mut state = fades_engine::EngineState::default();
    assert!(!sound_playing(&state));
    state.decks[0].playing = true;
    assert!(sound_playing(&state));
    state.decks[0].playing = false;
    state.preview.playing = true;
    assert!(sound_playing(&state));
    state.preview.playing = false;
    state.loop_recorder.state = fades_engine::loop_recorder::State::Overdubbing;
    assert!(sound_playing(&state));
    state.loop_recorder.state = fades_engine::loop_recorder::State::Stopped;
    assert!(!sound_playing(&state), "a stopped loop is not playing");
    state.fx.units[0].pattern.step = Some(3);
    assert!(sound_playing(&state), "the drum machine runs");
}

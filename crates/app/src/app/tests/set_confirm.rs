//! SET always asks before it starts and before it stops a set (there is no
//! setting for it), as REC does.

use std::time::Duration;

use eframe::egui;

use super::Harness;
use super::cues::click;
use super::layout::{frame_with_texts, themed};

fn wide(name: &str) -> Harness {
    let mut h = themed(name);
    h.app.settings.features = crate::features::Features::default();
    h.screen.x = 1500.0;
    for _ in 0..4 {
        h.frame();
    }
    h
}

/// Where the last frame drew the first text `wanted` accepts.
fn at(h: &mut Harness, wanted: impl Fn(&str) -> bool) -> egui::Pos2 {
    frame_with_texts(h)
        .into_iter()
        .find(|(text, _)| wanted(text))
        .map(|(_, rect)| rect.center())
        .expect("drawn")
}

fn click_set(h: &mut Harness) {
    h.frame();
    let set = h.app.set.button.expect("drawn").center();
    click(h, set, egui::PointerButton::Primary);
    h.frame();
}

fn tap(h: &mut Harness, label: &str) {
    let button = at(h, |text| text == label);
    click(h, button, egui::PointerButton::Primary);
    h.frame();
}

fn asking(h: &Harness) -> Option<bool> {
    h.app.set.ask.as_ref().map(|(_, stopping)| *stopping)
}

#[test]
fn set_asks_before_it_starts_and_cancel_leaves_it() {
    let mut h = wide("set-confirm-start");
    click_set(&mut h);
    assert_eq!(asking(&h), Some(false), "the start question is open");
    assert!(!h.app.set_recording(), "nothing started yet");
    tap(&mut h, "Cancel");
    assert_eq!(asking(&h), None, "the question closes");
    assert!(!h.app.set_recording(), "Cancel records nothing");
}

/// The button says the time alone, and neither it nor REC grows with it.
#[test]
fn the_running_time_moves_no_button() {
    let mut h = wide("set-confirm-steady");
    h.frame();
    let before = h.app.set.button;
    click_set(&mut h);
    tap(&mut h, "Record");
    h.until("the set records", |app| app.set.recording.is_some());
    for seconds in [1, 9, 11, 44, 754, 3599, 5000] {
        let started = std::time::Instant::now().checked_sub(Duration::from_secs(seconds));
        let recording = h.app.set.recording.as_mut().expect("it records");
        recording.started = started.expect("a clock past it");
        let texts = frame_with_texts(&mut h);
        assert_eq!(h.app.set.button, before, "after {seconds} s");
        assert!(texts.iter().all(|(text, _)| !text.contains("SET")));
    }
}

#[test]
fn record_starts_the_set_and_set_then_asks_before_it_stops() {
    let mut h = wide("set-confirm-stop");
    click_set(&mut h);
    tap(&mut h, "Record");
    assert!(h.app.set_recording(), "Record starts the set");
    h.until("the set records", |app| app.set.recording.is_some());
    click_set(&mut h);
    assert_eq!(asking(&h), Some(true), "the stop question is open");
    assert!(h.app.set_recording(), "still recording under the question");
    tap(&mut h, "Keep Recording");
    assert_eq!(asking(&h), None);
    assert!(h.app.set_recording(), "Keep Recording keeps it");
    click_set(&mut h);
    tap(&mut h, "Stop and Save");
    assert!(!h.app.set_recording(), "Stop and Save stops it");
    h.until("the set is written", |app| !app.set_saving());
}

#[test]
fn the_set_question_closes_when_the_set_changed_meanwhile() {
    let mut h = themed("set-confirm-changed");
    h.app.request_set_toggle();
    h.frame();
    assert_eq!(asking(&h), Some(false));
    // Started another way (a set's own code): the start question goes.
    h.app.toggle_set_recording();
    h.frame();
    assert_eq!(asking(&h), None, "started elsewhere: the question goes");
    h.until("the set records", |app| app.set.recording.is_some());
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
}

#[test]
fn a_set_loads_only_once_the_question_is_answered() {
    let mut h = wide("set-confirm-load");
    let (set, _) = super::set_playback::record(&mut h);
    let ask = |h: &mut Harness| {
        h.app.ask_play_set(set.clone());
        for _ in 0..3 {
            h.frame();
        }
    };
    ask(&mut h);
    assert!(!h.app.set_playing(), "nothing loads before the answer");
    // The question's own: a Cancel may stand behind it.
    let cancel = frame_with_texts(&mut h)
        .into_iter()
        .rfind(|(text, _)| text == "Cancel");
    let cancel = cancel.expect("drawn").1.center();
    click(&mut h, cancel, egui::PointerButton::Primary);
    h.frame();
    assert!(h.app.set.load.is_none() && !h.app.set_playing());
    ask(&mut h);
    tap(&mut h, "Load");
    assert!(h.app.set_playing(), "Load plays it");
}

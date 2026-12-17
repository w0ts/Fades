//! REC asks before it starts and before it stops a recording; controller
//! actions stay direct.

use eframe::egui;
use fades_control::Action;

use super::Harness;
use super::cues::click;
use super::layout::{frame_with_texts, themed};

/// The centre of the REC button as the last frame drew it.
fn rec_at(h: &mut Harness) -> egui::Pos2 {
    h.app.settings.features = crate::features::Features::default();
    frame_with_texts(h)
        .into_iter()
        .find(|(text, _)| text.starts_with('●') || text.starts_with('⚠'))
        .map(|(_, rect)| rect.center())
        .expect("a REC button is drawn")
}

fn wide(name: &str) -> Harness {
    let mut h = themed(name);
    h.screen.x = 1500.0;
    for _ in 0..4 {
        h.frame();
    }
    h
}

fn click_rec(h: &mut Harness) {
    let at = rec_at(h);
    click(h, at, egui::PointerButton::Primary);
    h.frame();
}

fn asking(h: &Harness) -> Option<bool> {
    h.app.rec_ask.as_ref().map(|(_, stopping)| *stopping)
}

fn button_at(h: &mut Harness, label: &str) -> egui::Pos2 {
    frame_with_texts(h)
        .into_iter()
        .find(|(text, _)| text == label)
        .map_or_else(|| panic!("no {label} button"), |(_, rect)| rect.center())
}

fn tap(h: &mut Harness, label: &str) {
    let at = button_at(h, label);
    click(h, at, egui::PointerButton::Primary);
    h.frame();
}

#[test]
fn rec_asks_before_it_starts_and_cancel_leaves_it() {
    let mut h = wide("rec-confirm-start");
    click_rec(&mut h);
    assert_eq!(asking(&h), Some(false), "the start question is open");
    assert!(!h.app.recorder.recording(), "nothing started yet");
    tap(&mut h, "Cancel");
    assert_eq!(asking(&h), None, "the question closes");
    assert!(!h.app.recorder.recording(), "Cancel records nothing");
}

#[test]
fn record_starts_and_rec_then_asks_before_it_stops() {
    let mut h = wide("rec-confirm-stop");
    click_rec(&mut h);
    tap(&mut h, "Record");
    assert!(h.app.recorder.recording(), "Record starts the recording");
    h.frame();
    click_rec(&mut h);
    assert_eq!(asking(&h), Some(true), "the stop question is open");
    assert!(
        h.app.recorder.recording(),
        "still recording under the question"
    );
    tap(&mut h, "Keep Recording");
    assert_eq!(asking(&h), None);
    assert!(h.app.recorder.recording(), "Keep Recording keeps it");
    click_rec(&mut h);
    tap(&mut h, "Stop and Save");
    assert!(!h.app.recorder.recording(), "Stop and Save stops it");
}

#[test]
fn enter_confirms_and_esc_cancels_the_rec_question() {
    let mut h = themed("rec-confirm-keys");
    h.app.request_recording_toggle();
    h.frame();
    h.press_key(egui::Key::Escape);
    assert_eq!(asking(&h), None);
    assert!(!h.app.recorder.recording());
    h.app.request_recording_toggle();
    h.frame();
    h.press_key(egui::Key::Enter);
    assert!(h.app.recorder.recording(), "Enter records");
    h.app.finish_recording();
}

#[test]
fn the_question_closes_when_the_recording_changed_meanwhile() {
    let mut h = themed("rec-confirm-changed");
    h.app.toggle_recording();
    assert!(h.app.recorder.recording());
    h.app.request_recording_toggle();
    h.frame();
    assert_eq!(asking(&h), Some(true));
    h.app.finish_recording();
    h.frame();
    assert_eq!(asking(&h), None, "stopped elsewhere: the question goes");
}

#[test]
fn with_the_setting_off_rec_toggles_at_once() {
    let mut h = wide("rec-confirm-off");
    h.app.settings.confirm_recording = false;
    click_rec(&mut h);
    assert_eq!(asking(&h), None);
    assert!(h.app.recorder.recording(), "no question: it records");
    click_rec(&mut h);
    assert!(!h.app.recorder.recording(), "and stops at once");
}

#[test]
fn a_controller_action_stays_direct() {
    let mut h = themed("rec-confirm-controller");
    h.press(Action::RecordStop);
    assert_eq!(asking(&h), None, "a controller never opens the question");
    assert!(h.app.recorder.recording());
    h.press(Action::RecordStop);
    assert!(!h.app.recorder.recording());
}

#[test]
fn the_setting_is_on_by_default_and_old_files_get_it() {
    assert!(crate::prefs::Settings::default().confirm_recording);
    let old: crate::prefs::Settings = serde_json::from_str("{}").expect("an old file");
    assert!(old.confirm_recording);
}

#[test]
fn a_recording_that_fails_turns_rec_off_and_says_why() {
    let mut h = themed("rec-fails");
    h.app.toggle_recording();
    h.app.recorder.fail("the disk is full");
    h.until("REC goes off", |app| !app.recorder.recording());
    let status = h.app.recorder.status();
    assert_eq!(status.error.as_deref(), Some("the disk is full"));
    assert!(h.app.recorder.last.is_some(), "what was written is listed");
}

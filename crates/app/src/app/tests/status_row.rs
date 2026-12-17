//! The main status bar shows the audio health, the load and the dropout
//! counters only (the device, rate, buffer and latency are in the
//! preferences, the list's statistics are gone), and a settings file that
//! still has the old switch loads.

use super::cues::click;
use super::layout::{frame_with_texts, themed};
use crate::prefs::Settings;

#[test]
fn the_main_status_bar_keeps_to_what_changes_while_playing() {
    let mut h = themed("status row");
    h.frame();
    let texts = frame_with_texts(&mut h);
    let has = |what: &str| texts.iter().any(|(t, _)| t.contains(what));
    // Any health: a slow machine can drop out while the test runs.
    assert!(
        ["audio ok", "dropouts", "is gone", "does not answer"]
            .into_iter()
            .any(has),
        "the audio status"
    );
    assert!(has("xruns"), "the dropout counters");
    // Set in the preferences, or about the list: not in the bar.
    for gone in [
        " Hz",
        " samples",
        " ms",
        "phones:",
        " tracks · ",
        " track · ",
    ] {
        assert!(!has(gone), "{gone:?} is not in the status bar");
    }
}

/// A click on the audio figures starts the dropouts shown from zero; the
/// engine goes on counting for the log.
#[test]
fn a_click_on_the_audio_figures_clears_the_dropouts() {
    let mut h = themed("status row click");
    let counted = |h: &mut super::Harness| {
        let engine = h.app.engine.as_mut().unwrap();
        engine.controller().stats().overruns
    };
    // Blocks of one frame leave no time to make them: some come late.
    let mut one = [0.0; 2];
    for _ in 0..100_000 {
        if counted(&mut h) > 0 {
            break;
        }
        h.renderer.render(&mut one, 2, None);
    }
    let before = counted(&mut h);
    assert!(before > 0, "a late block");
    let stats = h.app.engine.as_mut().unwrap().controller().stats();
    assert!(!h.app.audio_health.dropouts(&stats).none(), "shown");
    let texts = frame_with_texts(&mut h);
    let (_, at) = texts.iter().find(|(t, _)| t.contains("overruns")).unwrap();
    click(&mut h, at.center(), eframe::egui::PointerButton::Primary);
    // Read after the click: the engine may count more late blocks
    // meanwhile, and the bar shows only those.
    let after = h.app.engine.as_mut().unwrap().controller().stats();
    assert!(after.overruns >= before, "the engine keeps its own count");
    assert!(
        h.app.audio_health.dropouts(&after).overruns <= after.overruns - before,
        "cleared"
    );
}

#[test]
fn a_settings_file_with_the_old_status_bar_switch_loads() {
    let (settings, rejected) = Settings::from_json(r#"{"show_status_bar": false}"#);
    assert_eq!(rejected, Vec::<String>::new(), "nothing is refused");
    assert_eq!(settings, Settings::from_json("{}").0);
}

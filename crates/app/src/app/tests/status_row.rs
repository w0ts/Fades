//! The main status bar shows the audio health, the load and the dropout
//! counters only (the device, rate, buffer and latency are in the
//! preferences, the list's statistics are gone), and a settings file that
//! still has the old switch loads.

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
        [
            "audio ok",
            "dropouts",
            "device unplugged",
            "Audio unavailable"
        ]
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

#[test]
fn a_settings_file_with_the_old_status_bar_switch_loads() {
    let (settings, rejected) = Settings::from_json(r#"{"show_status_bar": false}"#);
    assert_eq!(rejected, Vec::<String>::new(), "nothing is refused");
    assert_eq!(settings, Settings::from_json("{}").0);
}

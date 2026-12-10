//! An external mixer does the EQ, the filter, the limiter and the master
//! meter itself: the app's mixer does not draw them, and closes up.

use super::cues::{frame_with, texts};
use super::layout::themed;

const GONE: [&str; 5] = ["HI", "MID", "LO", "FLTR", "LIMIT"];

fn painted(external: bool) -> (Vec<String>, f32) {
    let mut h = themed("external-mixer");
    h.app.settings.external_mixer.on = external;
    h.app.send_mixer_settings();
    for _ in 0..4 {
        h.frame();
    }
    let shapes = frame_with(&mut h, Vec::new());
    let words = texts(&shapes).into_iter().map(|(t, _)| t).collect();
    (words, h.app.bar_widths.master)
}

#[test]
fn an_external_mixer_has_no_eq_filter_limiter_or_master_meter_and_the_internal_one_has() {
    let (internal, internal_master) = painted(false);
    let (external, external_master) = painted(true);
    for word in GONE {
        assert!(internal.iter().any(|t| t == word), "internal: {word}");
        assert!(!external.iter().any(|t| t == word), "external: {word}");
    }
    assert!(!external.iter().any(|t| t == "COMP+LIM"));
    assert!(
        external_master < internal_master,
        "the master group closes up: {external_master} of {internal_master}"
    );
    // What the external mixer leaves to the app stays.
    for word in ["GAIN", "KEY"] {
        assert!(external.iter().any(|t| t == word), "external: {word}");
    }
}

#[test]
fn the_hub_mixer_closes_up_without_the_eq_and_the_filter() {
    let mut h = themed("external-mixer-hub");
    let plan = |h: &mut super::Harness, external: bool| {
        h.app.settings.external_mixer.on = external;
        h.app.send_mixer_settings();
        let (_, row, _, least) = h.app.hub_mixer((1100.0, 700.0), false);
        (row.width, least)
    };
    let (wide, tall) = plan(&mut h, false);
    let (narrow, short) = plan(&mut h, true);
    assert!(narrow < wide, "{narrow} of {wide}");
    assert!(short <= tall, "{short} of {tall}");
}

//! Tempos stored at twice their speed are given at half once, at start.

use super::Harness;

fn with_bpm(h: &mut Harness, name: &str, bpm: f64) -> i64 {
    let id = h.tracks(&[name])[0];
    let update = fades_library::AnalysisUpdate {
        bpm: Some(bpm),
        grid_anchor_s: Some(0.5),
        ..fades_library::AnalysisUpdate::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &update)
        .unwrap();
    id
}

fn bpm(h: &Harness, id: i64) -> Option<f64> {
    h.app.browser.library_track(id).unwrap().bpm
}

#[test]
fn an_automatic_range_halves_the_stored_fast_tempos_once() {
    let mut h = Harness::new("tempo-fold");
    let fast = with_bpm(&mut h, "fast", 210.0);
    let steady = with_bpm(&mut h, "steady", 128.0);
    h.app.fold_fast_tempos();
    assert_eq!(bpm(&h, fast), Some(105.0));
    assert_eq!(bpm(&h, steady), Some(128.0));
}

#[test]
fn a_chosen_range_keeps_the_stored_tempos() {
    let mut h = Harness::new("tempo-fold-chosen");
    h.app.settings.bpm_range_mode = 8;
    let fast = with_bpm(&mut h, "fast", 210.0);
    h.app.fold_fast_tempos();
    assert_eq!(bpm(&h, fast), Some(210.0));
}

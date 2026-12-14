//! "Analyse harder" through the whole app: a track without stems is
//! separated first, then the beat model runs on its stems; a tighter grid
//! replaces the track's (the one it had kept to go back to), otherwise
//! the track keeps its grid; locked tracks are left alone.

use std::path::PathBuf;

use fades_formats::tempo::TempoMap;

use super::Harness;
use super::beat_grids::{jumping_grid, long_track, stored};
use crate::beat_grid_queue::BeatGridQueue;

/// A track with a placed 121 BPM grid, the separation stand-in, and the
/// beat model "there", run by `run`.
fn ready(h: &mut Harness, name: &str, run: crate::beat_grid_queue::Run) -> (i64, TempoMap) {
    super::stand_in_stems(h);
    super::beat_grids::switch_on(h);
    *h.app.browser.beat_grids_mut() = BeatGridQueue::with_run(run);
    let id = long_track(h, name);
    let placed = TempoMap::constant(121.0, 0.1).unwrap();
    h.app
        .browser
        .library()
        .unwrap()
        .save_grid_map(id, &placed)
        .unwrap();
    h.app.browser.refresh_track(id);
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    h.frame();
    (id, placed)
}

fn said(h: &Harness, start: &str) -> bool {
    h.app
        .browser
        .activity
        .entries()
        .any(|e| e.text.starts_with(start))
}

/// The stand-in model: the jumping grid, from stems only.
const ON_STEMS: crate::beat_grid_queue::Run =
    |job, _, _| Ok((job.harder && job.stems.is_some()).then(jumping_grid));

#[test]
fn a_track_without_stems_is_separated_then_takes_the_tighter_grid_and_keeps_the_one_it_had() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("harder-found");
    let (id, placed) = ready(&mut h, "Harder", ON_STEMS);
    assert_eq!(h.app.browser.generated_stems(id), None, "no stems yet");
    h.app.browser.analyse_harder(&[id]);
    h.until("separated, then analysed on the stems", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.grid_map == Some(jumping_grid()))
    });
    assert!(h.app.browser.generated_stems(id).is_some(), "stems made");
    let versions = h
        .app
        .browser
        .library()
        .unwrap()
        .grid_versions(id)
        .unwrap()
        .unwrap();
    assert_eq!(versions.previous, placed, "the grid it had, to go back to");
    assert!(said(&h, "Tighter grid found:"));
}

#[test]
fn without_a_tighter_grid_the_track_keeps_its_own() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("harder-kept");
    let (id, placed) = ready(&mut h, "Kept", |_, _, _| Ok(None));
    h.app.browser.analyse_harder(&[id]);
    h.until("the analysis tells", |app| {
        app.browser
            .activity
            .entries()
            .any(|e| e.text.starts_with("No better grid found:"))
    });
    assert_eq!(stored(&mut h, id), Some(placed));
}

#[test]
fn a_locked_track_is_left_alone() {
    let mut h = Harness::new("harder-locked");
    let (id, placed) = ready(&mut h, "Locked", ON_STEMS);
    h.app
        .browser
        .library()
        .unwrap()
        .set_locked(&[id], true)
        .unwrap();
    h.app.browser.refresh_track(id);
    h.app.browser.analyse_harder(&[id]);
    for _ in 0..20 {
        h.frame();
    }
    assert!(h.app.browser.stem_jobs().is_idle(), "nothing separated");
    assert_eq!(stored(&mut h, id), Some(placed));
    let texts: Vec<&str> = h
        .app
        .browser
        .activity
        .entries()
        .map(|e| e.text.as_str())
        .collect();
    assert!(said(&h, "Not analysed harder"), "{texts:?}");
}

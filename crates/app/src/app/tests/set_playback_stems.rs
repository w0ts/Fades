//! A set recorded with a deck playing stems plays the same stems back
//! (found by the track's identity, never its path), bit for bit, and the
//! deck's panel shows the stems' lanes. Without the stems on the machine
//! the track plays whole and the panel shows its single waveform.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fades_control::Action;

use super::set_playback::{difference_but_the_limiter_offset, mixer, play_with, ticks};
use super::{Harness, RATE, write_wav};
use crate::features::Feature;
use crate::set_file;

/// How long the panel may take to decode the track and its stems.
const PANELS: Duration = Duration::from_secs(60);

/// Three seconds of a tone, stereo, every sample different.
fn tone(step: f32, level: f32) -> Vec<f32> {
    (0..3 * RATE as usize)
        .flat_map(|i| {
            let v = (i as f32 * step).sin() * level;
            [v, v * 0.5]
        })
        .collect()
}

/// A track whose four stems are separated and kept in the own stems
/// folder (found by the track's hash); the stems sound unlike the mix, so
/// a deck playing the mix instead shows at once.
fn track_with_stems(h: &mut Harness) -> (i64, PathBuf) {
    let mix: Vec<i16> = tone(0.023, 0.4)
        .iter()
        .map(|v| (v * 32_767.0) as i16)
        .collect();
    let wav = write_wav(&h.dir, "Stemmed", &mix);
    let id = h.app.browser.add_files(std::slice::from_ref(&wav))[0];
    let hash = fades_library::storage::track_hash(None, &wav).unwrap();
    let library = h.app.browser.library().unwrap();
    library.set_stem_hash(id, Some(hash)).unwrap();
    h.app.browser.refresh_track(id);
    let stems = [0.011, 0.029, 0.043, 0.061].map(|step| tone(step, 0.2));
    let place = fades_library::storage::own_stem_file(&h.dir.join("Stems"), hash);
    let file = fades_encode::encode(
        RATE,
        std::array::from_fn(|s| stems[s].as_slice()),
        &fades_separate::separation(),
        &mut |_| {},
    )
    .unwrap();
    std::fs::create_dir_all(place.parent().unwrap()).unwrap();
    std::fs::write(&place, file.to_bytes().unwrap()).unwrap();
    h.frame();
    assert_eq!(h.app.browser.generated_stems(id), Some(place.clone()));
    (id, place)
}

/// Records a set: the track loaded as stems on deck A, played, its fader
/// moved. Returns the set, what it sounded like, and the stems' file.
fn record_stems(name: &str) -> (Harness, PathBuf, Vec<f32>, PathBuf) {
    let mut h = Harness::new(name);
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (id, stems) = track_with_stems(&mut h);
    h.app.toggle_set_recording();
    let mut heard = Vec::new();
    while h.app.set.recording.is_none() {
        ticks(&mut h, &mut heard, 1);
    }
    h.app
        .load_from_library_as(0, id, crate::stems::LoadAs::Stems);
    // Paused until the stems are decoded whole: a load still decoding
    // holds where it is not there yet, which a playback does not repeat.
    let start = Instant::now();
    while !h.app.engine_state().decks[0].loaded || h.app.decks[0].is_busy() {
        assert!(start.elapsed() < PANELS, "timed out: the stems load");
        ticks(&mut h, &mut heard, 1);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(h.app.engine_state().decks[0].stems, "deck A plays stems");
    h.press(Action::PlayPause { deck: 0 });
    ticks(&mut h, &mut heard, 40);
    mixer(&mut h, Action::Volume { channel: 0 }, 0.7);
    ticks(&mut h, &mut heard, 20);
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    assert!(heard.iter().any(|x| x.abs() > 0.05), "the set sounded");
    (h, sets[0].clone(), heard, stems)
}

/// Whether deck `d`'s panel shows the stems' lanes, drawn.
fn shows_stems(h: &Harness, d: usize) -> bool {
    h.app.decks[d].stem_feedback().is_some() && h.app.decks[d].stem_lanes_drawn()
}

#[test]
fn a_set_with_a_stems_load_plays_the_stems_back_bit_for_bit_and_shows_them() {
    let (mut h, set, heard, _) = record_stems("set-play-stems");
    let file = set_file::read(&set).expect("the set reads");
    assert!(
        file.header.tracks[0].stems.is_some(),
        "the set says which stems the track played"
    );
    let mut engine_stems = false;
    let played = play_with(&mut h, &set, heard.len(), |h| {
        engine_stems |= h.app.engine_state().decks[0].stems;
    });
    assert!(engine_stems, "deck A plays stems in the playback");
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "the stems play as recorded: the first frame that differs"
    );
    let start = Instant::now();
    while !shows_stems(&h, 0) {
        assert!(start.elapsed() < PANELS, "timed out: the stems' lanes");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn without_its_stems_on_the_machine_the_track_plays_whole() {
    let (mut h, set, heard, stems) = record_stems("set-play-no-stems");
    std::fs::remove_file(&stems).unwrap();
    let mut engine_stems = false;
    let played = play_with(&mut h, &set, heard.len(), |h| {
        engine_stems |= h.app.engine_state().decks[0].stems;
    });
    assert!(!engine_stems, "the whole track, no stems");
    assert!(played.iter().any(|x| x.abs() > 0.05), "the track plays");
    assert_eq!(h.app.set_stems_missing(), Some(1), "said once");
    let start = Instant::now();
    while !h.app.decks[0].has_audio() || h.app.decks[0].is_busy() {
        assert!(start.elapsed() < PANELS, "timed out: the panel");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!shows_stems(&h, 0), "the single waveform");
}

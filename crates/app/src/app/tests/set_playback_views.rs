//! While a set plays, the deck panels show the set's tracks as a load of
//! the User's would (title, waveform, cues), found by their identity,
//! without a second load reaching the engine; a track the library does not
//! hold shows its name from the set.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::Harness;
use super::set_playback::{difference_but_the_limiter_offset, play_with, record};
use crate::features::Feature;
use crate::set_file;

/// How long the panels may take to decode a short track and draw it.
const PANELS: Duration = Duration::from_secs(30);

fn track_at(h: &mut Harness, file: &str) -> i64 {
    let text = h.dir.join(file).to_string_lossy().into_owned();
    h.app
        .browser
        .library()
        .and_then(|lib| lib.track_by_path(&text).ok().flatten())
        .map(|t| t.id)
        .expect("the track is in the library")
}

fn shows_whole(h: &Harness, deck: usize, id: i64, title: &str) -> bool {
    let view = &h.app.decks[deck];
    view.track_id() == Some(id)
        && view.track_label() == title
        && view.has_audio()
        && !view.is_busy()
        && view
            .screen_info()
            .is_some_and(|(_, peaks)| peaks.overview(64).iter().any(|&b| b > 0))
}

fn recorded(name: &str) -> (Harness, PathBuf, Vec<f32>) {
    let mut h = Harness::new(name);
    h.app.settings.features = h.app.settings.features.with(Feature::SetRecorder, true);
    h.ui_frame();
    let (set, heard) = record(&mut h);
    (h, set, heard)
}

#[test]
fn the_deck_panels_show_the_sets_tracks_and_it_still_plays_bit_for_bit() {
    let (mut h, set, heard) = recorded("set-play-views");
    let a = h.dir.join("A.wav");
    let (id_a, id_b) = (track_at(&mut h, "A.wav"), track_at(&mut h, "B.wav"));
    let mut deck_a_showed_a = false;
    let played = play_with(&mut h, &set, heard.len(), |h| {
        deck_a_showed_a |= h.app.decks[0].loaded_paths().any(|p| p == a);
    });
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "the panels' loads reach no deck: the first frame that differs"
    );
    assert!(deck_a_showed_a, "deck A's panel took the set's first track");
    // Each panel ends on the set's last load on its deck, drawn whole.
    let last = last_loads(&set);
    assert_eq!(last[1], Some("B".to_owned()), "the set loads B on deck B");
    let ids = [id_a, id_b];
    let start = Instant::now();
    while !(0..2).all(|d| {
        last[d].as_ref().is_some_and(|title| {
            let id = ids[usize::from(title == "B")];
            shows_whole(&h, d, id, title)
        })
    }) {
        assert!(start.elapsed() < PANELS, "timed out: the panels");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The title of the set's last load on each deck.
fn last_loads(set: &std::path::Path) -> [Option<String>; fades_engine::DECKS] {
    use crate::set_play::{Step, plan};
    let file = set_file::read(set).expect("the set reads");
    let mut last = [const { None }; fades_engine::DECKS];
    for t in plan(&file.moves, &file.outside) {
        if let Step::Load { deck, index, .. } = t.step {
            last[deck] = Some(file.header.tracks[index].title.clone());
        }
    }
    last
}

#[test]
fn a_track_moved_on_disk_after_recording_still_plays_and_shows() {
    let (mut h, set, heard) = recorded("set-play-moved");
    let id_a = track_at(&mut h, "A.wav");
    // The file is moved and renamed; the library follows it (as finding
    // moved files does), keeping its identity.
    let moved = h.dir.join("Moved").join("A renamed.wav");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(h.dir.join("A.wav"), &moved).unwrap();
    let lib = h.app.browser.library().unwrap();
    lib.set_track_path(id_a, &moved.to_string_lossy()).unwrap();
    let mut showed = false;
    let played = play_with(&mut h, &set, heard.len(), |h| {
        showed |= h.app.decks[0].loaded_paths().any(|p| p == moved);
    });
    assert_eq!(
        difference_but_the_limiter_offset(&heard, &played),
        None,
        "the moved track plays as recorded: the first frame that differs"
    );
    assert!(showed, "deck A's panel took the moved file");
}

#[test]
fn a_track_not_in_the_library_shows_its_name_from_the_set() {
    let (mut h, set, heard) = recorded("set-play-absent");
    let id_a = track_at(&mut h, "A.wav");
    h.app
        .browser
        .library()
        .unwrap()
        .delete_tracks(&[id_a])
        .unwrap();
    let mut seen = None;
    play_with(&mut h, &set, heard.len(), |h| {
        let view = &h.app.decks[0];
        if seen.is_none() && !view.track_label().is_empty() {
            seen = Some((
                view.track_label().to_owned(),
                view.track_id(),
                view.has_audio(),
                view.is_busy(),
            ));
        }
    });
    assert_eq!(
        seen,
        Some(("A".to_owned(), None, false, false)),
        "the set's name for it, no waveform, nothing loading"
    );
}

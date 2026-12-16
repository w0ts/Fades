//! Track lists through the whole app: two tracks mixed into each other
//! while an audio recording or a set runs, and what its list says after.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fades_control::{Action, Trigger};

use super::{Harness, RATE, WAIT, write_wav};
use crate::set_file;
use crate::track_list::{TrackList, file, of_set};

/// Frames rendered between two frames of the interface: what a time of an
/// audio recording's list can be off by here.
const STEP: usize = 8 * 512;
const STEP_S: f64 = STEP as f64 / RATE as f64;

/// A 30 s track, its sound (so its identity) its own.
fn long_wav(dir: &Path, name: &str) -> PathBuf {
    let level = 800 + i16::from(name.as_bytes()[0]);
    write_wav(dir, name, &vec![level; 2 * 30 * RATE as usize])
}

/// Renders `seconds`, the interface and the recorder keeping up.
fn run(h: &mut Harness, seconds: f64) {
    let mut out = vec![0.0; 2 * 512];
    for _ in 0..(seconds / STEP_S).round() as usize {
        let before = h.app.recorder.seconds();
        for _ in 0..STEP / 512 {
            h.renderer.render(&mut out, 2, None);
        }
        let start = Instant::now();
        while h.app.recorder.recording() && h.app.recorder.seconds() < before + STEP_S / 2.0 {
            assert!(start.elapsed() < WAIT, "the recorder stands still");
            std::thread::sleep(Duration::from_millis(2));
        }
        h.ui_frame();
    }
}

fn load(h: &mut Harness, deck: usize, id: i64) {
    h.app.load_from_library(deck, id);
    h.until("the deck loads", |app| {
        app.decks[deck].track_id() == Some(id)
    });
    h.until_engine("the engine has the track", |s| s.decks[deck].loaded);
}

fn fader(h: &mut Harness, channel: usize, value: f32) {
    let mut out = Vec::new();
    let action = Action::Volume { channel };
    h.app.mixer.apply(action, Trigger::Set(value), &mut out);
    h.app.outbox.extend(out);
    h.app.flush();
}

/// A plays on from before; B comes in 4 s later and A's fader goes down
/// after 4 s of both; B plays on for 4 s.
fn mix(h: &mut Harness) {
    run(h, 4.0);
    h.press(Action::PlayPause { deck: 1 });
    run(h, 4.0);
    fader(h, 0, 0.0);
    run(h, 4.0);
}

/// The tracks of [`mix`], each time within `slack` of what it was.
fn assert_mixed(list: &TrackList, slack: f64) {
    let near = |a: f64, b: f64| (a - b).abs() <= slack;
    let [a, b] = &list.tracks[..] else {
        panic!("{list:?}");
    };
    assert_eq!((a.title.as_str(), a.deck), ("A", 0));
    assert_eq!((b.title.as_str(), b.deck), ("B", 1));
    assert!(near(a.in_s, 0.0) && near(a.out_s, 8.0), "{a:?}");
    assert!(near(b.in_s, 4.0), "{b:?}");
    assert!((b.out_s - list.length_s).abs() < 1e-9, "to the end: {b:?}");
    assert!(b.in_s < a.out_s, "they overlap");
}

/// A harness with A playing on deck A and B ready on deck B.
fn playing(name: &str) -> (Harness, Vec<i64>) {
    let mut h = Harness::new(name);
    let files = ["A", "B"].map(|n| long_wav(&h.dir, n));
    let ids = h.app.browser.add_files(&files);
    for channel in 0..2 {
        fader(&mut h, channel, 1.0);
    }
    load(&mut h, 0, ids[0]);
    load(&mut h, 1, ids[1]);
    h.press(Action::PlayPause { deck: 0 });
    h.frame();
    (h, ids)
}

#[test]
fn an_audio_recording_keeps_the_list_of_its_tracks_beside_it() {
    let (mut h, ids) = playing("track-list-audio");
    h.app.toggle_recording();
    assert!(h.app.recorder.recording());
    h.until("sound reaches the recorder", |app| {
        app.recorder.seconds() > 0.0
    });
    mix(&mut h);
    // Their identities are read on a thread of their own.
    for &id in &ids {
        let start = Instant::now();
        while h
            .app
            .browser
            .library()
            .unwrap()
            .known_uid(id)
            .unwrap()
            .is_none()
        {
            assert!(start.elapsed() < WAIT, "track {id} is not identified");
            // No audio meanwhile: the recording does not grow.
            std::thread::sleep(Duration::from_millis(5));
            h.ui_frame();
        }
    }
    h.app.toggle_recording();
    let recorded = h.app.browser.recorded_tracks();
    assert_eq!(recorded.len(), 1, "the list is no recording of its own");
    let row = h.app.browser.library_track(recorded[0]).unwrap();
    let list = file::read(Path::new(&row.path)).unwrap().unwrap();
    assert_mixed(&list, 0.5);
    for (track, &id) in list.tracks.iter().zip(&ids) {
        let lib = h.app.browser.library().unwrap();
        let uid = track.uid.as_deref().expect("identified");
        assert_eq!(lib.track_by_uid(uid).unwrap(), Some(id));
    }
    let decoded = fades_decode::decode_file(Path::new(&row.path)).unwrap();
    let file_s = decoded.frames() as f64 / f64::from(decoded.sample_rate());
    assert!((list.length_s - file_s).abs() < 1e-6, "as long as the file");
}

fn recorded_set(h: &Harness) -> set_file::SetFile {
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    set_file::read(&sets[0]).unwrap()
}

#[test]
fn a_recorded_set_gives_the_list_of_its_tracks() {
    let (mut h, _) = playing("track-list-set");
    h.app.toggle_set_recording();
    h.until("the set records", |app| app.set.recording.is_some());
    mix(&mut h);
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());
    let list = of_set(&recorded_set(&h));
    assert_mixed(&list, 0.5);
    assert!(list.tracks.iter().all(|t| t.uid.is_some()));
}

#[test]
fn a_track_outside_the_library_is_listed_by_its_name() {
    let mut h = Harness::new("track-list-guest");
    let file = long_wav(&h.dir, "Loose");
    fader(&mut h, 0, 1.0);
    h.app.toggle_set_recording();
    h.until("the set records", |app| app.set.recording.is_some());
    h.app.toggle_recording();
    h.app.load_dropped_file(0, file);
    h.until("deck A loads the file", |app| {
        app.decks[0].plain_file().is_some()
    });
    h.until_engine("the engine has the file", |s| s.decks[0].loaded);
    h.press(Action::PlayPause { deck: 0 });
    run(&mut h, 4.0);
    h.app.toggle_recording();
    h.app.toggle_set_recording();
    h.until("the set is written", |app| !app.set_saving());

    let names = |list: &TrackList| -> Vec<(Option<String>, String)> {
        let tracks = list.tracks.iter();
        tracks.map(|t| (t.uid.clone(), t.name())).collect()
    };
    let loose = [(None, "Loose".to_owned())];
    let set = recorded_set(&h);
    assert_eq!(names(&of_set(&set)), loose);
    let recording = h.app.recorder.last.clone().expect("a file");
    let list = file::read(&recording).unwrap().unwrap();
    assert_eq!(names(&list), loose);
}

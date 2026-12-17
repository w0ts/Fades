//! Set recording through the whole app: SET writes a part while it runs
//! and a `.fset` once stopped, with the loads by identity, the state at its
//! start and every move; a part a crash left is kept as a set.

use fades_control::{Action, Trigger};
use fades_engine::journal::{Origin, SetEvent};
use fades_engine::{Command, DeckCommand, MixerCommand, SyncCommand};

use super::Harness;
use crate::set_file;

fn with_sets(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.frame();
    h
}

fn render(h: &mut Harness, blocks: usize) {
    let mut out = vec![0.0; 2 * 256];
    for _ in 0..blocks {
        h.renderer.render(&mut out, 2, None);
    }
}

/// SET pressed: the recording starts once the audio thread took what was
/// sent before.
fn start(h: &mut Harness) {
    h.app.toggle_set_recording();
    assert!(h.app.set_recording());
    h.until("the set records", |app| app.set.recording.is_some());
}

/// SET pressed again: the set is written once the audio thread let go.
fn stop(h: &mut Harness) {
    h.app.toggle_set_recording();
    assert!(!h.app.set_recording());
    h.until("the set is written", |app| !app.set_saving());
}

#[test]
fn a_recorded_set_keeps_its_loads_by_identity_its_start_and_its_moves() {
    let mut h = with_sets("set-rec-whole");
    let id = h.tracks(&["A"])[0];
    // State before the set: the crossfader moved.
    let mut out = Vec::new();
    h.app
        .mixer
        .apply(Action::Crossfader, Trigger::Set(0.3), &mut out);
    h.app.outbox.extend(out);
    h.frame();
    start(&mut h);
    let part = h.app.set.recording.as_ref().unwrap().part.clone();
    assert!(part.starts_with(h.dir.join("Recordings").join("Sets")));
    assert!(part.exists());
    h.app.load_from_library(0, id);
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    h.press(Action::PlayPause { deck: 0 });
    render(&mut h, 20);
    let mut out = Vec::new();
    h.app
        .mixer
        .apply(Action::Volume { channel: 0 }, Trigger::Set(0.4), &mut out);
    h.app.outbox.extend(out);
    h.frame();
    render(&mut h, 4);
    stop(&mut h);
    assert!(!part.exists(), "the part became the set");
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    let set = set_file::read(&sets[0]).unwrap();
    assert_eq!(set.header.rate, h.app.output_rate());
    assert_eq!(set.header.tracks.len(), 1);
    let entry = &set.header.tracks[0];
    assert_eq!(entry.title, "A");
    assert!(entry.uid.is_some(), "the track's identity");
    assert!(!set.header.flags.damaged);
    // The state at the start, then the moves.
    let start = set
        .moves
        .iter()
        .position(|m| m.origin != Origin::Snapshot)
        .unwrap();
    assert!(set.moves[..start].iter().any(|m| matches!(
        m.event,
        SetEvent::Mixer(MixerCommand::Crossfader(v)) if (v - 0.3).abs() < 1e-6
    )));
    let played = &set.moves[start..];
    assert!(matches!(played[0].event, SetEvent::Reseed(_)));
    assert_eq!(played[0].frame, 0);
    let load = played
        .iter()
        .find(|m| matches!(m.event, SetEvent::Material(0, k) if set_file::starts_track(k)))
        .expect("the load");
    assert_eq!(load.note, 1, "it names the set's first track");
    assert!(
        played.iter().any(|m| matches!(
            m.event,
            SetEvent::Deck(
                0,
                DeckCommand::Play | DeckCommand::TogglePlay | DeckCommand::CupDown
            )
        )),
        "{played:?}"
    );
    assert!(played.iter().any(|m| matches!(
        m.event,
        SetEvent::Mixer(MixerCommand::Fader(0, v)) if (v - 0.4).abs() < 1e-6
    )));
    assert!(played.windows(2).all(|w| w[0].frame <= w[1].frame));
    assert_ne!(set.checkpoints.len(), 0);
    assert!(set.header.length_frames > 0);
    // The tree lists it, its track found.
    let listed = h.app.browser.performance_sets();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].tracks, listed[0].missing), (1, 0));
}

#[test]
fn a_part_left_by_a_crash_is_kept_as_a_set() {
    let mut h = with_sets("set-rec-crash");
    start(&mut h);
    render(&mut h, 8);
    // Its first moves reach the disk (the recorder writes on a thread of
    // its own, every few seconds): a crash loses what came after.
    let part = h.app.set.recording.as_ref().unwrap().part.clone();
    h.until("the part holds the first moves", |_| {
        std::fs::read(&part).is_ok_and(|bytes| {
            set_file::compose(fades_engine::journal::codec::read_stream(&bytes))
                .moves
                .iter()
                .any(|m| matches!(m.event, SetEvent::Reseed(_)))
        })
    });
    // The app goes away without stopping: the part stays.
    let recording = h.app.set.recording.take().unwrap();
    let part = recording.part.clone();
    drop(recording);
    assert!(part.exists());
    h.app.set.looked_for_parts = false;
    h.frame();
    h.app
        .recover_part(&part, super::super::set_recording::Recover::Keep);
    assert!(!part.exists());
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    assert_eq!(sets.len(), 1);
    let set = set_file::read(&sets[0]).unwrap();
    assert!(set.header.flags.recovered && set.header.flags.damaged);
    assert!(
        set.moves
            .iter()
            .any(|m| matches!(m.event, SetEvent::Reseed(_)))
    );
}

#[test]
fn set_does_not_start_rec_and_rec_does_not_start_set() {
    let mut h = with_sets("set-rec-apart");
    h.app.toggle_set_recording();
    assert!(h.app.set_recording());
    assert!(!h.app.recorder.recording());
    stop(&mut h);
    h.press(Action::RecordStop);
    assert!(h.app.recorder.recording());
    assert!(!h.app.set_recording());
    h.press(Action::RecordStop);
}

/// Link on sends its timeline every frame, after the frame's callback: the
/// audio thread has never taken everything sent when the frame looks. SET
/// starts all the same, at the next callback.
#[test]
fn set_starts_while_a_command_goes_out_every_frame() {
    let mut h = with_sets("set-rec-busy");
    h.app.outbox.push(Command::LinkTimeline(None));
    h.frame();
    h.app.toggle_set_recording();
    for _ in 0..20 {
        if h.app.set.recording.is_some() {
            break;
        }
        h.app.outbox.push(Command::LinkTimeline(None));
        h.frame();
    }
    assert!(h.app.set.recording.is_some(), "SET never started");
    stop(&mut h);
    assert!(matches!(h.app.set.last, Some(Ok(_))));
}

/// A move sent before SET and not carried out yet is in the set's start.
#[test]
fn the_start_holds_a_move_still_on_its_way() {
    let mut h = with_sets("set-rec-on-its-way");
    assert!(h.app.engine_state().sync.synced[0]);
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetSync(0, false)));
    h.app.toggle_set_recording();
    h.until("the set records", |app| app.set.recording.is_some());
    stop(&mut h);
    let sets = set_file::sets_in(&h.dir.join("Recordings").join("Sets"));
    let set = set_file::read(&sets[0]).unwrap();
    let start: Vec<_> = set
        .moves
        .iter()
        .filter(|m| m.origin == Origin::Snapshot)
        .map(|m| &m.event)
        .collect();
    assert!(
        start
            .iter()
            .any(|e| matches!(e, SetEvent::Sync(SyncCommand::SetSync(0, false)))),
        "{start:?}"
    );
    assert!(
        !start
            .iter()
            .any(|e| matches!(e, SetEvent::Sync(SyncCommand::SetSync(0, true)))),
        "{start:?}"
    );
}

/// No callback takes the start (the audio is stuck): SET gives up and
/// says so, instead of standing at 0:00.
#[test]
fn a_start_the_engine_never_takes_fails_and_says_so() {
    let mut h = with_sets("set-rec-no-audio");
    h.app.toggle_set_recording();
    assert!(h.app.set_recording());
    let start = std::time::Instant::now();
    while h.app.set_recording() {
        assert!(start.elapsed() < super::WAIT, "SET waits forever");
        h.ui_frame();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(h.app.set.recording.is_none());
    assert!(matches!(h.app.set.last, Some(Err(_))));
}

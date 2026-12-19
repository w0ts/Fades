//! The audio device's calls run on a worker: a call that never returns must
//! not freeze the screen, nor queue up behind itself.

use super::*;
use crate::audio_watch::Done;
use fades_engine::{Command, DeckCommand, Engine};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

fn two_devices() -> Vec<String> {
    vec!["Speakers".to_owned(), "Interface".to_owned()]
}

fn fake_start(_: &fades_engine::Config) -> crate::audio_watch::Started {
    (Ok(Engine::offline(44_100).0), false)
}

/// A harness whose audio is gone and whose device calls are fakes.
fn lost_audio(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.engine = Err("Device disconnected".into());
    h.app.audio_missing = true;
    h.app.audio_device.list = two_devices;
    h.app.audio_device.start = fake_start;
    h
}

/// How long a test waits for what the worker does: generous, for a busy
/// machine; the wait ends as soon as it is done.
const PATIENCE: Duration = Duration::from_secs(30);

/// Rounds until [`PATIENCE`] runs out.
fn patience() -> impl Iterator<Item = ()> {
    let until = Instant::now() + PATIENCE;
    std::iter::from_fn(move || (Instant::now() < until).then_some(()))
}

fn due(h: &mut Harness) {
    h.app.audio_device.checked = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
}

#[test]
fn the_device_coming_back_restarts_the_audio_without_the_ui_waiting() {
    let mut h = lost_audio("audio-back");
    let started = Instant::now();
    for () in patience() {
        due(&mut h);
        let call = Instant::now();
        h.app.watch_audio(&h.ctx);
        assert!(
            // A call that waited would wait for good: well under that
            // even on a busy machine.
            call.elapsed() < Duration::from_secs(2),
            "watching the audio never waits"
        );
        if h.app.engine.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        h.app.engine.is_ok(),
        "restarted after {:?}",
        started.elapsed()
    );
    assert!(!h.app.audio_missing, "the device is no longer missing");
    // Applied once: nothing is left out or waiting.
    assert!(!h.app.audio_device.worker.busy());
    assert!(h.app.audio_device.restart_waits.is_none());
}

#[test]
fn a_call_that_never_returns_keeps_the_audio_lost_and_queues_nothing() {
    let mut h = lost_audio("audio-stuck");
    let (release, blocked) = sync_channel::<()>(0);
    assert!(h.app.audio_device.worker.submit("a stuck call", move || {
        let _ = blocked.recv();
        Done::Present(false)
    }));
    let started = Instant::now();
    for _ in 0..20 {
        due(&mut h);
        h.app.watch_audio(&h.ctx);
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "twenty frames, none waited"
    );
    assert!(h.app.engine.is_err(), "still lost");
    assert!(h.app.audio_device.worker.busy(), "one call out, no more");
    // A change of the device asked meanwhile waits its turn.
    h.app.change_audio();
    assert_eq!(
        h.app.audio_device.restart_waits,
        Some(crate::audio_watch::Origin::Change)
    );
    release.send(()).unwrap();
    for () in patience() {
        due(&mut h);
        h.app.watch_audio(&h.ctx);
        if h.app.engine.is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the audio did not come back once the call returned");
}

/// A driver's bug in the middle of a restart: the audio stays lost and is
/// tried again, instead of the worker staying busy for good.
#[test]
fn a_restart_that_panics_is_tried_again() {
    fn panics(_: &fades_engine::Config) -> crate::audio_watch::Started {
        panic!("a driver's bug")
    }
    let mut h = lost_audio("audio-panic");
    h.app.audio_device.start = panics;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    for () in patience() {
        h.app.watch_audio(&h.ctx);
        if !h.app.audio_device.worker.busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(h.app.audio_missing, "looked at again");
    assert_ne!(
        h.app.engine.as_ref().err().unwrap(),
        crate::app::settings::RESTARTING
    );
    h.app.audio_device.start = fake_start;
    for () in patience() {
        h.app.audio_device.checked = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        h.app.watch_audio(&h.ctx);
        if h.app.engine.is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the audio did not come back after the failed call");
}

#[test]
fn a_device_still_missing_changes_nothing() {
    let mut h = lost_audio("audio-missing");
    h.app.settings.device = Some("Not Plugged In".into());
    for _ in 0..20 {
        due(&mut h);
        h.app.watch_audio(&h.ctx);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(h.app.engine.is_err());
    assert!(h.app.audio_missing);
}

#[test]
fn changing_the_device_of_a_running_engine_waits_for_a_busy_worker() {
    let mut h = Harness::new("audio-change-busy");
    let (release, blocked) = sync_channel::<()>(0);
    assert!(h.app.audio_device.worker.submit("a stuck call", move || {
        let _ = blocked.recv();
        Done::Present(false)
    }));
    h.app.change_audio();
    assert!(h.app.audio_device.change_waits);
    release.send(()).unwrap();
    for () in patience() {
        h.app.watch_audio(&h.ctx);
        if !h.app.audio_device.change_waits && !h.app.audio_device.worker.busy() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the change was never taken up");
}

/// The renderers of the engines `renewed_start` made, by the device each
/// was asked for: each test names its own device, so tests running at the
/// same time never take each other's (a test hands its renderer to the
/// harness, which renders it).
static RENEWED: std::sync::Mutex<Vec<(String, fades_engine::Renderer)>> =
    std::sync::Mutex::new(Vec::new());

/// The devices of the tests that restart the audio with `renewed_start`.
const KEEP: &str = "audio-keep";
const KEEP_FAILED: &str = "audio-keep-failed";
const KEEP_PLAYING: &str = "audio-keep-playing";
const RECORDING: &str = "audio-keep-recording";
const KEEP_LIVE_STEMS: &str = "audio-keep-live-stems";
const GAP_SHORT: &str = "audio-gap-short";
const GAP_LONG: &str = "audio-gap-long";

fn keep_devices() -> Vec<String> {
    vec![KEEP.to_owned(), KEEP_FAILED.to_owned()]
}

fn renewed_start(config: &fades_engine::Config) -> crate::audio_watch::Started {
    let (engine, renderer) = Engine::offline(48_000);
    let device = config.device.clone().expect("a test's own device");
    RENEWED.lock().unwrap().push((device, renderer));
    (Ok(engine), false)
}

/// The renderer of the engine `renewed_start` made for `device`.
fn renewed(device: &str) -> fades_engine::Renderer {
    let mut made = RENEWED.lock().unwrap();
    let at = made
        .iter()
        .position(|(d, _)| d == device)
        .expect("a new engine");
    made.remove(at).1
}

fn unplugged_start(_: &fades_engine::Config) -> crate::audio_watch::Started {
    (Err("no audio output device available".into()), true)
}

/// A harness with a track on deck A, decoded, paused at 5 s with a loop.
fn deck_at_five(name: &str) -> (Harness, i64) {
    let mut h = Harness::new(name);
    let id = super::cues::loaded(&mut h);
    h.until("the whole track is on the deck", |app| {
        app.decks[0].audio().is_some()
    });
    h.app.outbox.extend([
        Command::Deck(0, DeckCommand::Seek { seconds: 5.0 }),
        Command::Deck(0, DeckCommand::SetTempo(1.04)),
    ]);
    h.until_engine("the deck is at 5 s", |s| {
        (s.decks[0].position_s - 5.0).abs() < 0.2 && (s.decks[0].tempo - 1.04).abs() < 1e-6
    });
    (h, id)
}

fn wait_for_restart(h: &mut Harness) {
    h.until("the audio restarted", |app| {
        !app.audio_device.worker.busy() && app.engine.as_ref().is_ok_and(|_| true)
    });
}

#[test]
fn restarting_the_audio_keeps_the_decks_loaded_where_they_were() {
    let (mut h, id) = deck_at_five(KEEP);
    h.app.settings.device = Some(KEEP.to_owned());
    h.app.audio_device.start = renewed_start;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    assert!(h.app.engine.is_err(), "restarting");
    assert_eq!(
        h.app.decks[0].track_id(),
        Some(id),
        "the view keeps its track while the audio restarts"
    );
    h.until("the new engine is there", |app| app.engine.is_ok());
    *h.renderer = renewed(KEEP);
    assert_eq!(h.app.decks[0].track_id(), Some(id));
    h.until_engine("the new engine has the track back, at its tempo", |s| {
        s.decks[0].loaded
            && (s.decks[0].position_s - 5.0).abs() < 0.2
            && (s.decks[0].tempo - 1.04).abs() < 1e-6
    });
    let state = h.app.engine_state().decks[0];
    assert!(!state.playing, "paused: nothing starts by itself");
    assert!(
        (state.tempo - 1.04).abs() < 1e-6,
        "the tempo is kept: {} {:?}",
        state.tempo,
        h.app.engine_state().sync
    );
    assert!(h.app.audio_device.kept.states.is_none(), "handed over");
}

/// The sound card went and the speaker runs at another rate, while deck A's
/// stems were being separated: the deck comes back with its track, the stems
/// made so far and the separation going on.
#[test]
fn restarting_the_audio_keeps_a_deck_whose_stems_are_still_being_made() {
    let mut h = Harness::new(KEEP_LIVE_STEMS);
    let growing = super::live_stems_move::deck_with_live_stems(&mut h);
    let id = h.app.decks[0].track_id();
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::Seek { seconds: 2.0 }));
    h.until_engine("the deck is at 2 s", |s| {
        (s.decks[0].position_s - 2.0).abs() < 0.2
    });
    h.app.settings.device = Some(KEEP_LIVE_STEMS.to_owned());
    h.app.audio_device.start = renewed_start;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    h.until("the new engine is there", |app| app.engine.is_ok());
    *h.renderer = renewed(KEEP_LIVE_STEMS);
    assert_eq!(h.app.decks[0].track_id(), id, "the deck is not empty");
    h.until_engine("the new engine has the track and its stems back", |s| {
        let a = &s.decks[0];
        a.loaded && a.stems && (a.position_s - 2.0).abs() < 0.2
    });
    assert!(!h.app.engine_state().decks[0].playing);
    h.frame();
    let same =
        |g: Option<&std::sync::Arc<_>>| g.is_some_and(|g| std::sync::Arc::ptr_eq(g, &growing));
    assert!(same(h.app.decks[0].growing()), "the deck shows them");
    let separated = h.app.browser.stem_jobs().live_growing(0);
    assert!(same(separated.as_ref()), "and the separation goes on");
}

/// The device let go of came back at another rate (other headphones): the
/// engine starts anew, and the deck whose start asked for it plays on from
/// where it stood.
#[test]
fn a_start_that_needs_a_new_engine_is_not_lost() {
    let (mut h, id) = deck_at_five(KEEP_PLAYING);
    h.app.settings.device = Some(KEEP_PLAYING.to_owned());
    h.app.audio_device.start = renewed_start;
    h.app.outbox.push(Command::Deck(0, DeckCommand::TogglePlay));
    h.until_engine("started", |s| s.decks[0].playing);
    h.app.restart_audio(crate::audio_watch::Origin::Rest);
    h.until("the new engine is there", |app| app.engine.is_ok());
    *h.renderer = renewed(KEEP_PLAYING);
    h.until_engine("it plays on the new engine", |s| s.decks[0].playing);
    assert_eq!(h.app.decks[0].track_id(), Some(id));
    let at = h.app.engine_state().decks[0].position_s;
    assert!((4.9..7.0).contains(&at), "from where it stood: {at}");
}

/// The sound card went while two synced decks played, and its return needs a
/// new engine (the iPad's speaker runs at another rate): they play on, the
/// second still synced to the first.
#[test]
fn the_decks_play_on_after_a_short_gap_still_in_sync() {
    let (mut h, id) = deck_at_five(GAP_SHORT);
    load_steady(&mut h, 1, "second.wav");
    h.until("the second track is whole", |app| {
        app.decks[1].audio().is_some()
    });
    h.app.outbox.extend([
        Command::Sync(fades_engine::SyncCommand::SetMaster(Some(0))),
        Command::Sync(fades_engine::SyncCommand::SetSync(1, true)),
        Command::Sync(fades_engine::SyncCommand::SetSync(2, false)),
        Command::Deck(0, DeckCommand::Play),
        Command::Deck(1, DeckCommand::Play),
    ]);
    h.until_engine("both play", |s| s.decks[0].playing && s.decks[1].playing);
    // Turned while it plays: the start itself took it to the track's own.
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::SetTempo(1.03)));
    h.until_engine("at the new tempo", |s| {
        (s.decks[0].tempo - 1.03).abs() < 1e-6
    });
    let before = h.app.engine_state();
    h.app.settings.device = Some(GAP_SHORT.to_owned());
    h.app.audio_device.start = unplugged_start;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    h.until("no device", |app| {
        !app.audio_device.worker.busy() && app.audio_missing
    });
    let stood = h.app.audio_device.kept.states.expect("kept")[0].position_s;
    h.app.idle.advance(Duration::from_secs(10));
    h.ui_frame();
    h.app.audio_device.start = renewed_start;
    h.app.restart_audio(crate::audio_watch::Origin::Watch);
    h.until("the new engine is there", |app| app.engine.is_ok());
    *h.renderer = renewed(GAP_SHORT);
    h.until_engine("both play on", |s| s.decks[0].playing && s.decks[1].playing);
    for _ in 0..10 {
        h.frame();
    }
    assert_eq!(h.app.audio_device.kept.own_tempo_waits, 0, "as set again");
    let state = h.app.engine_state();
    assert_eq!(h.app.decks[0].track_id(), Some(id));
    let on = state.decks[0].position_s - stood;
    assert!((0.0..1.0).contains(&on), "from where it stood: {on}");
    let tempos = |s: &fades_engine::EngineState| [s.decks[0].tempo, s.decks[1].tempo];
    for (was, is) in tempos(&before).into_iter().zip(tempos(&state)) {
        assert!(
            (was - is).abs() < 1e-3,
            "{:?} {:?} / {:?} {:?}",
            tempos(&before),
            before.sync,
            tempos(&state),
            state.sync
        );
    }
    assert_eq!(state.sync.synced, before.sync.synced);
    assert!(state.sync.synced[1] && !state.sync.synced[2]);
    assert_eq!(state.sync.master, Some(0));
}

/// Gone for longer, what played is paused: on a new engine, and on the one
/// that only waits for its stream.
#[test]
fn after_a_long_gap_the_decks_are_paused() {
    let (mut h, id) = deck_at_five(GAP_LONG);
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.until_engine("it plays", |s| s.decks[0].playing);
    h.app.settings.device = Some(GAP_LONG.to_owned());
    h.app.audio_device.start = unplugged_start;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    h.until("no device", |app| {
        !app.audio_device.worker.busy() && app.audio_missing
    });
    h.app.idle.advance(crate::audio_watch::gap::RESUME_WITHIN);
    h.ui_frame();
    h.app.audio_device.start = renewed_start;
    h.app.restart_audio(crate::audio_watch::Origin::Watch);
    h.until("the new engine is there", |app| app.engine.is_ok());
    *h.renderer = renewed(GAP_LONG);
    h.until_engine("the track is back", |s| s.decks[0].loaded);
    for _ in 0..10 {
        h.frame();
    }
    assert!(!h.app.engine_state().decks[0].playing, "paused");
    assert_eq!(h.app.decks[0].track_id(), Some(id));

    // The same engine, its stream gone.
    h.app.audio_device.list = Vec::new;
    h.app.engine = Ok(Engine::offline_lost(RATE));
    load_steady(&mut h, 0, "a.wav");
    h.until_engine("loaded", |s| s.decks[0].loaded);
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.until_engine("started", |s| s.decks[0].playing);
    h.app.idle.advance(Duration::from_secs(5));
    h.ui_frame();
    h.ui_frame();
    assert!(h.app.engine_state().decks[0].playing, "a short gap");
    h.app.idle.advance(crate::audio_watch::gap::RESUME_WITHIN);
    h.until_engine("a long one", |s| !s.decks[0].playing);
}

#[test]
fn a_start_that_fails_unloads_nothing_and_the_next_one_brings_the_decks_back() {
    let (mut h, id) = deck_at_five(KEEP_FAILED);
    h.app.settings.device = Some(KEEP_FAILED.to_owned());
    h.app.audio_device.start = unplugged_start;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    h.until("the start answered", |app| {
        !app.audio_device.worker.busy() && app.engine.as_ref().is_err_and(|e| e != "restarting")
    });
    assert_eq!(h.app.decks[0].track_id(), Some(id), "still loaded");
    assert!(h.app.audio_device.kept.states.is_some(), "state kept");
    assert!(
        h.app.audio_device.failures > 0,
        "the next look waits longer"
    );
    // The device is back.
    h.app.audio_device.start = renewed_start;
    h.app.audio_device.list = keep_devices;
    h.app.audio_device.failures = 0;
    for () in patience() {
        due(&mut h);
        h.frame();
        if h.app.engine.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    wait_for_restart(&mut h);
    *h.renderer = renewed(KEEP_FAILED);
    h.until_engine("the track is back where it was", |s| {
        s.decks[0].loaded && (s.decks[0].position_s - 5.0).abs() < 0.2
    });
}

/// A track of steady sound loaded on `deck` through the library.
fn load_steady(h: &mut Harness, deck: usize, name: &str) {
    let samples = vec![6000i16; 2 * (RATE * 20) as usize];
    let file = write_wav(&h.dir, name, &samples);
    let id = h.app.browser.add_files(&[file])[0];
    h.app.load_from_library(deck, id);
    h.until("the deck is asked to load", |app| {
        app.decks[deck].track_id() == Some(id)
    });
}

#[test]
fn a_track_loaded_while_the_device_is_lost_reaches_the_engine() {
    let mut h = Harness::new("lost-load");
    h.app.engine = Ok(Engine::offline_lost(RATE));
    // No device to come back, whatever this machine has: a slow load must not
    // let the watch reopen the stream before the assertion.
    h.app.audio_device.list = Vec::new;
    load_steady(&mut h, 0, "a.wav");
    load_steady(&mut h, 1, "b.wav");
    h.until_engine("the engine holds both tracks", |state| {
        state.decks[0].loaded && state.decks[1].loaded
    });
    assert!(h.app.backlog.is_empty(), "nothing waits for room");
    assert!(
        h.app.engine.as_ref().unwrap().lost(),
        "the device is still gone"
    );
}

#[test]
fn a_load_refused_by_a_full_queue_is_kept_and_sent_when_there_is_room() {
    let mut h = Harness::new("full-queue-load");
    let (engine, mut renderer) = Engine::offline(RATE);
    h.app.engine = Ok(engine);
    // Fill the queue the way a stuck engine would leave it.
    let sender = h.app.engine.as_mut().unwrap().controller().command_sender();
    while sender.send(Command::DeckTick(0, false)).is_ok() {}
    load_steady(&mut h, 0, "c.wav");
    h.until("the load waits in the app", |app| {
        app.backlog
            .iter()
            .any(|(_, c)| crate::command_backlog::is_load(c))
    });
    let mut out = vec![0.0; 2 * 512];
    let start = Instant::now();
    while !h.app.engine_state().decks[0].loaded {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the load never landed"
        );
        renderer.render(&mut out, 2, None);
        h.frame();
    }
    assert!(
        h.app.backlog.is_empty(),
        "the load went once there was room"
    );
}

/// What is wrong stays on screen while Fades tries again by itself; asked
/// by hand it says that it starts.
#[test]
fn the_trouble_stays_in_view_while_the_audio_is_tried_again() {
    fn no_answer(_: &fades_engine::Config) -> crate::audio_watch::Started {
        (Err("The sound output does not answer.".into()), true)
    }
    let mut h = lost_audio("audio-trouble");
    h.app.audio_device.start = no_answer;
    h.app.restart_audio(crate::audio_watch::Origin::Watch);
    assert_eq!(h.app.engine.as_ref().err().unwrap(), "Device disconnected");
    for () in patience() {
        h.app.watch_audio(&h.ctx);
        if !h.app.audio_device.worker.busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(h.app.audio_missing, "looked at again later");
    assert_eq!(
        h.app.engine.as_ref().err().unwrap(),
        "The sound output does not answer."
    );
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    let shown = h.app.engine.as_ref().err().unwrap();
    assert_eq!(shown, crate::app::settings::RESTARTING);
}

#[test]
fn a_recording_goes_on_in_a_new_file_after_the_audio_restarted() {
    let mut h = Harness::new(RECORDING);
    h.app.settings.device = Some(RECORDING.to_owned());
    h.app.audio_device.start = renewed_start;
    h.app.toggle_recording();
    let first = h.app.recorder.status().file;
    h.app.restart_audio(crate::audio_watch::Origin::Change);
    assert!(!h.app.recorder.recording(), "the first file is closed");
    h.until("the new engine is there", |app| app.engine.is_ok());
    *h.renderer = renewed(RECORDING);
    assert!(h.app.recorder.recording(), "recording again");
    assert_ne!(h.app.recorder.status().file, first, "in a file of its own");
    h.app.finish_recording();
}

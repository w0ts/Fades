//! An Overbridge deck and the master clock: it can be made master, its
//! tempo fader then sets the clock's tempo and a synced track deck follows
//! it; its SYNC stays on whatever asks; "keep playing" is kept per box and
//! reaches the engine's deck; SYNC pressed while the box plays resyncs it,
//! from the screen or a controller. No test touches a real box.

use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::dn2_lead::OthersStop;
use fades_engine::{Command, DeckCommand, SyncCommand};

use super::dvs_tempo::load_track;
use std::sync::{Arc, Mutex};

use fades_control::Action;

use super::cues::click;
use super::learn_mode::{controls, target};
use super::{Harness, RATE};
use crate::dn2::Runtime;
use crate::dn2::box_settings::{self, BoxSettings};
use crate::status::DeckType;

/// A box whose tracks are silent.
struct Silent {
    pos: u64,
}

impl FrameSource for Silent {
    fn available(&self) -> u64 {
        // always above the fill target, never more than the ring holds
        8_000
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let n = max.min(out.len() / CHANNELS);
        out[..n * CHANNELS].fill(0.0);
        self.pos += n as u64;
        n
    }
    fn skip(&mut self, frames: u64) -> u64 {
        self.pos += frames;
        frames
    }
}

/// The box's clock follower: what it is told goes nowhere.
struct Nowhere;

impl SyncSink for Nowhere {
    fn push(&self, _: &Segment) {}
    fn report(&self) -> Report {
        Report::default()
    }
}

/// The box's clock follower that writes down what it is told.
#[derive(Clone, Default)]
struct Told(Arc<Mutex<Vec<Segment>>>);

impl SyncSink for Told {
    fn push(&self, s: &Segment) {
        self.0.lock().unwrap().push(*s);
    }
    fn report(&self) -> Report {
        Report::default()
    }
}

impl Told {
    /// The runs told since the last look (a block's own and one announced
    /// ahead), each once, in their order.
    fn runs(&self) -> Vec<u64> {
        let mut runs: Vec<u64> = std::mem::take(&mut *self.0.lock().unwrap())
            .iter()
            .map(|s| s.run)
            .collect();
        runs.sort_unstable();
        runs.dedup();
        runs
    }
}

/// Deck A a track deck at 124 BPM, deck B a playing Digitone II that
/// follows the clock.
fn decks(name: &str) -> Harness {
    decks_told(name, Box::new(Nowhere))
}

fn decks_told(name: &str, sink: Box<dyn SyncSink + Send>) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    load_track(&mut h, 0, "a", 124.0);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    let deck = Dn2Deck::new(
        Box::new(Silent { pos: 0 }),
        Some(sink),
        f64::from(RATE),
        512,
        4096,
        1,
    );
    h.app.outbox.push(Command::Dn2(1, Some(Box::new(deck))));
    h.app.outbox.push(Command::Deck(1, DeckCommand::TogglePlay));
    h.frame();
    h
}

fn frames(h: &mut Harness, n: usize) {
    for _ in 0..n {
        h.frame();
    }
}

/// The box playing alone, master with the track deck stopped: its
/// recorded waveform scrolls, so the screen draws at its refresh, not at
/// the idle pace of ten frames a second (the User, 2026-12-22: "the
/// waveform is not smooth when the overbridge deck is master").
#[test]
fn a_box_playing_alone_keeps_the_screen_drawing_at_its_refresh() {
    let mut h = decks("overbridge-alone-moves");
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(1))));
    frames(&mut h, 10);
    let state = h.app.engine_state();
    assert!(h.app.dn2.playing[1], "the box plays");
    assert!(
        !state.decks.iter().any(|d| d.playing),
        "no engine deck says it plays"
    );
    assert!(h.app.something_moves(&state), "the box's waveform moves");
    h.app.outbox.push(Command::Deck(1, DeckCommand::TogglePlay));
    frames(&mut h, 10);
    let state = h.app.engine_state();
    assert!(!h.app.dn2.playing[1], "the box stopped");
    assert!(!h.app.something_moves(&state), "nothing moves");
}

/// The box's waveform as a loop of bars that stands still (the User,
/// 2026-12-22): its playhead stands where the master clock is in the
/// loop's bars, its two parts fill the loop, and LOOP and the length are
/// kept with the box's view.
#[test]
fn the_box_s_loop_view_stands_on_the_master_clock_s_bars() {
    let mut h = decks("overbridge-loop-view");
    h.app.settings.live_input.boxes[1] = crate::live_input::DeckInput {
        looped: true,
        loop_bars: 1,
        ..crate::live_input::DeckInput::default()
    };
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(1))));
    let mut checked = 0;
    for _ in 0..120 {
        h.frame();
        let state = h.app.engine_state();
        let view = h.app.decks[1].live_view.as_deref().expect("the box's view");
        let Some(looped) = view.looped() else {
            continue;
        };
        checked += 1;
        assert!(view.settings.looped && view.settings.loop_bars == 1);
        let in_bar = state.sync.clock_beat.rem_euclid(4.0) / 4.0;
        // One bar: the playhead is the clock's beat within its bar at the
        // drawn end (which leads or lags the newest sound a little).
        let rec = view.recording().expect("recording");
        let head = view.recorded_head().expect("head");
        let ahead = (head - rec.end_s()) * state.sync.clock_bpm / 60.0;
        let off = ((looped.playhead - in_bar + 0.5).rem_euclid(1.0) - 0.5) * 4.0;
        // After the beat clock settled (a tenth of the way a frame).
        assert!(
            checked < 30 || (off - ahead).abs() < 0.01,
            "frame {checked}: {off} beats off, {ahead} ahead"
        );
        let bar_s = 4.0 * 60.0 / state.sync.clock_bpm;
        let whole = looped.this_pass.1 - looped.last_pass.0;
        assert!((whole - bar_s).abs() < 1e-9, "{whole} for a bar of {bar_s}");
        assert!((looped.this_pass.0 - looped.last_pass.1).abs() < 1e-9);
    }
    assert!(checked > 50, "the loop drew: {checked}");
    h.ui_frame();
    let mut view = h.app.decks[1].live_view.take().expect("the box's view");
    view.edit(crate::live_input::DeckInput {
        looped: false,
        ..view.settings
    });
    h.app.decks[1].live_view = Some(view);
    frames(&mut h, 2);
    let saved = h.app.settings.live_input.boxes[1];
    assert!(!saved.looped && saved.loop_bars == 1, "kept: {saved:?}");
    assert_eq!(
        h.app.decks[1]
            .live_view
            .as_deref()
            .and_then(|v| v.looped().filter(|_| v.settings.looped)),
        None,
        "scrolling again"
    );
}

#[test]
fn an_overbridge_deck_leads_at_its_fader_s_tempo_and_a_track_deck_follows() {
    let mut h = decks("overbridge-master");
    assert!(h.app.dn2.playing[1]);
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(1))));
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    frames(&mut h, 10);
    let state = h.app.engine_state();
    assert_eq!(state.sync.master, Some(1), "the box's deck leads");
    let start = state.sync.clock_bpm;
    h.app
        .outbox
        .push(Command::Deck(1, DeckCommand::SetTempo(1.05)));
    frames(&mut h, 60);
    let state = h.app.engine_state();
    let want = start * 1.05;
    assert!(
        (state.sync.clock_bpm - want).abs() < 0.01,
        "its fader sets the clock: {} for {want}",
        state.sync.clock_bpm
    );
    let bpm = state.decks[0].effective_bpm().unwrap();
    assert!((bpm - want).abs() < 0.2, "the track deck follows: {bpm}");
}

#[test]
fn an_overbridge_deck_s_sync_stays_on_and_shows_so() {
    let mut h = decks("overbridge-sync");
    for command in [SyncCommand::SetSync(1, false), SyncCommand::TempoSync(1)] {
        h.app.outbox.push(Command::Sync(command));
        h.frame();
        assert!(h.app.engine_state().sync.synced[1], "{command:?}");
    }
    let look = h.app.decks[1].dn2.look.is_some();
    assert_eq!(
        crate::dn2::master::sync_forced(look),
        Some(crate::toolkit::Lit::On),
        "SYNC shows on"
    );
}

#[test]
fn keep_playing_is_kept_for_the_box_and_reaches_the_engine_s_deck() {
    let mut h = decks("overbridge-keep");
    let others_stop = |h: &Harness| h.app.dn2.tuning(1).unwrap().others_stop;
    assert_eq!(others_stop(&h), OthersStop::Stop, "as before");
    let keep = BoxSettings {
        keep_playing: true,
        ..BoxSettings::default()
    };
    h.app
        .handle_deck_events(vec![crate::deck_view::DeckEvent::OverbridgeSettings {
            deck: 1,
            settings: keep,
        }]);
    h.frame();
    assert_eq!(others_stop(&h), OthersStop::KeepPlaying);
    let key = box_settings::key(&fades_dn2::usb::BoxId::digitone_ii());
    let text = h.app.settings.to_json().unwrap();
    let back: crate::prefs::Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(
        back.overbridge.get(&key),
        Some(&keep),
        "saved and read back"
    );
    // Playing alone, the box leads by itself; made master, the track deck
    // leads until it stops, and the box goes on and leads again.
    frames(&mut h, 4);
    assert_eq!(h.app.engine_state().sync.master, Some(1), "no other deck");
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(0))));
    frames(&mut h, 10);
    assert_eq!(h.app.engine_state().sync.master, Some(0));
    h.app.outbox.push(Command::Deck(0, DeckCommand::Pause));
    frames(&mut h, 10);
    assert_eq!(h.app.engine_state().sync.master, Some(1), "the box leads");
}

/// Deck B's box plays, deck A's track too; what the box's follower is told
/// is written down.
fn playing_box(name: &str) -> (Harness, Told) {
    let told = Told::default();
    let mut h = decks_told(name, Box::new(told.clone()));
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    frames(&mut h, 4);
    assert!(h.app.dn2.playing[1]);
    let runs = told.runs();
    assert!(runs.last().is_some_and(|r| *r != 0), "it plays: {runs:?}");
    (h, told)
}

/// The run the box plays now (one block more).
fn playing_run(h: &mut Harness, told: &Told) -> u64 {
    h.frame();
    let runs = told.runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    runs[0]
}

#[test]
fn sync_clicked_on_a_playing_overbridge_deck_resyncs_its_box() {
    let (mut h, told) = playing_box("overbridge-resync-click");
    h.app.controls = Some(crate::controls::Controls::detached_with(
        fades_control::MappingSet::default(),
    ));
    controls(&mut h).set_learning(true);
    frames(&mut h, 2);
    let sync = target(&h, Action::Sync { deck: 1 });
    controls(&mut h).set_learning(false);
    frames(&mut h, 2);
    let run = playing_run(&mut h, &told);
    click(&mut h, sync.center(), eframe::egui::PointerButton::Primary);
    frames(&mut h, 2);
    let runs = told.runs();
    assert_eq!(
        runs,
        [run, run + 1],
        "the pattern's top announced: {runs:?}"
    );
    assert!(h.app.engine_state().sync.synced[1], "SYNC stays on");
    assert!(h.app.dn2.playing[1], "the box plays on");
}

#[test]
fn sync_pressed_on_a_controller_resyncs_a_playing_box_master_or_not_and_does_nothing_to_a_stopped_one()
 {
    let (mut h, told) = playing_box("overbridge-resync-controller");
    let run = playing_run(&mut h, &told);
    h.press(Action::Sync { deck: 1 });
    frames(&mut h, 2);
    assert_eq!(told.runs(), [run, run + 1]);
    // the restart comes on its bar line, and the box plays that run on
    for _ in 0..400 {
        if told.runs() == [run + 1] {
            break;
        }
        h.frame();
    }
    // made the master, it restarts on the next bar of the clock it leads
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(1))));
    frames(&mut h, 4);
    assert_eq!(h.app.engine_state().sync.master, Some(1));
    let run = playing_run(&mut h, &told);
    h.press(Action::Sync { deck: 1 });
    frames(&mut h, 2);
    assert_eq!(told.runs(), [run, run + 1], "the master resyncs too");
    h.app.outbox.push(Command::Deck(1, DeckCommand::Pause));
    frames(&mut h, 2);
    told.runs();
    h.press(Action::Sync { deck: 1 });
    frames(&mut h, 2);
    assert_eq!(told.runs(), [0], "stopped: nothing starts");
    assert!(h.app.engine_state().sync.synced[1], "SYNC stays on");
}

/// The loop's red playhead shows only while the box plays (the User,
/// 2026-12-22): the box's view is told each frame.
#[test]
fn the_loop_s_playhead_knows_whether_the_box_plays() {
    let mut h = decks("overbridge-loop-playhead");
    frames(&mut h, 2);
    let playing = |h: &Harness| {
        h.app.decks[1]
            .live_view
            .as_deref()
            .expect("the box's view")
            .box_playing
    };
    assert_eq!(playing(&h), h.app.dn2.playing[1]);
    h.app.dn2.playing[1] = !h.app.dn2.playing[1];
    h.frame();
    assert_eq!(playing(&h), h.app.dn2.playing[1], "follows it");
}

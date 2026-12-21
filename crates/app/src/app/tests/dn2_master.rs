//! An Overbridge deck and the master clock: it can be made master, its
//! tempo fader then sets the clock's tempo and a synced track deck follows
//! it; its SYNC stays on whatever asks; "keep playing" is kept per box and
//! reaches the engine's deck. No test touches a real box.

use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::dn2_lead::OthersStop;
use fades_engine::{Command, DeckCommand, SyncCommand};

use super::dvs_tempo::load_track;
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
        1_000_000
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

/// Deck A a track deck at 124 BPM, deck B a playing Digitone II that
/// follows the clock.
fn decks(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    load_track(&mut h, 0, "a", 124.0);
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Overbridge, &state);
    h.frame();
    let sink = Box::new(Nowhere) as Box<dyn SyncSink + Send>;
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

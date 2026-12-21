//! An Overbridge deck and the master clock in the engine: with "keep
//! playing" the box runs on when the master deck stops, and leads the
//! clock; without it, it stops with the master. Made master by hand, its
//! channel's tempo fader sets the clock's tempo and a track deck syncs to
//! it.

use std::sync::{Arc, Mutex};

use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_dn2::ring::{CHANNELS, FrameSource};

use crate::dn2_deck::{Dn2Deck, Tuning};
use crate::dn2_lead::OthersStop;
use crate::{Command, Controller, DeckCommand, Grid, Renderer, SyncCommand, Track, channel};

const RATE: u32 = 48_000;

/// A box whose tracks are all silent.
struct Silent {
    pos: u64,
}

impl FrameSource for Silent {
    fn available(&self) -> u64 {
        100_000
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

/// The last segment the box was told.
#[derive(Default, Clone)]
struct Last(Arc<Mutex<Option<Segment>>>);

impl SyncSink for Last {
    fn push(&self, s: &Segment) {
        *self.0.lock().unwrap() = Some(*s);
    }
    fn report(&self) -> Report {
        Report::default()
    }
}

impl Last {
    fn runs(&self) -> bool {
        self.0.lock().unwrap().is_some_and(|s| s.run != 0)
    }
    fn tempo(&self) -> f64 {
        self.0
            .lock()
            .unwrap()
            .map_or(0.0, |s| f64::from(s.tempo120) / 120.0)
    }
}

/// A track deck 0 playing at 124 BPM and a playing box on channel 1.
fn setup(keep_playing: bool) -> (Renderer, Controller, Last) {
    let (mut r, mut c) = channel(RATE);
    let track = Arc::new(Track::from_stereo(RATE, vec![0.1; 2 * RATE as usize * 30]));
    for command in [
        Command::Deck(0, DeckCommand::Load(track)),
        Command::Deck(0, DeckCommand::SetGrid(Some(Grid::new(124.0, 0.0)))),
        Command::Deck(0, DeckCommand::Play),
    ] {
        c.send(command).unwrap();
    }
    let last = Last::default();
    let sink = Box::new(last.clone()) as Box<dyn SyncSink + Send>;
    let mut deck = Dn2Deck::new(
        Box::new(Silent { pos: 0 }),
        Some(sink),
        48_000.0,
        256,
        4096,
        1,
    );
    deck.set_playing(true);
    deck.set_tuning(Tuning {
        others_stop: OthersStop::of(keep_playing),
        ..Tuning::default()
    });
    r.set_dn2(1, Some(Box::new(deck)));
    blocks(&mut r, 40);
    (r, c, last)
}

fn blocks(r: &mut Renderer, n: usize) {
    let mut out = vec![0.0; 2 * 256];
    for _ in 0..n {
        r.render(&mut out, 2, None);
    }
}

#[test]
fn with_keep_playing_the_box_runs_on_and_leads_when_the_master_stops() {
    let (mut r, mut c, last) = setup(true);
    assert_eq!(c.state().sync.master, Some(0), "the track deck leads");
    assert!(last.runs());
    assert!((last.tempo() - 124.0).abs() < 0.01, "{}", last.tempo());
    c.send(Command::Deck(0, DeckCommand::Pause)).unwrap();
    blocks(&mut r, 40);
    let sync = c.state().sync;
    assert_eq!(sync.master, Some(1), "the box leads");
    assert!(last.runs(), "and runs on");
    assert!((sync.clock_bpm - 124.0).abs() < 0.01, "at the tempo it had");
    let before = sync.clock_beat;
    blocks(&mut r, 10);
    assert!(c.state().sync.clock_beat > before, "the clock moves");
}

#[test]
fn without_keep_playing_the_box_stops_with_the_master_and_starts_with_it() {
    let (mut r, mut c, last) = setup(false);
    assert!(last.runs());
    c.send(Command::Deck(0, DeckCommand::Pause)).unwrap();
    blocks(&mut r, 40);
    assert_eq!(
        c.state().sync.master,
        Some(0),
        "the stopped deck stays master"
    );
    assert!(!last.runs(), "the box stops with it");
    c.send(Command::Deck(0, DeckCommand::Play)).unwrap();
    blocks(&mut r, 4);
    assert!(last.runs(), "and starts with it");
}

#[test]
fn made_master_its_fader_sets_the_clock_and_a_track_deck_follows() {
    let (mut r, mut c, last) = setup(false);
    c.send(Command::Sync(SyncCommand::SetMaster(Some(1))))
        .unwrap();
    blocks(&mut r, 4);
    assert_eq!(c.state().sync.master, Some(1));
    assert!((c.state().sync.clock_bpm - 124.0).abs() < 0.01, "seamless");
    c.send(Command::Deck(1, DeckCommand::SetTempo(1.05)))
        .unwrap();
    blocks(&mut r, 40);
    let state = c.state();
    let want = 124.0 * 1.05;
    assert!(
        (state.sync.clock_bpm - want).abs() < 0.01,
        "{}",
        state.sync.clock_bpm
    );
    assert!(
        (last.tempo() - want).abs() < 0.01,
        "the box follows its deck"
    );
    let bpm = state.decks[0].effective_bpm().unwrap();
    assert!((bpm - want).abs() < 0.2, "the track deck syncs: {bpm}");
    c.send(Command::Sync(SyncCommand::SetMaster(Some(0))))
        .unwrap();
    blocks(&mut r, 4);
    let state = c.state();
    assert_eq!(state.sync.master, Some(0));
    assert_eq!(state.decks[1].tempo, 1.0, "following, its fader rests");
}

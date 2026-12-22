//! An Overbridge deck that has to start its pattern again because the
//! master clock moved: the log names what moved it. Here the master track
//! deck stops while another deck plays elsewhere in its track, unsynced:
//! the auto master hands over and the clock takes that deck's beat,
//! hundreds of beats away. No test touches a real box.

use std::sync::{Arc, Mutex};

use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::dn2_watch::Dn2Watch;
use fades_engine::{Command, DeckCommand, SyncCommand};

use super::dvs_tempo::load_track;
use super::{Harness, RATE};
use crate::dn2::Runtime;
use crate::dn2::watch_log;
use crate::status::DeckType;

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

#[test]
fn a_box_started_again_by_a_master_hand_over_names_both_decks() {
    let mut h = Harness::new("dn2-clock-cause");
    h.app.dn2 = Runtime::detached(true);
    load_track(&mut h, 0, "a", 120.0);
    load_track(&mut h, 1, "b", 120.0);
    let state = h.app.engine_state();
    h.app.set_deck_type(3, DeckType::Overbridge, &state);
    h.frame();
    let watch = Arc::new(Dn2Watch::default());
    let deck = Dn2Deck::new(
        Box::new(Silent { pos: 0 }),
        Some(Box::new(Told::default())),
        f64::from(RATE),
        512,
        4096,
        1,
    )
    .with_watch(watch.clone());
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetSync(1, false)));
    h.app.outbox.push(Command::Dn2(3, Some(Box::new(deck))));
    h.app.outbox.push(Command::Deck(3, DeckCommand::TogglePlay));
    h.app.outbox.push(Command::Deck(0, DeckCommand::Play));
    for _ in 0..20 {
        h.frame();
    }
    h.app
        .outbox
        .push(Command::Deck(1, DeckCommand::Seek { seconds: 7.3 }));
    h.app.outbox.push(Command::Deck(1, DeckCommand::Play));
    for _ in 0..200 {
        h.frame();
    }
    let state = h.app.engine_state();
    assert_eq!(state.sync.master, Some(0), "A started first and leads");
    let before = watch.counts();
    h.app.outbox.push(Command::Deck(0, DeckCommand::Pause));
    for _ in 0..40 {
        h.frame();
    }
    let state = h.app.engine_state();
    assert_eq!(
        state.sync.master,
        Some(1),
        "the auto master hands over to B"
    );
    let now = watch.counts();
    assert_eq!(now.new_runs, before.new_runs + 1, "{now:?}");
    assert!(now.last_gap.abs() > 4.0, "B plays elsewhere: {now:?}");
    let seen = |counts| watch_log::Seen {
        counts,
        ..watch_log::Seen::default()
    };
    let lines = watch_log::lines(&seen(before), &seen(now), f64::from(RATE));
    let line = lines
        .iter()
        .find(|l| l.text.contains("started again"))
        .expect("a new run is logged");
    assert!(
        line.text
            .ends_with("moved by: the master changed from deck A to deck B"),
        "{}",
        line.text
    );
}

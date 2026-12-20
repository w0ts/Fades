//! A DN2 deck: offered only while a DN2 is plugged in, one deck at a time;
//! its play starts and stops the DN2 instead of a track; the DN2's main
//! plays through the deck's channel; a live input or a track deck takes
//! the DN2 away. No test touches a real DN2 (`dn2::Runtime::detached`).

use fades_dn2::ring::{CHANNELS, FrameSource};
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::{Command, DeckCommand};

use super::Harness;
use crate::dn2::Runtime;
use crate::status::DeckType;

/// A DN2 whose main plays a tone and whose tracks are silent.
struct Tone {
    pos: u64,
}

impl FrameSource for Tone {
    fn available(&self) -> u64 {
        1_000_000
    }
    fn position(&self) -> u64 {
        self.pos
    }
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let n = max.min(out.len() / CHANNELS);
        for frame in out[..n * CHANNELS].as_chunks_mut::<CHANNELS>().0 {
            let x = (self.pos as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin() * 0.25;
            frame.fill(0.0);
            frame[0] = x;
            frame[1] = x;
            self.pos += 1;
        }
        n
    }
    fn skip(&mut self, frames: u64) -> u64 {
        self.pos += frames;
        frames
    }
}

fn plugged(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    h
}

#[test]
fn the_dn2_deck_type_is_offered_only_while_a_dn2_is_plugged_in() {
    let mut h = Harness::new("dn2-offer");
    h.frame();
    assert!(!h.app.decks[0].dn2.offered);
    h.app.dn2 = Runtime::detached(true);
    h.frame();
    assert!(h.app.decks[0].dn2.offered);
}

#[test]
fn a_dn2_deck_plays_and_stops_the_dn2_and_one_deck_at_a_time_is_one() {
    let mut h = plugged("dn2-deck");
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Dn2, &state);
    h.frame();
    assert_eq!(h.app.deck_type(1), DeckType::Dn2);
    assert_eq!(h.app.decks[1].deck_type(), DeckType::Dn2);
    h.app.outbox.push(Command::Deck(1, DeckCommand::TogglePlay));
    h.frame();
    assert!(h.app.dn2.playing[1], "the deck's play starts the DN2");
    assert!(h.app.decks[1].dn2.look.as_ref().is_some_and(|l| l.playing));
    h.app.outbox.push(Command::Deck(1, DeckCommand::TogglePlay));
    h.frame();
    assert!(!h.app.dn2.playing[1], "and stops it");

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Dn2, &state);
    h.frame();
    assert_eq!(h.app.deck_type(0), DeckType::Dn2);
    assert_ne!(h.app.deck_type(1), DeckType::Dn2, "one DN2 deck at a time");

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::LiveInput, &state);
    h.frame();
    assert_eq!(h.app.deck_type(0), DeckType::LiveInput);
    assert!(h.app.decks[0].dn2.look.is_none());
}

#[test]
fn the_dn2_s_main_plays_through_the_deck_s_channel() {
    let mut h = plugged("dn2-sound");
    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Dn2, &state);
    let deck = Dn2Deck::new(Box::new(Tone { pos: 0 }), None, 44_100.0, 512, 4096, 1);
    h.app.outbox.push(Command::Dn2(0, Some(Box::new(deck))));
    h.frame();
    let mut loudest = 0.0f32;
    let mut out = vec![0.0; 2 * 512];
    for _ in 0..40 {
        h.renderer.render(&mut out, 2, None);
        h.ui_frame();
        loudest = out.iter().fold(loudest, |m, x| m.max(x.abs()));
    }
    assert!(
        loudest > 0.05,
        "the DN2's tone reaches the main out: {loudest}"
    );

    let state = h.app.engine_state();
    h.app.set_deck_type(0, DeckType::Track, &state);
    h.frame();
    // The block the change lands in still carries the DN2's end.
    h.renderer.render(&mut out, 2, None);
    h.ui_frame();
    let mut loudest = 0.0f32;
    for _ in 0..8 {
        h.renderer.render(&mut out, 2, None);
        h.ui_frame();
        loudest = out.iter().fold(loudest, |m, x| m.max(x.abs()));
    }
    assert!(loudest < 1e-4, "a track deck again is silent: {loudest}");
}

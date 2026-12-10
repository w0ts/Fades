//! A deck's state in one word, for the Diagnose recorder
//! (`fades_engine::callback_ring`): the audio thread reads it once per
//! callback while the recorder is on, so it only reads fields. Bits 14 and
//! 15 are left to the engine (a sample deck, a live input on the channel).

use crate::{Deck, KeylockEngine, MAX_LAYERS, Material};

/// A track or stems are loaded.
pub const LOADED: u16 = 1;
/// The deck plays (or is about to, after its fade).
pub const PLAYING: u16 = 1 << 1;
/// The keylock stretchers run.
pub const KEYLOCK: u16 = 1 << 2;
/// The keylock engine is Fine (or a switch to it waits).
pub const FINE: u16 = 1 << 3;
/// Stems play, ready or still being separated.
pub const STEMS: u16 = 1 << 4;
/// The stems are still being separated (live stems growing).
pub const GROWING: u16 = 1 << 5;
/// The deck plays from a raw file on flash.
pub const STREAMED: u16 = 1 << 6;
pub const SCRATCHING: u16 = 1 << 7;
/// Bits 8 to 12: the layers parked (not rendered), layer 0 lowest.
pub const PARKED_SHIFT: u32 = 8;
/// Fine layers wait to start (they start a few per block).
pub const WAITING: u16 = 1 << 13;

/// The parked layers' bits, `PARKED_SHIFT` up.
fn parked_bits(parked: [bool; MAX_LAYERS]) -> u16 {
    parked
        .iter()
        .enumerate()
        .filter(|(_, p)| **p)
        .fold(0, |bits, (i, _)| bits | (1 << i))
        << PARKED_SHIFT
}

/// `bit` when `on`.
fn when(on: bool, bit: u16) -> u16 {
    if on { bit } else { 0 }
}

impl Deck {
    /// What the deck is doing, as the bits above.
    pub fn activity(&self) -> u16 {
        let engine = self.next_engine.unwrap_or(self.engine);
        when(self.track.is_some(), LOADED)
            | when(self.is_playing(), PLAYING)
            | when(self.stretching, KEYLOCK)
            | when(engine == KeylockEngine::Fine, FINE)
            | when(self.has_stems(), STEMS)
            | when(self.is_growing(), GROWING)
            | when(
                self.track.as_ref().and_then(Material::streams).is_some(),
                STREAMED,
            )
            | when(self.scratch.is_some(), SCRATCHING)
            | parked_bits(self.parked)
            | when(self.waiting.iter().any(|w| *w), WAITING)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Command, Track};

    #[test]
    fn the_word_says_what_the_deck_does() {
        let mut deck = Deck::new(48_000);
        assert_eq!(deck.activity(), 0, "an empty deck does nothing");
        let samples = vec![0.1f32; 2 * 48_000];
        deck.handle(Command::Load(Arc::new(Track::from_stereo(48_000, samples))));
        assert_eq!(deck.activity() & (LOADED | PLAYING | STEMS), LOADED);
        deck.handle(Command::Play);
        assert_ne!(deck.activity() & PLAYING, 0);
        assert_eq!(deck.activity() & STREAMED, 0);
    }

    #[test]
    fn parked_layers_take_their_own_bits() {
        let mut parked = [false; MAX_LAYERS];
        parked[0] = true;
        parked[3] = true;
        assert_eq!(parked_bits(parked), (1 | 1 << 3) << PARKED_SHIFT);
        assert_eq!(parked_bits([false; MAX_LAYERS]), 0);
        assert!(
            parked_bits([true; MAX_LAYERS]) < 1 << 14,
            "bits 14 and 15 stay free"
        );
    }
}

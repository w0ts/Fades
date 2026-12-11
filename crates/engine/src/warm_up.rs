//! An engine about to be handed to a running stream (`Command::Shadow`)
//! renders its first block on the calling thread, its sound dropped.
//!
//! That first block is the engine's dearest by far: it applies every command
//! waiting (the loads and the keylock set-up, which resets and primes the
//! stretchers of every layer) and the decks' first output after priming.
//! Rendered inside the stream's callback, the device test's four decks took
//! two to three times the callback's budget on a tablet. Rendered here, the
//! stream's first callback with the engine costs what the later ones do.

use std::time::Duration;

use fades_deck::handover::AWAITING;

use crate::Renderer;

/// Blocks at most that a warm-up renders while decks wait for their
/// prepared starts.
const WARM_BLOCKS: usize = 400;

impl Renderer {
    /// Renders one block of `frames` frames with its sound dropped, on the
    /// calling thread. For an engine that is to be handed to a running
    /// stream: call it just before. Its numbers are not the stream's.
    pub fn warm_up(&mut self, frames: usize) {
        self.is_shadow = true;
        let mut out = vec![0.0f32; 2 * frames.max(1)];
        self.render(&mut out, 2, None);
        // Decks waiting for their prepared keylock starts get them here
        // too (a preparer thread works meanwhile), not in the stream.
        let period = Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate.max(1)));
        for _ in 0..WARM_BLOCKS {
            if !self.awaits_starts() {
                break;
            }
            std::thread::sleep(period);
            self.render(&mut out, 2, None);
        }
        // The stream's first callback is not late after this one.
        self.forget_last_callback();
    }

    /// Whether a deck waited for a prepared start in the last block.
    fn awaits_starts(&self) -> bool {
        self.prepare.is_some() && self.decks.iter().any(|d| d.prepare_state() & AWAITING != 0)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use fades_deck::activity::{FINE, KEYLOCK, LOADED, PLAYING};

    use super::*;
    use crate::{
        Command, Controller, DeckCommand, KeylockEngine, Stems, Track, channel_with_workers,
    };

    const RATE: u32 = 48_000;
    const FRAMES: usize = 256;

    fn tone(seed: usize) -> Track {
        let samples = (0..RATE as usize * 4)
            .flat_map(|i| {
                let x = (i as f32 * 0.01 * (1 + seed) as f32).sin() * 0.3;
                [x, -x]
            })
            .collect();
        Track::from_stereo(RATE, samples)
    }

    /// The device test's start: stem decks loaded on Fine keylock and
    /// played, all in the queue at once.
    fn started_engine(decks: usize) -> (Renderer, Controller) {
        let (renderer, mut controller) = channel_with_workers(RATE, 1);
        for deck in 0..decks {
            let stems = Stems(std::array::from_fn(|k| tone(deck + k)));
            let mut commands = vec![
                Command::Deck(deck, DeckCommand::LoadStems(Arc::new(stems))),
                Command::Deck(deck, DeckCommand::SetTempo(1.04)),
                Command::Deck(deck, DeckCommand::SetKeylock(true)),
            ];
            commands.extend(controller.keylock_command(deck, KeylockEngine::Fine));
            commands.push(Command::Deck(deck, DeckCommand::Play));
            for command in commands {
                controller.send(command).expect("room in the queue");
            }
        }
        (renderer, controller)
    }

    #[test]
    fn warming_up_applies_the_queue_and_starts_the_decks() {
        let (mut renderer, _controller) = started_engine(4);
        renderer.warm_up(FRAMES);
        let started = LOADED | PLAYING | KEYLOCK | FINE;
        for deck in &renderer.decks[..4] {
            assert_eq!(deck.activity() & started, started, "{:b}", deck.activity());
        }
    }

    #[test]
    fn warming_up_changes_nothing_heard_after_it() {
        let (mut warmed, _c1) = started_engine(2);
        let (mut plain, _c2) = started_engine(2);
        warmed.warm_up(FRAMES);
        let mut out = vec![0.0f32; 2 * FRAMES];
        plain.render(&mut out, 2, None);
        let mut heard = vec![0.0f32; 2 * FRAMES];
        for _ in 0..40 {
            warmed.render(&mut heard, 2, None);
            plain.render(&mut out, 2, None);
            assert!(
                heard
                    .iter()
                    .zip(&out)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "bit for bit"
            );
        }
        assert!(heard.iter().any(|x| *x != 0.0), "something plays");
    }
}

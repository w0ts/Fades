//! Loading over a deck that sounds (or unloading it) would cut it dead: the
//! deck fades out first, as on a pause, and the load waits until it is
//! silent. Every command behind it waits too, so their order holds. The
//! wait is a declick time, a block at most, and never longer than
//! [`MAX_WAIT_S`] (a deck held by a scratch never falls silent).

use fades_deck::{Command as DeckCommand, Deck};

use crate::{Command, Renderer};

/// The longest a load waits for its deck to fall silent.
pub(crate) const MAX_WAIT_S: f64 = 0.02;

/// Whether `command` replaces (or takes away) what a deck plays.
pub(crate) fn replaces_material(command: &DeckCommand) -> bool {
    matches!(
        command,
        DeckCommand::Load(_)
            | DeckCommand::LoadStems(_)
            | DeckCommand::LoadPartial(_)
            | DeckCommand::Unload
    )
}

impl Renderer {
    /// The deck `command` loads over or unloads, when it does.
    fn deck_replaced(&mut self, command: &Command) -> Option<&mut Deck> {
        match command {
            Command::Deck(i, c) if replaces_material(c) => self.decks.get_mut(*i),
            Command::Preview(c) if replaces_material(c) => Some(&mut self.preview),
            _ => None,
        }
    }

    /// Starts the fade-out of the deck `command` would cut, if it sounds;
    /// returns whether `command` must wait for it.
    pub(crate) fn fade_out_first(&mut self, command: &Command) -> bool {
        match self.deck_replaced(command) {
            Some(deck) if deck.audible() => {
                // Nothing of the pause outlives the load: it starts afresh.
                drop(deck.handle(DeckCommand::Pause));
                true
            }
            _ => false,
        }
    }

    /// Whether the held command still waits for its deck to fall silent.
    pub(crate) fn still_fading(&mut self, held: &Command) -> bool {
        self.still_fading_after(held, self.held_frames)
    }

    /// `still_fading`, having waited `waited` frames.
    pub(crate) fn still_fading_after(&mut self, held: &Command, waited: usize) -> bool {
        let max = (MAX_WAIT_S * f64::from(self.sample_rate)) as usize;
        waited < max && self.deck_replaced(held).is_some_and(|d| d.audible())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Track, channel_with_workers};

    const RATE: u32 = 48_000;

    fn tone() -> Arc<Track> {
        let samples = (0..RATE as usize * 4)
            .flat_map(|i| {
                let v = (i as f32 * 0.013).sin() * 0.4;
                [v, v]
            })
            .collect();
        Arc::new(Track::from_stereo(RATE, samples))
    }

    #[test]
    fn only_loads_and_unloads_replace_material() {
        assert!(replaces_material(&DeckCommand::Load(tone())));
        assert!(replaces_material(&DeckCommand::Unload));
        assert!(!replaces_material(&DeckCommand::Play));
        assert!(!replaces_material(&DeckCommand::Seek { seconds: 1.0 }));
    }

    /// A load over a playing deck fades it out first, keeps the commands
    /// behind it in order, and lands within a declick time.
    #[test]
    fn a_load_over_a_playing_deck_waits_for_its_fade() {
        let (mut renderer, mut controller) = channel_with_workers(RATE, 0);
        let send = |c: &mut crate::Controller, command| c.send(command).unwrap();
        send(&mut controller, Command::Deck(0, DeckCommand::Load(tone())));
        send(&mut controller, Command::Deck(0, DeckCommand::Play));
        let mut out = vec![0.0; 2 * 64];
        for _ in 0..20 {
            renderer.render(&mut out, 2, None);
        }
        send(&mut controller, Command::Deck(0, DeckCommand::Load(tone())));
        send(
            &mut controller,
            Command::Deck(0, DeckCommand::Seek { seconds: 1.0 }),
        );
        renderer.render(&mut out, 2, None);
        // Fading: the old track still plays, nothing loaded yet.
        assert!(renderer.held.is_some());
        assert!(out.iter().any(|x| x.abs() > 0.01));
        let mut blocks = 0;
        while renderer.held.is_some() {
            renderer.render(&mut out, 2, None);
            blocks += 1;
        }
        // 4 ms at 48 kHz is three blocks of 64.
        assert!(blocks <= 4, "waited {blocks} blocks");
        let state = controller.state();
        assert_eq!(state.decks[0].generation, 2);
        assert!(!state.decks[0].playing);
        // The seek behind the load went to the new track.
        assert!((state.decks[0].position_s - 1.0).abs() < 1e-6);
    }

    /// A deck that never falls silent (held by a scratch) still loads.
    #[test]
    fn a_load_never_waits_longer_than_the_limit() {
        let (mut renderer, mut controller) = channel_with_workers(RATE, 0);
        for c in [
            DeckCommand::Load(tone()),
            DeckCommand::Play,
            DeckCommand::ScratchStart,
        ] {
            controller.send(Command::Deck(0, c)).unwrap();
        }
        let mut out = vec![0.0; 2 * 64];
        for i in 0..20 {
            controller
                .send(Command::Deck(
                    0,
                    DeckCommand::ScratchMove(0.01 * f64::from(i)),
                ))
                .unwrap();
            renderer.render(&mut out, 2, None);
        }
        controller
            .send(Command::Deck(0, DeckCommand::Load(tone())))
            .unwrap();
        let mut frames = 0;
        renderer.render(&mut out, 2, None);
        while renderer.held.is_some() {
            renderer.render(&mut out, 2, None);
            frames += 64;
        }
        assert!(frames <= (MAX_WAIT_S * f64::from(RATE)) as usize + 64);
    }
}

//! A Launchpad drives the Wishes box on an Overbridge deck, by itself: no
//! setting, nothing on screen. It runs while a box that runs Wishes plays
//! on an Overbridge deck (the first such deck) and a Launchpad is plugged
//! in that no DJ controller of the person's uses; it stops when either
//! goes. The Launchpad's code is shared with the Wishes app (the
//! `launchpad` crate); here is the deck's side: its start and stop do what
//! the deck's play button does.

use std::sync::Arc;

use fades_engine::{Command, DeckCommand};
use launchpad::host::{Facts, Session};
use launchpad::run::Line;

/// The Launchpad side of the app.
#[derive(Debug, Default)]
pub struct Launchpads {
    pads: launchpad::run::Launchpads,
    /// The deck the Launchpad runs for.
    deck: Option<usize>,
}

impl Launchpads {
    /// Launchpads found by `opener` (the tests' stand-ins).
    #[cfg(test)]
    pub fn with_opener(opener: launchpad::run::MakeOpener) -> Self {
        Self {
            pads: launchpad::run::Launchpads::with_opener(opener),
            deck: None,
        }
    }

    /// Never looks at a MIDI port.
    #[cfg(test)]
    pub fn detached() -> Self {
        Self {
            pads: launchpad::run::Launchpads::detached(),
            deck: None,
        }
    }

    /// The Launchpad pages' settings as saved.
    pub fn prefs_bytes(&self) -> Vec<u8> {
        self.pads.prefs_bytes()
    }

    /// Takes the settings saved in `bytes` (anything unreadable: the
    /// defaults, field by field).
    pub fn load_prefs(&mut self, bytes: &[u8]) {
        self.pads.load_prefs(bytes);
    }

    /// The deck a Launchpad thread runs for.
    #[cfg(test)]
    pub fn runs_for(&self) -> Option<usize> {
        self.deck.filter(|_| self.pads.runs())
    }

    /// Once a frame: the Wishes deck and its box's port (`None`: none),
    /// the deck's play, clock and Link (`facts`) and the ports a DJ
    /// controller uses (`taken`). Gives the deck's play commands the
    /// Launchpad asked for.
    pub fn tick(
        &mut self,
        wishes: Option<(usize, Arc<dyn Line>)>,
        facts: Facts,
        taken: &[String],
    ) -> Vec<Command> {
        let (deck, line) = wishes.unzip();
        if deck != self.deck {
            // The box moved to another deck: what was asked of the old one
            // is not the new one's.
            self.pads.tick(None, facts, taken);
            self.deck = deck;
        }
        let sessions = self.pads.tick(line, facts, taken);
        let Some(deck) = deck else {
            return Vec::new();
        };
        sessions
            .into_iter()
            .map(|s| Command::Deck(deck, play_command(s)))
            .collect()
    }

    /// The app quits: the Launchpad is given back first, waited for a
    /// moment (the User, 2026-12-23).
    pub fn quit(&mut self) {
        self.pads.quit();
        self.deck = None;
    }
}

/// What the deck does for the Launchpad's start and stop: what its own
/// play button does.
pub fn play_command(session: Session) -> DeckCommand {
    match session {
        Session::Toggle => DeckCommand::TogglePlay,
        Session::Start => DeckCommand::Play,
        Session::Stop => DeckCommand::Pause,
    }
}

/// The master clock's place in sixteenths, while the deck plays.
pub fn tick16(playing: bool, clock_beat: f64) -> Option<u32> {
    if !playing || !clock_beat.is_finite() || clock_beat < 0.0 {
        return None;
    }
    let sixteenths = (clock_beat * 4.0).floor() % f64::from(u32::MAX);
    // In range: whole, not negative, below u32::MAX.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked above: whole, not negative, below u32::MAX"
    )]
    Some(sixteenths as u32)
}

#[cfg(test)]
mod tests {
    use super::{play_command, tick16};
    use fades_engine::DeckCommand;
    use launchpad::host::Session;

    #[test]
    fn the_launchpads_start_and_stop_are_the_decks_play_button() {
        assert!(matches!(
            play_command(Session::Toggle),
            DeckCommand::TogglePlay
        ));
        assert!(matches!(play_command(Session::Start), DeckCommand::Play));
        assert!(matches!(play_command(Session::Stop), DeckCommand::Pause));
    }

    #[test]
    fn the_clock_counts_in_sixteenths_only_while_the_deck_plays() {
        assert_eq!(tick16(true, 2.6), Some(10));
        assert_eq!(tick16(false, 2.6), None);
        assert_eq!(tick16(true, -1.0), None);
        assert_eq!(tick16(true, f64::NAN), None);
    }
}

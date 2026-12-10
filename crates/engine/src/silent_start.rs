//! Playback starting while nothing played here: gear on the MIDI clock is
//! stopped and started again on the track's bar, and a led Link session
//! moves onto it.

use crate::DECKS;

/// Whether a player deck counts as playing: not one whose timecode record
/// stands still.
pub fn counts_as_playing(
    deck_playing: bool,
    timecode: Option<&crate::timecode::TimecodeState>,
) -> bool {
    /// Below this speed (1 is normal) a record stands still.
    const STANDING: f64 = 0.02;
    deck_playing && timecode.is_none_or(|s| s.coasting || s.pitch.abs() > STANDING)
}

/// The last start after silence, as the app reads it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SilentStart {
    /// How many there have been; 0 before the first.
    pub count: u32,
    /// The whole beats to add to the clock's beat to count bars from the
    /// starting track's, as of that start.
    pub bar_shift: f64,
}

/// One player deck as a block begins.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Transport {
    /// Playing or held on cue.
    pub playing: bool,
    pub scratching: bool,
    /// [`counts_as_playing`].
    pub counts: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SilenceWatch {
    decks: [bool; DECKS],
    others: bool,
}

impl SilenceWatch {
    /// The first deck that starts now after nothing played. A hand on a
    /// deck (a scratch) leaves it as it was, so it neither starts nor
    /// silences it. `others`: a sample deck plays; that is not silence,
    /// and starts nothing of its own.
    pub(crate) fn step(&mut self, decks: [Transport; DECKS], others: bool) -> Option<usize> {
        let silent = !self.others && !self.decks.contains(&true);
        for (was, d) in self.decks.iter_mut().zip(decks) {
            *was = d.playing && if d.scratching { *was } else { d.counts };
        }
        self.others = others;
        self.decks.iter().position(|&p| p).filter(|_| silent)
    }

    pub(crate) fn plays(&self, deck: usize) -> bool {
        self.decks.get(deck) == Some(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFF: Transport = Transport {
        playing: false,
        scratching: false,
        counts: false,
    };
    const ON: Transport = Transport {
        playing: true,
        scratching: false,
        counts: true,
    };
    const HELD: Transport = Transport {
        playing: true,
        scratching: true,
        counts: false,
    };

    #[test]
    fn only_the_first_deck_after_silence_starts() {
        let mut w = SilenceWatch::default();
        assert_eq!(w.step([OFF; DECKS], false), None);
        assert_eq!(w.step([OFF, ON, OFF, OFF], false), Some(1));
        assert_eq!(w.step([OFF, ON, OFF, OFF], false), None);
        assert_eq!(w.step([ON, ON, OFF, OFF], false), None, "a second deck");
        assert_eq!(w.step([OFF; DECKS], false), None);
        assert_eq!(w.step([ON, OFF, OFF, OFF], false), Some(0), "again");
    }

    #[test]
    fn a_scratch_neither_starts_nor_silences_a_deck() {
        let mut w = SilenceWatch::default();
        assert_eq!(w.step([HELD, OFF, OFF, OFF], false), None);
        assert_eq!(w.step([ON, OFF, OFF, OFF], false), Some(0), "let go");
        assert_eq!(w.step([HELD, OFF, OFF, OFF], false), None);
        assert_eq!(w.step([ON, OFF, OFF, OFF], false), None);
    }

    #[test]
    fn a_playing_sample_deck_is_not_silence() {
        let mut w = SilenceWatch::default();
        assert_eq!(w.step([OFF; DECKS], true), None);
        assert_eq!(w.step([ON, OFF, OFF, OFF], true), None);
    }
}

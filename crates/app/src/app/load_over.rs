//! A load from the touch library onto a playing deck asks first, where it
//! would otherwise be refused: Load replaces the playing track, Cancel keeps
//! it. Controllers and the desktop library keep the plain refusal.

use eframe::egui::Context;

use crate::App;
use crate::i18n::tr;
use crate::load_resets::LoadSource;
use crate::stems::LoadAs;
use crate::toolkit::popup::{self, Answer, Popup};

/// The deck letters, as the decks show them.
const DECK_NAMES: [&str; 4] = ["A", "B", "C", "D"];

/// A library load waiting for the person's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LoadOver {
    pub deck: usize,
    pub track: i64,
    pub how: LoadAs,
}

/// Whether a load onto a deck asks first instead of being refused: the deck
/// is locked because it plays, and the library shows cards (a touch
/// screen's).
pub(super) fn asks_first(locked: bool, cards: bool) -> bool {
    locked && cards
}

impl App {
    /// Holds a touch library load onto a playing deck for the person's
    /// answer; returns whether it was held. A deck that takes no track is
    /// never asked about: the load is refused.
    pub(super) fn hold_load_over(&mut self, deck: usize, track: i64, how: LoadAs) -> bool {
        if self.refuses_tracks(deck).is_some()
            || !asks_first(self.load_locked(deck), self.browser.cards_on())
        {
            return false;
        }
        self.load_over = Some(LoadOver { deck, track, how });
        true
    }

    /// The question over a held load, while one waits.
    pub(crate) fn ask_load_over(&mut self, ctx: &Context) {
        let Some(over) = self.load_over else {
            return;
        };
        let name = DECK_NAMES.get(over.deck).copied().unwrap_or("?");
        let answer = Popup::new("load-over", "Deck Playing")
            .cancel("Cancel")
            .primary("Load")
            .show(ctx, |ui| {
                popup::lead(
                    ui,
                    &format!("{} {name}?", tr("Replace the playing track on deck")),
                );
            })
            .answer;
        if let Some(answer) = answer {
            self.answer_load_over(answer == Answer::Primary);
        }
    }

    /// Loads the held track when `yes`, drops it otherwise. A deck whose
    /// type changed meanwhile to one that takes no track still takes none.
    pub(super) fn answer_load_over(&mut self, yes: bool) {
        let Some(over) = self.load_over.take() else {
            return;
        };
        if !yes || over.deck >= self.decks.len() || self.refuses_tracks(over.deck).is_some() {
            return;
        }
        if self
            .load_track_now(over.deck, over.track, None, over.how, LoadSource::Other)
            .is_some()
        {
            self.show_deck_after_load(over.deck);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::asks_first;

    #[test]
    fn only_a_playing_deck_on_the_touch_library_asks_first() {
        assert!(asks_first(true, true));
        assert!(!asks_first(true, false), "the desktop library refuses");
        assert!(!asks_first(false, true), "a free deck just loads");
    }
}

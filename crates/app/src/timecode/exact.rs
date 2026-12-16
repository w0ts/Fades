//! Exact: in absolute mode the record alone moves its deck. What would take
//! the deck away from the needle (cues, loops, jumps, reverse, SYNC) is
//! refused wherever it was asked (the screen, a controller, the keyboard),
//! and what held the deck when it turned exact is let go.

use fades_engine::{Command, DECKS, DeckCommand, DeckState, LoopRange, SyncCommand};

use super::{Mode, NeedleDrop, TimecodeSettings};
use crate::App;

/// What a control greyed on an exact deck says.
pub(crate) const HINT: &str = "Exact: only the record moves this deck (DVS button > Absolute Mode)";

/// Whether a deck in `mode` follows its record and nothing else.
pub(crate) fn is_exact(mode: Mode, needle_drop: NeedleDrop) -> bool {
    mode == Mode::Absolute && needle_drop == NeedleDrop::Exact
}

/// Whether `command` would take an exact deck (`exact`, by deck) away from
/// its needle. Letting go (a loop off, SYNC off) never does.
pub(crate) fn refuses(exact: [bool; DECKS], command: &Command) -> bool {
    let deck = |d: &usize| exact.get(*d).copied().unwrap_or(false);
    match command {
        Command::Deck(d, command) => deck(d) && leaves_needle(command),
        Command::Sync(
            SyncCommand::SetSync(d, true) | SyncCommand::TempoSync(d) | SyncCommand::PhaseSync(d),
        ) => deck(d),
        _ => false,
    }
}

fn leaves_needle(command: &DeckCommand) -> bool {
    match command {
        DeckCommand::Seek { .. }
        | DeckCommand::CueDown
        | DeckCommand::CupDown
        | DeckCommand::Hotcue(_)
        | DeckCommand::JumpToCue(_)
        | DeckCommand::LoopIn
        | DeckCommand::LoopOut
        | DeckCommand::AutoLoop { .. }
        | DeckCommand::LoopToggle
        | DeckCommand::FastLoop { .. }
        | DeckCommand::LoopScale(_)
        | DeckCommand::MoveLoop { .. }
        | DeckCommand::BeatJump { .. } => true,
        DeckCommand::SetLoop(range) => range.is_some_and(|r| r.active),
        DeckCommand::Reverse(on) | DeckCommand::SetFreeze { on, .. } => *on,
        DeckCommand::FreezeSlice { pressed, .. } => *pressed,
        _ => false,
    }
}

/// What lets go of deck `d` as it turns exact: its SYNC, its loop (kept,
/// switched off), reverse and freeze.
pub(super) fn let_go(d: usize, deck: &DeckState, synced: bool) -> Vec<Command> {
    let looped = deck
        .loop_start_s
        .zip(deck.loop_end_s)
        .filter(|_| deck.loop_active)
        .map(|(start_s, end_s)| {
            DeckCommand::SetLoop(Some(LoopRange {
                start_s,
                end_s,
                active: false,
            }))
        });
    let reverse = deck.reverse.then_some(DeckCommand::Reverse(false));
    let frozen = deck.freeze.is_some().then_some(DeckCommand::SetFreeze {
        on: false,
        loop_beats: 0.0,
    });
    synced
        .then_some(Command::Sync(SyncCommand::SetSync(d, false)))
        .into_iter()
        .chain(
            [looped, reverse, frozen]
                .into_iter()
                .flatten()
                .map(|c| Command::Deck(d, c)),
        )
        .collect()
}

impl TimecodeSettings {
    /// Whether deck `d`, as a DVS deck, follows its record alone.
    pub(crate) fn exact(&self, d: usize) -> bool {
        is_exact(self.decks[d].mode, self.needle_drop)
    }
}

impl App {
    /// The decks only their record moves.
    pub(crate) fn exact_decks(&self) -> [bool; DECKS] {
        std::array::from_fn(|d| {
            self.settings.timecode.exact(d)
                && self.deck_type(d) == crate::status::DeckType::Timecode
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECK_B: [bool; DECKS] = {
        let mut exact = [false; DECKS];
        exact[1] = true;
        exact
    };

    #[test]
    fn an_exact_deck_refuses_what_leaves_the_needle_and_the_others_nothing() {
        let range = |active| {
            DeckCommand::SetLoop(Some(LoopRange {
                start_s: 1.0,
                end_s: 2.0,
                active,
            }))
        };
        for (command, refused) in [
            (DeckCommand::Hotcue(0), true),
            (DeckCommand::Seek { seconds: 3.0 }, true),
            (DeckCommand::AutoLoop { beats: 4.0 }, true),
            (DeckCommand::LoopToggle, true),
            (range(true), true),
            (range(false), false),
            (DeckCommand::Reverse(true), true),
            (DeckCommand::Reverse(false), false),
            (DeckCommand::SetKeylock(true), false),
            (DeckCommand::Unload, false),
        ] {
            let name = format!("{command:?}");
            assert_eq!(
                refuses(DECK_B, &Command::Deck(1, command)),
                refused,
                "{name}"
            );
        }
        assert!(!refuses(DECK_B, &Command::Deck(0, DeckCommand::Hotcue(0))));
        let sync = |c| refuses(DECK_B, &Command::Sync(c));
        assert!(sync(SyncCommand::SetSync(1, true)));
        assert!(sync(SyncCommand::PhaseSync(1)));
        assert!(!sync(SyncCommand::SetSync(1, false)), "off is let through");
        assert!(!sync(SyncCommand::SetSync(0, true)));
        assert!(!sync(SyncCommand::SetMaster(Some(1))), "it may lead");
    }

    #[test]
    fn turning_exact_lets_go_of_sync_and_the_loop_and_is_not_refused() {
        let free = DeckState::default();
        assert!(let_go(1, &free, false).is_empty());
        let held = DeckState {
            loop_start_s: Some(1.0),
            loop_end_s: Some(2.0),
            loop_active: true,
            reverse: true,
            ..free
        };
        let sent = let_go(1, &held, true);
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert!(sent.iter().all(|c| !refuses(DECK_B, c)), "{sent:?}");
    }
}

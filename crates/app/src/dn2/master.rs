//! An Overbridge deck and the master clock, as the app shows and filters
//! it: the box always follows the clock (its SYNC stays on, greyed, and no
//! source turns it off), its deck may be made the master (MASTER as on any
//! deck), and its tempo fader then reads and sets the clock's tempo in BPM.
//! Pressed while the box plays, SYNC resyncs it: the box starts its pattern
//! again from the top on the clock's next bar line.

use fades_engine::{Command, DECKS, SyncCommand};

use crate::toolkit::Lit;

/// What SYNC, greyed and lit on an Overbridge deck, says.
pub(crate) const SYNC_HINT: &str =
    "The box always follows the tempo master (or leads it as the master)";

/// What SYNC, lit on a playing Overbridge deck, does when pressed.
pub(crate) const RESYNC_HINT: &str = "Resync: the box restarts its pattern on the next bar";

/// What pressing a deck's SYNC does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPress {
    /// Any other deck: SYNC on or off, as the sync engine has it.
    AsUsual,
    /// An Overbridge deck whose box plays, leading the clock or following
    /// it: the box starts its pattern again from the top on the clock's
    /// next bar line it can reach.
    Resync,
    /// An Overbridge deck that is stopped: its SYNC stays on, nothing else.
    Nothing,
}

/// What pressing SYNC on a deck does (`dn2`: an Overbridge deck; `playing`:
/// its box plays), from the screen, a controller or the keyboard alike.
pub fn sync_press(dn2: bool, playing: bool) -> SyncPress {
    match (dn2, playing) {
        (false, _) => SyncPress::AsUsual,
        (true, true) => SyncPress::Resync,
        (true, false) => SyncPress::Nothing,
    }
}

impl SyncPress {
    /// The command the press sends for deck `deck`; `usual` is what SYNC
    /// sends on any other deck.
    pub fn command(self, deck: usize, usual: Command) -> Option<Command> {
        match self {
            Self::AsUsual => Some(usual),
            Self::Resync => Some(Command::Dn2Resync(deck)),
            Self::Nothing => None,
        }
    }
}

/// Whether `command` would change an Overbridge deck's SYNC (`dn2`, by
/// deck): the box always follows the clock, so SYNC stays on whatever
/// asked (the screen, a controller, the keyboard). MASTER stays.
pub fn refuses(dn2: [bool; DECKS], command: &Command) -> bool {
    let Command::Sync(
        SyncCommand::SetSync(d, _) | SyncCommand::TempoSync(d) | SyncCommand::PhaseSync(d),
    ) = command
    else {
        return false;
    };
    dn2.get(*d).copied().unwrap_or(false)
}

/// What an Overbridge deck's SYNC shows (`dn2`): on, its box always
/// follows; `None` for another deck, whose SYNC shows as the sync engine
/// has it.
pub fn sync_forced(dn2: bool) -> Option<Lit> {
    dn2.then_some(Lit::On)
}

/// The BPM an Overbridge deck's tempo fader reads at `fader` (its tempo,
/// 1 at rest): the deck's tempo is the clock's (`clock_bpm`, with the
/// deck at `deck_tempo`) whether it leads or follows.
pub fn fader_bpm(clock_bpm: f64, deck_tempo: f64, fader: f64) -> f64 {
    if deck_tempo > 0.0 && deck_tempo.is_finite() {
        clock_bpm * fader / deck_tempo
    } else {
        clock_bpm
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_engine::DeckCommand;

    #[test]
    fn an_overbridge_deck_s_sync_stays_on_and_its_master_is_free() {
        let dn2 = [false, true, false, false];
        let sync = |c| Command::Sync(c);
        assert!(refuses(dn2, &sync(SyncCommand::SetSync(1, false))));
        assert!(refuses(dn2, &sync(SyncCommand::SetSync(1, true))));
        assert!(refuses(dn2, &sync(SyncCommand::TempoSync(1))));
        assert!(refuses(dn2, &sync(SyncCommand::PhaseSync(1))));
        assert!(!refuses(dn2, &sync(SyncCommand::SetSync(0, false))));
        assert!(!refuses(dn2, &sync(SyncCommand::SetMaster(Some(1)))));
        assert!(!refuses(
            dn2,
            &Command::Deck(1, DeckCommand::SetTempo(1.02))
        ));
        assert_eq!(sync_forced(true), Some(Lit::On));
        assert!(
            (fader_bpm(126.0, 1.05, 1.05) - 126.0).abs() < 1e-9,
            "where it is"
        );
        assert!((fader_bpm(120.0, 1.0, 1.1) - 132.0).abs() < 1e-9, "dragged");
        assert!((fader_bpm(120.0, 0.0, 1.1) - 120.0).abs() < 1e-9);
        assert_eq!(sync_forced(false), None);
    }

    #[test]
    fn sync_on_a_playing_overbridge_deck_resyncs_it_and_on_a_stopped_one_does_nothing() {
        let usual = || Command::Sync(SyncCommand::SetSync(1, false));
        assert_eq!(sync_press(true, true), SyncPress::Resync);
        assert!(matches!(
            SyncPress::Resync.command(1, usual()),
            Some(Command::Dn2Resync(1))
        ));
        assert_eq!(sync_press(true, false), SyncPress::Nothing);
        assert!(SyncPress::Nothing.command(1, usual()).is_none());
        for playing in [false, true] {
            assert_eq!(sync_press(false, playing), SyncPress::AsUsual);
        }
        assert!(matches!(
            SyncPress::AsUsual.command(0, usual()),
            Some(Command::Sync(SyncCommand::SetSync(1, false)))
        ));
        assert!(
            !refuses([false, true, false, false], &Command::Dn2Resync(1)),
            "a resync is no change of SYNC"
        );
    }
}

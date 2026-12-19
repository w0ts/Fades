//! A gap in the audio: the sound card went and comes back, or another one
//! takes over. The decks that played go on from where they stood; after a
//! gap longer than [`RESUME_WITHIN`] they are paused instead, so no music
//! starts by itself long after.

use std::time::{Duration, Instant};

use fades_engine::{Command, DECKS, DeckCommand, SyncCommand, SyncState};

/// The longest gap the decks play on after.
pub(crate) const RESUME_WITHIN: Duration = Duration::from_secs(15);

/// How long there has been no audio.
#[derive(Debug, Default)]
pub(crate) struct Gap {
    since: Option<Instant>,
    too_long: bool,
}

impl Gap {
    /// Told every frame whether the audio is gone. True once per gap: it
    /// just got too long, what played is paused now.
    pub(crate) fn follow(&mut self, now: Instant, gone: bool) -> bool {
        if !gone {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let too_long = now.saturating_duration_since(since) >= RESUME_WITHIN;
        too_long && !std::mem::replace(&mut self.too_long, too_long)
    }
}

/// What makes a new engine's decks play on as the old one's did: the master
/// and SYNC, each deck on its beat as it was (no bar is lined up again), then
/// `playing` start together.
pub(crate) fn resume_commands(sync: &SyncState, playing: &[usize]) -> Vec<Command> {
    let mut commands: Vec<Command> = (0..DECKS)
        .flat_map(|d| {
            let on = sync.synced[d];
            let align = on.then_some(SyncCommand::AlignBeat(d));
            [Some(SyncCommand::SetSync(d, on)), align]
        })
        .flatten()
        .chain(sync.master.map(|d| SyncCommand::SetMaster(Some(d))))
        .map(Command::Sync)
        .collect();
    commands.extend(playing.iter().map(|&d| Command::Deck(d, DeckCommand::Play)));
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_is_too_long_once_and_each_one_counts_from_its_own_start() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut gap = Gap::default();
        assert!(!gap.follow(at(0), false));
        assert!(!gap.follow(at(100), true), "it starts");
        assert!(!gap.follow(at(114), true));
        assert!(gap.follow(at(115), true), "too long");
        assert!(!gap.follow(at(116), true), "told once");
        assert!(!gap.follow(at(117), false), "back");
        assert!(!gap.follow(at(118), true), "gone again");
        assert!(!gap.follow(at(132), true));
        assert!(gap.follow(at(133), true));
    }
}

//! Commands the engine's queue had no room for. They wait here, in order,
//! and go first at the next flush: a track load is never dropped, and a
//! burst of refusals is one line in the log, not one per command.

use fades_engine::{Command, DeckCommand};

/// The most commands kept waiting; past it the oldest ones that are not
/// loads are dropped (state refreshes, which a later command supersedes).
pub(crate) const CAP: usize = 4096;

/// Whether `command` puts a track on a deck (or takes it off): the one kind
/// that is never dropped.
pub(crate) fn is_load(command: &Command) -> bool {
    matches!(
        command,
        Command::Deck(
            _,
            DeckCommand::Load(_)
                | DeckCommand::LoadStems(_)
                | DeckCommand::LoadPartial(_)
                | DeckCommand::Unload
        ) | Command::Preview(
            DeckCommand::Load(_)
                | DeckCommand::LoadStems(_)
                | DeckCommand::LoadPartial(_)
                | DeckCommand::Unload
        )
    )
}

/// Keeps at most `cap` of `waiting` (each holding the `command` it waits
/// to send), in order: the loads stay whatever the count, the oldest
/// others go first. Returns what is kept and how many went.
pub(crate) fn trim<T>(
    waiting: Vec<T>,
    cap: usize,
    command: impl Fn(&T) -> &Command,
) -> (Vec<T>, usize) {
    let excess = waiting.len().saturating_sub(cap);
    if excess == 0 {
        return (waiting, 0);
    }
    let mut to_drop = excess;
    let kept: Vec<T> = waiting
        .into_iter()
        .filter(|w| {
            if to_drop > 0 && !is_load(command(w)) {
                to_drop -= 1;
                false
            } else {
                true
            }
        })
        .collect();
    (kept, excess - to_drop)
}

/// What the log and the screen say about a burst of refusals.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Report {
    /// The queue refused: `waiting` commands wait, `load` when a track load
    /// is among them.
    Started { waiting: usize, load: bool },
    /// The queue took everything again; `dropped` went meanwhile.
    Ended { dropped: usize },
}

/// Tells a burst of refusals once at its start and once at its end.
#[derive(Debug, Default)]
pub(crate) struct Burst {
    active: bool,
    dropped: usize,
}

impl Burst {
    /// Notes one flush: `waiting` commands left over, `load` whether one of
    /// them loads a track, `dropped` commands given up this time.
    pub(crate) fn note(&mut self, waiting: usize, load: bool, dropped: usize) -> Option<Report> {
        self.dropped += dropped;
        match (waiting > 0, self.active) {
            (true, false) => {
                self.active = true;
                Some(Report::Started { waiting, load })
            }
            (false, true) => {
                self.active = false;
                Some(Report::Ended {
                    dropped: std::mem::take(&mut self.dropped),
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refresh(i: usize) -> Command {
        Command::DeckTick(i, true)
    }

    fn unload(i: usize) -> Command {
        Command::Deck(i, DeckCommand::Unload)
    }

    #[test]
    fn only_loads_and_unloads_count_as_loads() {
        assert!(is_load(&unload(0)));
        assert!(is_load(&Command::Preview(DeckCommand::Unload)));
        assert!(!is_load(&refresh(0)));
        assert!(!is_load(&Command::Deck(0, DeckCommand::Play)));
    }

    #[test]
    fn under_the_cap_nothing_goes() {
        let (kept, gone) = trim(vec![refresh(0), unload(1)], 2, |c| c);
        assert_eq!((kept.len(), gone), (2, 0));
    }

    #[test]
    fn over_the_cap_the_oldest_refreshes_go_and_loads_stay_in_order() {
        let waiting = vec![refresh(0), unload(0), refresh(1), unload(1), refresh(2)];
        let (kept, gone) = trim(waiting, 3, |c| c);
        assert_eq!(gone, 2);
        assert!(matches!(kept[0], Command::Deck(0, DeckCommand::Unload)));
        assert!(matches!(kept[1], Command::Deck(1, DeckCommand::Unload)));
        assert!(matches!(kept[2], Command::DeckTick(2, true)));
    }

    #[test]
    fn loads_alone_are_never_dropped_even_over_the_cap() {
        let (kept, gone) = trim(vec![unload(0), unload(1), unload(0)], 1, |c| c);
        assert_eq!((kept.len(), gone), (3, 0));
    }

    #[test]
    fn a_burst_is_told_once_at_its_start_and_once_at_its_end() {
        let mut burst = Burst::default();
        assert_eq!(burst.note(0, false, 0), None, "no refusal, no line");
        assert_eq!(
            burst.note(5, true, 0),
            Some(Report::Started {
                waiting: 5,
                load: true
            })
        );
        for _ in 0..3000 {
            assert_eq!(burst.note(9, true, 1), None, "the burst is one line");
        }
        assert_eq!(
            burst.note(0, false, 0),
            Some(Report::Ended { dropped: 3000 })
        );
        assert_eq!(burst.note(0, false, 0), None);
    }
}

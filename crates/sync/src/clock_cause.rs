//! What moved the clock's beat on a pass, besides counting on at its tempo:
//! the master deck it takes its beat from again, and why, or an outside
//! source. The log names it when a box that follows the clock has to start
//! its pattern again.

/// What last moved the clock's beat (`SyncState::moved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClockCause {
    /// Nothing: the clock counted on at its tempo.
    #[default]
    Counted,
    /// Another deck became the master (`from`: the one before, if any).
    MasterChanged { from: Option<usize>, to: usize },
    /// The master deck started (it was stopped on the pass before).
    MasterStarted(usize),
    /// The master deck jumped (a seek, a cue, a beat jump, a loop's jump).
    MasterJumped(usize),
    /// The master deck is back from a scratch or from playing backwards.
    MasterBack(usize),
    /// SYNC or a phase sync was pressed on a deck.
    SyncPressed,
    /// The master is stopped: the clock stands on its beat.
    MasterStopped(usize),
    /// The master's tempo changes along its track: the clock takes its beat
    /// every pass.
    TempoMap(usize),
    /// The Link session's phase pulled the clock on.
    Link,
    /// The clock was set from outside (a recorded set's start).
    Set,
}

const NONE: u64 = 0xFF;

fn deck_code(d: usize) -> u64 {
    u64::try_from(d).map_or(NONE, |d| d.min(NONE - 1))
}

fn deck_of(code: u64) -> Option<usize> {
    (code != NONE).then(|| usize::try_from(code).unwrap_or(usize::MAX))
}

impl ClockCause {
    /// One word for an atomic: the kind, then two decks of 8 bits each.
    pub fn code(self) -> u64 {
        let (kind, a, b) = match self {
            Self::Counted => (0, NONE, NONE),
            Self::MasterChanged { from, to } => (1, from.map_or(NONE, deck_code), deck_code(to)),
            Self::MasterStarted(d) => (2, deck_code(d), NONE),
            Self::MasterJumped(d) => (3, deck_code(d), NONE),
            Self::MasterBack(d) => (4, deck_code(d), NONE),
            Self::SyncPressed => (5, NONE, NONE),
            Self::MasterStopped(d) => (6, deck_code(d), NONE),
            Self::TempoMap(d) => (7, deck_code(d), NONE),
            Self::Link => (8, NONE, NONE),
            Self::Set => (9, NONE, NONE),
        };
        kind << 16 | a << 8 | b
    }

    /// The move `code` stands for; an unknown one reads as `Counted`.
    pub fn from_code(code: u64) -> Self {
        let (a, b) = (deck_of(code >> 8 & 0xFF), deck_of(code & 0xFF));
        let deck = a.unwrap_or(0);
        match code >> 16 {
            1 => Self::MasterChanged {
                from: a,
                to: b.unwrap_or(0),
            },
            2 => Self::MasterStarted(deck),
            3 => Self::MasterJumped(deck),
            4 => Self::MasterBack(deck),
            5 => Self::SyncPressed,
            6 => Self::MasterStopped(deck),
            7 => Self::TempoMap(deck),
            8 => Self::Link,
            9 => Self::Set,
            _ => Self::Counted,
        }
    }

    /// What moved the clock when the master's beat was taken again on a
    /// pass (`realign`), in the order the causes are checked.
    pub(crate) fn of_master(m: usize, why: Realign) -> Self {
        if why.changed {
            Self::MasterChanged {
                from: why.before,
                to: m,
            }
        } else if why.started {
            Self::MasterStarted(m)
        } else if why.back {
            Self::MasterBack(m)
        } else if why.jumped {
            Self::MasterJumped(m)
        } else if why.asked {
            Self::SyncPressed
        } else if !why.playing {
            Self::MasterStopped(m)
        } else if why.variable {
            Self::TempoMap(m)
        } else {
            Self::Counted
        }
    }
}

/// Why the clock takes the master's beat on a pass.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)] // Reason: one flag per cause, read in their order.
pub(crate) struct Realign {
    pub before: Option<usize>,
    pub changed: bool,
    pub started: bool,
    pub back: bool,
    pub jumped: bool,
    pub asked: bool,
    pub playing: bool,
    pub variable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_move_reads_back_from_its_code() {
        let all = [
            ClockCause::Counted,
            ClockCause::MasterChanged {
                from: Some(0),
                to: 2,
            },
            ClockCause::MasterChanged { from: None, to: 3 },
            ClockCause::MasterStarted(1),
            ClockCause::MasterJumped(4),
            ClockCause::MasterBack(0),
            ClockCause::SyncPressed,
            ClockCause::MasterStopped(2),
            ClockCause::TempoMap(1),
            ClockCause::Link,
            ClockCause::Set,
        ];
        for m in all {
            assert_eq!(ClockCause::from_code(m.code()), m, "{m:?}");
        }
        assert_eq!(ClockCause::from_code(77 << 16), ClockCause::Counted);
    }

    #[test]
    fn a_new_master_is_named_before_any_other_cause() {
        let why = Realign {
            before: Some(0),
            changed: true,
            started: true,
            jumped: true,
            playing: true,
            ..Realign::default()
        };
        assert_eq!(
            ClockCause::of_master(2, why),
            ClockCause::MasterChanged {
                from: Some(0),
                to: 2
            }
        );
        let jumped = Realign {
            jumped: true,
            asked: true,
            playing: true,
            ..Realign::default()
        };
        assert_eq!(
            ClockCause::of_master(0, jumped),
            ClockCause::MasterJumped(0)
        );
        let steady = Realign {
            playing: true,
            ..Realign::default()
        };
        assert_eq!(ClockCause::of_master(0, steady), ClockCause::Counted);
    }
}

//! Which of the chosen tracks an analysis takes: all of them again, the ones
//! never analysed, or those never analysed or analysed by an older version.

use fades_library::ANALYSIS_VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    /// Every track, calculated again.
    All,
    /// Tracks whose analysis is missing.
    Missing,
    /// Missing, or made by an older analysis version.
    Outdated,
}

/// What the analysis of one track knows: whether it ran and by which version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct State {
    pub analyzed: bool,
    pub version: Option<u32>,
}

impl State {
    fn is_missing(self) -> bool {
        !self.analyzed
    }

    /// Analysed, but by an older version (or one never stamped, as an import's).
    fn is_old(self, current: u32) -> bool {
        self.analyzed && self.version.is_none_or(|v| v < current)
    }

    pub(super) fn wanted(self, scope: Scope, current: u32) -> bool {
        match scope {
            Scope::All => true,
            Scope::Missing => self.is_missing(),
            Scope::Outdated => self.is_missing() || self.is_old(current),
        }
    }
}

/// How many tracks each choice would process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Counts {
    pub all: usize,
    pub missing: usize,
    pub outdated: usize,
}

impl Counts {
    pub(super) fn of(&self, scope: Scope) -> usize {
        match scope {
            Scope::All => self.all,
            Scope::Missing => self.missing,
            Scope::Outdated => self.outdated,
        }
    }
}

pub(super) fn counts(states: &[State]) -> Counts {
    counts_for(states, ANALYSIS_VERSION)
}

fn counts_for(states: &[State], current: u32) -> Counts {
    let n = |scope| states.iter().filter(|s| s.wanted(scope, current)).count();
    Counts {
        all: n(Scope::All),
        missing: n(Scope::Missing),
        outdated: n(Scope::Outdated),
    }
}

/// The ids (in order) the scope takes.
pub(super) fn select(tracks: &[(i64, State)], scope: Scope, current: u32) -> Vec<i64> {
    tracks
        .iter()
        .filter(|(_, s)| s.wanted(scope, current))
        .map(|&(id, _)| id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: State = State {
        analyzed: true,
        version: Some(2),
    };
    const OLD: State = State {
        analyzed: true,
        version: Some(1),
    };
    const UNSTAMPED: State = State {
        analyzed: true,
        version: None,
    };
    const NONE: State = State {
        analyzed: false,
        version: None,
    };

    fn tracks() -> Vec<(i64, State)> {
        vec![(1, NEW), (2, OLD), (3, NONE), (4, UNSTAMPED)]
    }

    #[test]
    fn all_takes_every_track() {
        assert_eq!(select(&tracks(), Scope::All, 2), vec![1, 2, 3, 4]);
    }

    #[test]
    fn missing_takes_only_the_unanalysed() {
        assert_eq!(select(&tracks(), Scope::Missing, 2), vec![3]);
    }

    #[test]
    fn outdated_takes_missing_and_older_versions() {
        assert_eq!(select(&tracks(), Scope::Outdated, 2), vec![2, 3, 4]);
        assert_eq!(select(&tracks(), Scope::Outdated, 1), vec![3, 4]);
    }

    #[test]
    fn counts_match_the_selection() {
        let states: Vec<State> = tracks().into_iter().map(|(_, s)| s).collect();
        let c = counts_for(&states, 2);
        assert_eq!((c.all, c.missing, c.outdated), (4, 1, 3));
        assert_eq!(c.of(Scope::Outdated), 3);
        assert_eq!(counts_for(&[NEW], 2).outdated, 0);
    }
}

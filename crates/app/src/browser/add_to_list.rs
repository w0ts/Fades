//! Adding tracks to a playlist that already holds some of them: which ones
//! are new, and what the question says. The rules, without drawing
//! (`add_to_list_view` asks and adds).

use std::collections::HashSet;

/// Tracks to add of which some are in the playlist already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Already {
    /// The tracks the playlist does not hold yet, in their order.
    pub fresh: Vec<i64>,
    /// How many of the tracks it holds already.
    pub held: usize,
    /// How many tracks are added.
    pub total: usize,
}

/// What adding `tracks` to a playlist holding `list` asks first; `None`
/// when it holds none of them, and they are added at once.
pub(super) fn already(tracks: &[i64], list: &[i64]) -> Option<Already> {
    let held: HashSet<i64> = list.iter().copied().collect();
    let fresh: Vec<i64> = tracks
        .iter()
        .copied()
        .filter(|t| !held.contains(t))
        .collect();
    (fresh.len() < tracks.len()).then(|| Already {
        held: tracks.len() - fresh.len(),
        total: tracks.len(),
        fresh,
    })
}

impl Already {
    /// The question's text, for the playlist called `name`.
    pub(super) fn text(&self, name: &str) -> String {
        let template = match (self.held == self.total, self.held == 1) {
            (true, true) => "{held} track is already in “{name}”.",
            (true, false) => "{held} tracks are already in “{name}”.",
            (false, true) => "{held} of {total} tracks is already in “{name}”.",
            (false, false) => "{held} of {total} tracks are already in “{name}”.",
        };
        crate::i18n::tr(template)
            .replace("{held}", &self.held.to_string())
            .replace("{total}", &self.total.to_string())
            .replace("{name}", name)
    }

    /// Whether "Skip those" is offered: some tracks are new.
    pub(super) fn can_skip(&self) -> bool {
        !self.fresh.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_the_playlist_does_not_hold_are_added_without_a_question() {
        assert_eq!(already(&[1, 2], &[3, 4]), None);
        assert_eq!(already(&[1], &[]), None);
        assert_eq!(already(&[], &[1]), None);
    }

    #[test]
    fn tracks_it_holds_are_counted_and_the_new_ones_kept_in_order() {
        let some = already(&[5, 1, 6, 2, 7], &[2, 9, 1]).expect("asks");
        assert_eq!(some.fresh, [5, 6, 7]);
        assert_eq!((some.held, some.total), (2, 5));
        assert!(some.can_skip());
        let all = already(&[1, 2], &[2, 1]).expect("asks");
        assert!(
            all.fresh.is_empty() && !all.can_skip(),
            "nothing to skip to"
        );
    }

    #[test]
    fn the_question_says_how_many_are_there_already() {
        let text = |tracks: &[i64], list: &[i64]| already(tracks, list).unwrap().text("Peak");
        assert_eq!(text(&[1], &[1]), "1 track is already in “Peak”.");
        assert_eq!(text(&[1, 2], &[1, 2]), "2 tracks are already in “Peak”.");
        assert_eq!(
            text(&[1, 2, 3, 4, 5], &[1]),
            "1 of 5 tracks is already in “Peak”."
        );
        assert_eq!(
            text(&[1, 2, 3, 4, 5], &[1, 2, 3]),
            "3 of 5 tracks are already in “Peak”."
        );
    }
}

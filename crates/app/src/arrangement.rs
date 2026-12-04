//! Where decks and mixer strips go. Decks sit in rows of two (A B, then
//! C D), each row with its mixer strips between them. A live input on deck C
//! or D needs no deck panel: its place in the row stays empty, its strip
//! stays in the row's mixer. When both C and D are live inputs their row
//! disappears and their strips join the first mixer row on the outer side
//! (C A B D).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrangement {
    /// Per row: the deck panels on the left and on the right (none where a
    /// live input left).
    pub decks: Vec<[Option<usize>; 2]>,
    /// Per row: the mixer strips, left to right.
    pub mixer: Vec<Vec<usize>>,
}

/// Whether `deck` is shown as a mixer strip only.
pub fn folded(deck: usize, deck_count: usize, live: &[bool]) -> bool {
    deck >= 2 && deck < deck_count && live.get(deck).copied().unwrap_or(false)
}

pub fn arrange(deck_count: usize, live: &[bool]) -> Arrangement {
    let rows = (deck_count / 2).max(1);
    let fold = |d: usize| folded(d, deck_count, live);
    let mut decks = Vec::new();
    let mut mixer = Vec::new();
    let mut outer = Vec::new();
    for row in 0..rows {
        let both = [2 * row, 2 * row + 1];
        let pair = both.map(|d| (!fold(d)).then_some(d));
        if row > 0 && pair.iter().all(Option::is_none) {
            outer.extend(both);
            continue;
        }
        decks.push(pair);
        mixer.push(both.to_vec());
    }
    if let Some(first) = mixer.first_mut() {
        // Even decks (C) go on the left, odd ones (D) on the right.
        for &d in outer.iter().filter(|&&d| d % 2 == 0).rev() {
            first.insert(0, d);
        }
        first.extend(outer.iter().filter(|&&d| d % 2 == 1));
    }
    Arrangement { decks, mixer }
}

/// The deck whose place on `side` of a row holding `pair` a live input
/// left empty (the decks of row r are 2r and 2r + 1).
pub fn left_empty(pair: [Option<usize>; 2], side: usize) -> Option<usize> {
    if pair[side].is_some() {
        return None;
    }
    let other = pair[1 - side]?;
    Some(other / 2 * 2 + side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_live_inputs_the_rows_stay() {
        let a = arrange(4, &[false; 4]);
        assert_eq!(a.decks, vec![[Some(0), Some(1)], [Some(2), Some(3)]]);
        assert_eq!(a.mixer, vec![vec![0, 1], vec![2, 3]]);
        assert_eq!(arrange(2, &[false; 4]).mixer, vec![vec![0, 1]]);
    }

    #[test]
    fn live_c_and_d_join_the_first_mixer_row_outside() {
        let a = arrange(4, &[false, false, true, true]);
        assert_eq!(a.decks, vec![[Some(0), Some(1)]], "the empty row goes");
        assert_eq!(a.mixer, vec![vec![2, 0, 1, 3]]);
    }

    #[test]
    fn one_live_input_leaves_a_gap_in_its_row() {
        let a = arrange(4, &[false, false, false, true]);
        assert_eq!(a.decks, vec![[Some(0), Some(1)], [Some(2), None]]);
        assert_eq!(
            a.mixer,
            vec![vec![0, 1], vec![2, 3]],
            "D's strip stays in its row, right of C's"
        );
        assert_eq!(left_empty(a.decks[1], 1), Some(3), "D's place, empty");
        assert_eq!(left_empty(a.decks[1], 0), None, "C is there");
        let c = arrange(4, &[false, false, true, false]);
        assert_eq!(left_empty(c.decks[1], 0), Some(2));
    }

    #[test]
    fn decks_a_and_b_keep_their_panels_when_live() {
        let a = arrange(4, &[true, true, false, false]);
        assert_eq!(a.mixer, vec![vec![0, 1], vec![2, 3]]);
        assert!(
            !folded(3, 2, &[false, false, false, true]),
            "no deck D in a two-deck set"
        );
    }
}

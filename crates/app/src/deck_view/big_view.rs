//! The deck's big view, the same on the four decks: its look (the
//! waveform or the stem lanes, or hidden), where it is, and where the
//! stems' controls go. The rules, without drawing.

use serde::{Deserialize, Serialize};

use super::parts::{DeckParts, row_lead};
use super::{DeckSize, WaveAbove};

/// The deck's one big view, next to the small whole-track strip: in the
/// deck, or above the decks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BigView {
    /// The zoomed waveform.
    Waveform,
    /// One lane per stem, with its controls; the waveform for a track
    /// without stems.
    #[default]
    StemLanes,
    Off,
}

impl BigView {
    /// Every view, for the tests that go through them (the panel offers
    /// the waveform as its modes, and hidden as a position).
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Waveform, Self::StemLanes, Self::Off];

    pub fn name(self) -> &'static str {
        match self {
            Self::Waveform => "Waveform",
            Self::StemLanes => "Stem lanes",
            Self::Off => "Hidden",
        }
    }

    /// What shows: the lanes need a track with stems (and room, `lanes`);
    /// without them the waveform shows.
    pub fn shown(self, lanes: bool) -> Self {
        match self {
            Self::StemLanes if !lanes => Self::Waveform,
            view => view,
        }
    }

    /// The view a position brings back when it was hidden: the lanes
    /// while stems are switched on (`stems`), else the waveform.
    pub fn unhidden(self, stems: bool) -> Self {
        match self {
            Self::Off if stems => Self::StemLanes,
            Self::Off => Self::Waveform,
            view => view,
        }
    }

    /// The view of parts saved before there was one: they had a switch for
    /// the waveform and one for the lanes, the lanes over the waveform.
    pub(super) fn of_switches(waveform: bool, lanes: bool) -> Self {
        match (waveform, lanes) {
            (_, true) => Self::StemLanes,
            (true, false) => Self::Waveform,
            (false, false) => Self::Off,
        }
    }
}

/// Where the stems' controls go: on the big view wherever it is (in front
/// of its lanes or waveform in the deck or in the strip above the decks),
/// or on a row of their own in the deck. A hidden big view leaves them in
/// the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StemPlace {
    OnBigView,
    InDeck,
}

impl StemPlace {
    pub const ALL: [Self; 2] = [Self::OnBigView, Self::InDeck];

    pub fn name(self) -> &'static str {
        match self {
            Self::OnBigView => "In big waveform",
            Self::InDeck => "In deck",
        }
    }

    /// Where the controls went before they had a place of their own: on
    /// the big view in the deck, in the deck under a big view above it.
    pub fn of_position(wave: WaveAbove) -> Self {
        match wave {
            WaveAbove::Off => Self::OnBigView,
            WaveAbove::Small | WaveAbove::Big => Self::InDeck,
        }
    }
}

/// Whether a deck of `size` has a big view to place: Micro and Essential
/// have none.
fn has_big_view(size: DeckSize) -> bool {
    matches!(size.base(), DeckSize::Full | DeckSize::Advanced)
}

/// Whether a deck going from `before` to `after` had its size picked
/// rather than its big view placed: another size, the big view where it
/// was.
pub fn size_picked(before: DeckSize, after: DeckSize) -> bool {
    before.base() != after.base() && before.wave_above() == after.wave_above()
}

/// The decks' sizes and parts with one big view for all of them: deck
/// `from`'s look (or hidden) and stems' controls' place on every deck, and one position on every
/// deck that has a big view. The position is `from`'s, or when its size
/// was just picked (`size_picked`) the other decks' first, so a deck
/// coming back to Full takes the one they share. Decks without a big view
/// keep their size. Settings saved with a big view per deck read so too,
/// from deck A.
pub fn one_big_view<const N: usize>(
    (sizes, parts): ([DeckSize; N], [DeckParts; N]),
    from: usize,
    size_picked: bool,
) -> ([DeckSize; N], [DeckParts; N]) {
    let others = (0..N).filter(|&d| row_lead(d) != row_lead(from));
    let order: Vec<usize> = if size_picked {
        others.chain([from]).collect()
    } else {
        std::iter::once(from).chain(others).collect()
    };
    let place = order
        .into_iter()
        .map(|d| sizes[d])
        .find(|&size| has_big_view(size))
        .map(DeckSize::wave_above);
    let sizes = sizes.map(|size| match place {
        Some(wave) if has_big_view(size) => size.with_wave(wave),
        _ => size,
    });
    let from = parts[from];
    let parts = parts.map(|p| DeckParts {
        big_view: from.big_view,
        stem_controls: from.stem_controls,
        ..p
    });
    (sizes, parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lanes_need_stems_and_show_the_waveform_without() {
        assert_eq!(BigView::StemLanes.shown(true), BigView::StemLanes);
        assert_eq!(BigView::StemLanes.shown(false), BigView::Waveform);
        assert_eq!(BigView::Waveform.shown(true), BigView::Waveform);
        assert_eq!(BigView::Off.shown(true), BigView::Off);
    }

    #[test]
    fn a_hidden_view_comes_back_as_the_lanes_while_stems_are_on() {
        assert_eq!(BigView::Off.unhidden(true), BigView::StemLanes);
        assert_eq!(BigView::Off.unhidden(false), BigView::Waveform);
        for view in [BigView::Waveform, BigView::StemLanes] {
            assert_eq!(view.unhidden(true), view);
            assert_eq!(view.unhidden(false), view);
        }
    }

    fn layouts(sizes: [DeckSize; 4], views: [BigView; 4]) -> ([DeckSize; 4], [DeckParts; 4]) {
        (sizes, views.map(|v| DeckParts::default().with_big_view(v)))
    }

    fn views(parts: [DeckParts; 4]) -> [BigView; 4] {
        parts.map(|p| p.big_view)
    }

    #[test]
    fn the_four_decks_share_one_big_view() {
        use BigView::{Off, StemLanes, Waveform};
        use DeckSize::*;
        let above = ParallelFull;
        // Deck C hides it and puts it above: all four, but the Micro row's
        // size.
        let (sizes, parts) = one_big_view(
            layouts(
                [Full, Full, above, Micro],
                [StemLanes, StemLanes, Off, Waveform],
            ),
            2,
            false,
        );
        assert_eq!(sizes, [above, above, above, Micro]);
        assert_eq!(views(parts), [Off; 4]);
        // Advanced keeps its panel, above too.
        let (sizes, _) = one_big_view(
            layouts(
                [ParallelSlim, ParallelSlim, Advanced, Advanced],
                [Waveform; 4],
            ),
            0,
            false,
        );
        assert_eq!(
            sizes,
            [
                ParallelSlim,
                ParallelSlim,
                ParallelSlimAdvanced,
                ParallelSlimAdvanced
            ]
        );
    }

    #[test]
    fn the_controls_read_where_they_were_before_they_had_a_place() {
        assert_eq!(StemPlace::of_position(WaveAbove::Off), StemPlace::OnBigView);
        assert_eq!(StemPlace::of_position(WaveAbove::Small), StemPlace::InDeck);
        assert_eq!(StemPlace::of_position(WaveAbove::Big), StemPlace::InDeck);
    }

    #[test]
    fn the_stem_controls_place_is_shared_too() {
        let mut decks = layouts([DeckSize::Full; 4], [BigView::StemLanes; 4]);
        decks.1[2] = decks.1[2].with_stem_place(StemPlace::InDeck);
        let (_, parts) = one_big_view(decks, 2, false);
        assert!(
            parts
                .iter()
                .all(|p| p.stem_controls == Some(StemPlace::InDeck))
        );
        let (_, parts) = one_big_view(decks, 0, false);
        assert!(
            parts.iter().all(|p| p.stem_controls.is_none()),
            "A's: none set"
        );
    }

    #[test]
    fn a_deck_picked_back_to_full_takes_the_shared_position() {
        use BigView::Waveform;
        use DeckSize::*;
        let picked = layouts([ParallelFull, ParallelFull, Full, Full], [Waveform; 4]);
        let (sizes, _) = one_big_view(picked, 2, true);
        assert_eq!(sizes, [ParallelFull; 4], "C and D take A's");
        let (sizes, _) = one_big_view(picked, 2, false);
        assert_eq!(sizes, [Full; 4], "a position picked on C goes to all");
        // Picking Micro leaves the others where they are.
        let micro = layouts([ParallelFull, ParallelFull, Micro, Micro], [Waveform; 4]);
        let (sizes, _) = one_big_view(micro, 2, true);
        assert_eq!(sizes, [ParallelFull, ParallelFull, Micro, Micro]);
        // No deck has a big view to place: the sizes stay.
        let none = layouts([Micro, Micro, Essential, Essential], [Waveform; 4]);
        assert_eq!(one_big_view(none, 0, false).0, none.0);
    }

    #[test]
    fn a_size_is_picked_when_the_big_view_stays_where_it_was() {
        use DeckSize::*;
        assert!(size_picked(Micro, Full), "back to Full");
        assert!(size_picked(Full, Advanced), "the panel opened");
        assert!(size_picked(ParallelFull, ParallelFullAdvanced));
        assert!(!size_picked(Micro, ParallelFull), "placed above from Micro");
        assert!(!size_picked(Full, ParallelSlim), "placed above");
        assert!(!size_picked(Full, Full));
    }

    #[test]
    fn settings_with_a_big_view_per_deck_read_deck_a_s() {
        use BigView::{Off, StemLanes, Waveform};
        use DeckSize::*;
        let saved = layouts(
            [Micro, Micro, ParallelSlim, ParallelSlim],
            [Waveform, Waveform, Off, StemLanes],
        );
        let (sizes, parts) = one_big_view(saved, 0, false);
        assert_eq!(views(parts), [Waveform; 4], "deck A's look");
        assert_eq!(
            sizes,
            [Micro, Micro, ParallelSlim, ParallelSlim],
            "the first position there is"
        );
    }
}

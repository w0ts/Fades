//! The deck's big view, the same on the four decks: its look (the
//! waveform or the stem lanes, or hidden), where it is, and where the
//! stems' controls go. The rules, without drawing.

use serde::{Deserialize, Serialize};

use super::parts::DeckParts;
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
            Self::StemLanes => "Stem lanes when available",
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

/// Whether a deck of `size` has a big view in the deck too: Micro shows
/// its big view only in the strip above the decks (the User, 2026-12-21),
/// so the shared one is taken from a deck that has it in both places.
fn has_big_view(size: DeckSize) -> bool {
    matches!(
        size.base(),
        DeckSize::Essential | DeckSize::Full | DeckSize::Advanced
    )
}

/// Whether the position `position` gives a deck of `size` a big view:
/// above the decks every size, in the deck all but Micro (no room in its
/// card); the position stays the decks' choice either way.
pub fn position_shows(size: DeckSize, position: WaveAbove) -> bool {
    position != WaveAbove::Off || has_big_view(size)
}

/// Where the Big View position action puts the big view, now at
/// `position` (`hidden` when hidden): above the decks goes back in the
/// deck; in the deck or hidden goes above, in the strip last picked
/// (`above_size`, small or big).
pub fn position_toggled(position: WaveAbove, hidden: bool, above_size: WaveAbove) -> WaveAbove {
    match (position, above_size) {
        (WaveAbove::Small | WaveAbove::Big, _) if !hidden => WaveAbove::Off,
        (_, WaveAbove::Off) => WaveAbove::Big,
        (_, above) => above,
    }
}

/// The deck whose big view the decks share: the first that has one
/// (deck A when none has).
pub fn big_view_deck(sizes: &[DeckSize]) -> usize {
    sizes.iter().position(|&s| has_big_view(s)).unwrap_or(0)
}

/// A deck's size and parts as saved, the size alone and the position in
/// the parts: an earlier parallel size joined both, and reads as its size
/// with its position.
pub fn split(size: DeckSize, parts: DeckParts) -> (DeckSize, DeckParts) {
    match size.saved_position() {
        Some(position) => (size.base(), parts.with_position(position)),
        None => (size, parts),
    }
}

/// The decks' sizes and parts as saved ([`split`]), with one position for
/// all: settings saved with the position in the sizes read the first one
/// a deck with a big view had (deck A's when none has), the picture they
/// showed.
pub fn split_all<const N: usize>(
    (sizes, parts): ([DeckSize; N], [DeckParts; N]),
) -> ([DeckSize; N], [DeckParts; N]) {
    if sizes.iter().all(|s| s.saved_position().is_none()) {
        return (sizes, parts);
    }
    let split: [_; N] = std::array::from_fn(|d| split(sizes[d], parts[d]));
    let shared = split[big_view_deck(&sizes)].1;
    (
        split.map(|(size, _)| size),
        split.map(|(_, p)| DeckParts {
            position: shared.position,
            above_size: shared.above_size,
            ..p
        }),
    )
}

/// The decks' parts with one big view for all of them: deck `from`'s look
/// (or hidden), position and stems' controls' place on every deck. The
/// sizes are not touched: a deck without a big view to place keeps the
/// position for when it grows back. Settings saved with
/// a big view per deck read so too, from deck A.
pub fn one_big_view<const N: usize>(parts: [DeckParts; N], from: usize) -> [DeckParts; N] {
    let from = parts[from];
    parts.map(|p| DeckParts {
        big_view: from.big_view,
        paired_lanes: from.paired_lanes,
        stem_controls: from.stem_controls,
        position: from.position,
        above_size: from.above_size,
        ..p
    })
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

    fn layouts(views: [BigView; 4]) -> [DeckParts; 4] {
        views.map(|v| DeckParts::default().with_big_view(v))
    }

    fn views(parts: [DeckParts; 4]) -> [BigView; 4] {
        parts.map(|p| p.big_view)
    }

    #[test]
    fn the_four_decks_share_one_big_view() {
        use BigView::{Off, StemLanes, Waveform};
        // Deck C hides it and puts it above: all four.
        let mut parts = layouts([StemLanes, StemLanes, Off, Waveform]);
        parts[2] = parts[2].with_position(WaveAbove::Small);
        let shared = one_big_view(parts, 2);
        assert_eq!(views(shared), [Off; 4]);
        assert!(shared.iter().all(|p| p.position == WaveAbove::Small));
        assert!(shared.iter().all(|p| p.above_size == WaveAbove::Small));
    }

    #[test]
    fn a_size_never_moves_the_big_view_and_a_position_never_resizes() {
        use DeckSize::{Advanced, Essential, Full, Micro};
        use WaveAbove::{Big, Off, Small};
        for size in [Essential, Full, Advanced] {
            for wave in WaveAbove::ALL {
                assert!(position_shows(size, wave), "{size:?} {wave:?}");
            }
        }
        // The User, 2026-12-21: a Micro deck has its big waveform outside
        // the deck, in the small or the big strip; in the deck, none.
        assert!(position_shows(Micro, Small));
        assert!(position_shows(Micro, Big));
        assert!(!position_shows(Micro, Off), "no room in its card");
        // Full, Big, Essential, Full: the position stays Big.
        let parts = DeckParts::default().with_position(Big);
        for size in [Full, Essential, Full] {
            assert_eq!(split(size, parts), (size, parts));
        }
    }

    #[test]
    fn the_parallel_sizes_read_as_a_size_and_a_position() {
        use DeckSize::*;
        use WaveAbove::{Big, Off, Small};
        let parts = DeckParts::default().with_position(Off);
        for (old, size, wave) in [
            (ParallelSlim, Full, Small),
            (ParallelFull, Full, Big),
            (ParallelSlimAdvanced, Advanced, Small),
            (ParallelFullAdvanced, Advanced, Big),
            (Full, Full, Off),
            (Advanced, Advanced, Off),
            (Micro, Micro, Off),
            (Essential, Essential, Off),
        ] {
            let (read, p) = split(old, parts);
            assert_eq!((read, p.position), (size, wave), "{old:?}");
            assert_eq!(read.advanced(), old.advanced(), "{old:?}: the panel");
        }
        assert_eq!(split(ParallelSlim, parts).1.above_size, Small, "remembered");
        assert_eq!(split(Full, parts).1.above_size, Big, "the default strip");
    }

    #[test]
    fn settings_with_the_position_in_the_sizes_read_the_picture_they_showed() {
        use DeckSize::*;
        use WaveAbove::{Off, Small};
        let parts = [DeckParts::default().with_position(Off); 4];
        let (sizes, read) = split_all(([Micro, Micro, ParallelSlim, ParallelSlim], parts));
        assert_eq!(sizes, [Micro, Micro, Full, Full]);
        assert!(
            read.iter().all(|p| p.position == Small),
            "the first position there is"
        );
        let (sizes, read) = split_all(([Full, Full, ParallelSlim, ParallelSlim], parts));
        assert_eq!(sizes, [Full; 4]);
        assert!(read.iter().all(|p| p.position == Off), "deck A's");
        // Settings saved with the position in the parts stay as they are.
        let mut new = parts;
        new[0] = new[0].with_position(Small);
        assert_eq!(split_all(([Micro; 4], new)), ([Micro; 4], new));
    }

    #[test]
    fn the_controls_read_where_they_were_before_they_had_a_place() {
        assert_eq!(StemPlace::of_position(WaveAbove::Off), StemPlace::OnBigView);
        assert_eq!(StemPlace::of_position(WaveAbove::Small), StemPlace::InDeck);
        assert_eq!(StemPlace::of_position(WaveAbove::Big), StemPlace::InDeck);
    }

    #[test]
    fn the_stem_controls_place_is_shared_too() {
        let mut decks = layouts([BigView::StemLanes; 4]);
        decks[2] = decks[2].with_stem_place(StemPlace::InDeck);
        let parts = one_big_view(decks, 2);
        assert!(
            parts
                .iter()
                .all(|p| p.stem_controls == Some(StemPlace::InDeck))
        );
        let parts = one_big_view(decks, 0);
        assert!(
            parts.iter().all(|p| p.stem_controls.is_none()),
            "A's: none set"
        );
    }

    #[test]
    fn the_shared_big_view_is_the_first_deck_s_that_has_one() {
        use DeckSize::*;
        assert_eq!(big_view_deck(&[Micro, Micro, Full, Full]), 2);
        assert_eq!(big_view_deck(&[ParallelFull; 4]), 0);
        assert_eq!(big_view_deck(&[Micro, Micro, Essential, Essential]), 2);
        assert_eq!(big_view_deck(&[Micro; 4]), 0);
    }

    #[test]
    fn the_position_action_goes_in_and_out_and_remembers_the_strip() {
        use WaveAbove::{Big, Off, Small};
        for above in [Small, Big] {
            assert_eq!(position_toggled(Off, false, above), above, "out: {above:?}");
            assert_eq!(position_toggled(above, false, above), Off, "back in");
            for wave in WaveAbove::ALL {
                assert_eq!(position_toggled(wave, true, above), above, "hidden: out");
            }
        }
        assert_eq!(
            position_toggled(Off, false, Off),
            Big,
            "a strip is small or big"
        );
    }
}

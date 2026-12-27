//! The big waveform of a row's decks: one choice says whether it shows and
//! where, and the rest follows from it: whether it is split by stem, and
//! where the stems' controls go. The rules, without drawing.

use serde::{Deserialize, Serialize};

use super::DeckSize;
use super::parts::DeckParts;

/// The decks' big waveform, next to the small whole-track strip (the User,
/// 2026-12-25: one choice).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BigWave {
    Off,
    /// In each deck, split by stem, with the stems' controls on it.
    InDeck,
    /// A strip per deck above the decks, split by stem; the stems' controls
    /// on it when it is tall enough, else in the deck.
    Above,
    /// A strip per deck above the decks, never split by stem: less to read
    /// while mixing. The stems' controls are in the decks.
    AboveWhole,
    /// The two decks of a row in one strip above the decks: the first
    /// deck's whole waveform as a half wave above a line, the second's
    /// below. The stems' controls are in the decks.
    Interleaved,
}

impl BigWave {
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::InDeck,
        Self::Above,
        Self::AboveWhole,
        Self::Interleaved,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::InDeck => "In deck",
            Self::Above => "Above, stems",
            Self::AboveWhole => "Above, whole",
            Self::Interleaved => "Interleaved",
        }
    }

    /// Whether it is in a strip above the decks.
    pub fn above(self) -> bool {
        matches!(self, Self::Above | Self::AboveWhole | Self::Interleaved)
    }

    /// Whether a track's stems split it, a lane each.
    pub fn splits(self) -> bool {
        matches!(self, Self::InDeck | Self::Above)
    }

    /// What shows of a deck with `stems` or without.
    pub fn shown(self, stems: bool) -> BigView {
        match self {
            Self::Off => BigView::Off,
            wave if stems && wave.splits() => BigView::StemLanes,
            _ => BigView::Waveform,
        }
    }

    /// Whether a deck of `size` has a big waveform with this choice: a
    /// Micro deck has no room for one in its card (the User, 2026-12-21).
    pub fn shows_in(self, size: DeckSize) -> bool {
        self != Self::InDeck || has_big_view(size)
    }
}

/// What a deck draws as its big view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BigView {
    /// The zoomed waveform.
    Waveform,
    /// One lane per stem.
    StemLanes,
    Off,
}

/// Whether a deck of `size` can have a big view in the deck.
fn has_big_view(size: DeckSize) -> bool {
    size.base() != DeckSize::Micro
}

/// The deck whose big view the decks share: the first that has one
/// (deck A when none has).
pub fn big_view_deck(sizes: &[DeckSize]) -> usize {
    sizes.iter().position(|&s| has_big_view(s)).unwrap_or(0)
}

/// A deck's size and parts as saved, the size alone and the big waveform's
/// place in the parts: an earlier parallel size joined both, and reads as
/// its size with the waveform above the decks (hidden stays hidden).
pub fn split(size: DeckSize, parts: DeckParts) -> (DeckSize, DeckParts) {
    let parts = if size.parallel() && parts.big_wave == BigWave::InDeck {
        parts.with_big_wave(BigWave::Above)
    } else {
        parts
    };
    (size.base(), parts)
}

/// The decks' sizes and parts as saved ([`split`]), with one big waveform
/// for all: settings saved with its place in the sizes read the first one
/// a deck with a big view had (deck A's when none has), the picture they
/// showed.
pub fn split_all<const N: usize>(
    (sizes, parts): ([DeckSize; N], [DeckParts; N]),
) -> ([DeckSize; N], [DeckParts; N]) {
    if !sizes.iter().any(|s| s.parallel()) {
        return (sizes, parts);
    }
    let split: [_; N] = std::array::from_fn(|d| split(sizes[d], parts[d]));
    let shared = split[big_view_deck(&sizes)].1;
    (
        split.map(|(size, _)| size),
        split.map(|(_, p)| {
            if p.big_wave == BigWave::Off || shared.big_wave == BigWave::Off {
                p
            } else {
                p.with_big_wave(shared.big_wave)
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use BigWave::{Above, AboveWhole, InDeck, Interleaved, Off};

    #[test]
    fn stems_split_the_big_waveform_unless_it_is_whole_or_interleaved() {
        for (wave, with_stems, without) in [
            (Off, BigView::Off, BigView::Off),
            (InDeck, BigView::StemLanes, BigView::Waveform),
            (Above, BigView::StemLanes, BigView::Waveform),
            (AboveWhole, BigView::Waveform, BigView::Waveform),
            (Interleaved, BigView::Waveform, BigView::Waveform),
        ] {
            assert_eq!(wave.shown(true), with_stems, "{wave:?}");
            assert_eq!(wave.shown(false), without, "{wave:?}");
        }
    }

    #[test]
    fn a_micro_deck_has_its_big_waveform_only_above_the_decks() {
        for size in [DeckSize::Essential, DeckSize::Full, DeckSize::Advanced] {
            assert!(BigWave::ALL.iter().all(|w| w.shows_in(size)), "{size:?}");
        }
        assert!(Above.shows_in(DeckSize::Micro) && Interleaved.shows_in(DeckSize::Micro));
        assert!(!InDeck.shows_in(DeckSize::Micro), "no room in its card");
    }

    #[test]
    fn the_parallel_sizes_read_as_a_size_with_the_waveform_above() {
        use DeckSize::*;
        let parts = DeckParts::default().with_big_wave(InDeck);
        for (old, size, wave) in [
            (ParallelSlim, Full, Above),
            (ParallelFull, Full, Above),
            (ParallelSlimAdvanced, Advanced, Above),
            (ParallelFullAdvanced, Advanced, Above),
            (Full, Full, InDeck),
            (Advanced, Advanced, InDeck),
            (Micro, Micro, InDeck),
            (Essential, Essential, InDeck),
        ] {
            let (read, p) = split(old, parts);
            assert_eq!((read, p.big_wave), (size, wave), "{old:?}");
            assert_eq!(read.advanced(), old.advanced(), "{old:?}: the panel");
        }
        let hidden = parts.with_big_wave(Off);
        assert_eq!(split(ParallelFull, hidden), (Full, hidden), "stays hidden");
    }

    #[test]
    fn settings_with_the_position_in_the_sizes_read_the_picture_they_showed() {
        use DeckSize::*;
        let parts = [DeckParts::default().with_big_wave(InDeck); 4];
        let (sizes, read) = split_all(([Micro, Micro, ParallelSlim, ParallelSlim], parts));
        assert_eq!(sizes, [Micro, Micro, Full, Full]);
        assert!(read.iter().all(|p| p.big_wave == Above), "the first there");
        let (sizes, read) = split_all(([Full, Full, ParallelSlim, ParallelSlim], parts));
        assert_eq!(sizes, [Full; 4]);
        assert!(read.iter().all(|p| p.big_wave == InDeck), "deck A's");
        // Settings saved with it in the parts stay as they are.
        let mut new = parts;
        new[0] = new[0].with_big_wave(Interleaved);
        assert_eq!(split_all(([Micro; 4], new)), ([Micro; 4], new));
    }

    #[test]
    fn the_shared_big_view_is_the_first_deck_s_that_has_one() {
        use DeckSize::*;
        assert_eq!(big_view_deck(&[Micro, Micro, Full, Full]), 2);
        assert_eq!(big_view_deck(&[ParallelFull; 4]), 0);
        assert_eq!(big_view_deck(&[Micro, Micro, Essential, Essential]), 2);
        assert_eq!(big_view_deck(&[Micro; 4]), 0);
    }
}

//! An Essential deck keeps its big waveform in the strip above the decks,
//! in either row of four decks, with the small strip and the big one.

use super::layout::themed;
use crate::deck_view::{DeckSize, WaveAbove};

/// Four decks, row `essential` (0: A B, 1: C D) Essential and the other
/// Full, the big view above the decks at `wave`: which decks draw a strip.
fn strips_with(essential: usize, wave: WaveAbove) -> Vec<bool> {
    let mut h = themed("essential-deck-strips");
    h.app.settings.deck_count = 4;
    for (d, deck) in h.app.decks.iter_mut().enumerate() {
        let size = if d / 2 == essential {
            DeckSize::Essential
        } else {
            DeckSize::Full
        };
        deck.set_layout(size, deck.parts().with_position(wave));
    }
    for _ in 0..3 {
        h.frame();
    }
    h.app.decks[..4]
        .iter()
        .map(|d| d.strip_rect().is_some())
        .collect()
}

#[test]
fn essential_decks_keep_their_big_waveform_above_the_decks() {
    for essential in [0, 1] {
        for wave in [WaveAbove::Small, WaveAbove::Big] {
            assert_eq!(
                strips_with(essential, wave),
                [true; 4],
                "row {essential} Essential, {wave:?}: every deck its strip"
            );
        }
    }
}

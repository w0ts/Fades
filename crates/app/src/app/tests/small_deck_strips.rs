//! The small decks keep their big waveform in the strip above the decks:
//! Essential, and Micro too (the User, 2026-12-21: "yes if the big
//! waveform is set to be big or small outside of the deck"), in either row
//! of four decks, with the small strip and the big one, interleaved or
//! not. In the deck a Micro deck has none.

use super::layout::themed;
use crate::deck_view::{DeckSize, WaveAbove};

/// Four decks, row `small_row` (0: A B, 1: C D) at `small` and the other
/// Full, the big view at `wave`, the rows `interleaved` or not: which decks
/// draw a strip above the decks, and which draw a big waveform inside.
fn strips_with(
    small: DeckSize,
    small_row: usize,
    wave: WaveAbove,
    interleaved: bool,
) -> (Vec<bool>, Vec<bool>) {
    let mut h = themed("small-deck-strips");
    h.app.settings.deck_count = 4;
    for (d, deck) in h.app.decks.iter_mut().enumerate() {
        let size = if d / 2 == small_row {
            small
        } else {
            DeckSize::Full
        };
        let parts = deck
            .parts()
            .with_position(wave)
            .with_paired_lanes(interleaved);
        deck.set_layout(size, parts);
    }
    for _ in 0..3 {
        h.frame();
    }
    let decks = &h.app.decks[..4];
    (
        decks.iter().map(|d| d.strip_rect().is_some()).collect(),
        decks.iter().map(|d| d.wave_drawn.is_some()).collect(),
    )
}

#[test]
fn small_decks_keep_their_big_waveform_above_the_decks() {
    for small in [DeckSize::Essential, DeckSize::Micro] {
        for row in [0, 1] {
            for wave in [WaveAbove::Small, WaveAbove::Big] {
                for interleaved in [false, true] {
                    let (strips, inside) = strips_with(small, row, wave, interleaved);
                    let what = format!("{small:?} row {row}, {wave:?}, interleaved {interleaved}");
                    assert_eq!(strips, [true; 4], "{what}: every deck its strip");
                    assert_eq!(inside, [false; 4], "{what}: none inside");
                }
            }
        }
    }
}

#[test]
fn in_the_deck_a_micro_deck_has_no_big_waveform() {
    for row in [0, 1] {
        let (strips, inside) = strips_with(DeckSize::Micro, row, WaveAbove::Off, false);
        assert_eq!(strips, [false; 4], "row {row}: no strip above");
        let full: Vec<bool> = (0..4).map(|d| d / 2 != row).collect();
        assert_eq!(inside, full, "row {row}: only the Full decks inside");
    }
}

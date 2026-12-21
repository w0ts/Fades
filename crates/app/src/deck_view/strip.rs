//! The deck's strip above the decks (the big waveform or the stem lanes in
//! the parallel sizes): which decks get one and how tall, whether it takes
//! room, and the gutter at its left that names the deck.

use eframe::egui::{Pos2, Rect, pos2};

use super::heights::Kind;
use super::{BigView, WaveAbove};

/// The larger of two strips: none, small, big.
fn larger(a: WaveAbove, b: WaveAbove) -> WaveAbove {
    let rank = |w| match w {
        WaveAbove::Off => 0,
        WaveAbove::Small => 1,
        WaveAbove::Big => 2,
    };
    if rank(a) >= rank(b) { a } else { b }
}

/// The strip each deck is given, layout-wide. `asked` holds, for each deck
/// on display, the strip its own size asks for and shows (`Off` when it
/// asks for none, its big view is hidden or it is a live input), and
/// `None` for a deck not on display. As soon as one deck on display has a
/// strip, every deck on display gets one, as big as the biggest asked.
pub fn shared(asked: &[Option<WaveAbove>]) -> Vec<WaveAbove> {
    let biggest = asked.iter().flatten().copied().fold(WaveAbove::Off, larger);
    asked
        .iter()
        .map(|a| if a.is_some() { biggest } else { WaveAbove::Off })
        .collect()
}

/// The deck's kind with the strip it is `given`: a deck with a big view of
/// its own shows it in the strip instead, exactly as in the parallel sizes
/// (its card loses that view's room). A Micro deck shows its big view in
/// the strip too, its card unchanged (the User, 2026-12-21); sample decks
/// have none.
pub fn kind(own: Kind, given: WaveAbove) -> Kind {
    match own {
        Kind::Standard { small, wave_above } => Kind::Standard {
            small,
            wave_above: larger(wave_above, given),
        },
        Kind::Micro { wave_above } => Kind::Micro {
            wave_above: larger(wave_above, given),
        },
        Kind::Sample => Kind::Sample,
    }
}

/// The strip's height for `wave`: none in the deck.
pub fn wave_height(wave: WaveAbove) -> Option<f32> {
    match wave {
        WaveAbove::Off => None,
        WaveAbove::Small => Some(35.0),
        WaveAbove::Big => Some(91.0),
    }
}

/// The room between the deck's letter and the playhead.
pub const LETTER_GAP: f32 = 6.0;

/// The height of the strip, as tall as the size's strip (`wave`) whether or
/// not a track is loaded, so the rows never move on a load or an unload.
/// No strip when the big view is hidden or the deck is a live input.
pub fn height(wave: Option<f32>, view: BigView, live: bool) -> Option<f32> {
    if live || view == BigView::Off {
        return None;
    }
    wave
}

/// The letter's size in a strip `height` tall: as large as the small strip
/// allows, no larger than a small deck's own letter.
pub fn letter_size(height: f32) -> f32 {
    (height * 0.6).clamp(14.0, 24.0)
}

/// Where the deck's letter ends, right-aligned: just left of the playhead
/// at `playhead_x` in the strip's `rect`.
pub fn letter_end(rect: Rect, playhead_x: f32) -> Pos2 {
    pos2(playhead_x - LETTER_GAP, rect.center().y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck_view::DeckSize;
    use WaveAbove::{Big, Off, Small};

    #[test]
    fn one_strip_on_display_gives_every_deck_on_display_one_as_big_as_the_biggest() {
        // A and B big, C and D asking for none: all four get the big one.
        assert_eq!(
            shared(&[Some(Big), Some(Big), Some(Off), Some(Off)]),
            [Big; 4]
        );
        // A small, C big: the big one for all.
        assert_eq!(
            shared(&[Some(Small), Some(Off), Some(Big), Some(Off)]),
            [Big; 4]
        );
        assert_eq!(
            shared(&[Some(Off), Some(Small), Some(Off), Some(Off)]),
            [Small; 4]
        );
        // None asked: nobody gets one, each deck keeps its own size.
        assert_eq!(shared(&[Some(Off); 4]), [Off; 4]);
        // C and D not on display (two decks, or folded live inputs): they
        // neither give nor get one.
        assert_eq!(
            shared(&[Some(Off), Some(Small), None, None]),
            [Small, Small, Off, Off]
        );
        assert_eq!(shared(&[Some(Off), Some(Off), None, None]), [Off; 4]);
    }

    #[test]
    fn a_deck_given_a_strip_looks_as_with_its_own_position_there() {
        let of = |size, wave| Kind::of(size, wave, false);
        for (size, own, wave) in [
            (DeckSize::Full, Off, Big),
            (DeckSize::Advanced, Off, Big),
            (DeckSize::Full, Off, Small),
            (DeckSize::Full, Small, Big),
        ] {
            assert_eq!(
                kind(of(size, own), wave),
                of(size, wave),
                "{size:?} {own:?} {wave:?}"
            );
        }
        // Its own bigger strip stays; nothing given changes nothing.
        assert_eq!(
            kind(of(DeckSize::Full, Big), Small),
            of(DeckSize::Full, Big)
        );
        assert_eq!(
            kind(of(DeckSize::Advanced, Off), Off),
            of(DeckSize::Advanced, Off)
        );
        // Essential keeps its small header; a Micro deck takes the strip
        // too (the User, 2026-12-21: its big waveform outside the deck);
        // sample decks have no big view to move.
        assert_eq!(
            kind(of(DeckSize::Essential, Off), Big),
            Kind::Standard {
                small: true,
                wave_above: Big
            }
        );
        assert_eq!(
            kind(of(DeckSize::Micro, Off), Big),
            of(DeckSize::Micro, Big)
        );
        assert_eq!(
            kind(of(DeckSize::Micro, Big), Small),
            of(DeckSize::Micro, Big)
        );
        assert_eq!(kind(Kind::Sample, Big), Kind::Sample);
        assert_eq!(wave_height(Big), Some(91.0));
        assert_eq!(wave_height(Small), Some(35.0));
        assert_eq!(wave_height(Off), None);
    }

    #[test]
    fn the_strip_keeps_its_height_with_or_without_a_track() {
        // Nothing here asks whether a track is loaded: the strip is there.
        assert_eq!(height(Some(91.0), BigView::Waveform, false), Some(91.0));
        assert_eq!(height(Some(91.0), BigView::StemLanes, false), Some(91.0));
        assert_eq!(height(Some(35.0), BigView::Waveform, false), Some(35.0));
    }

    #[test]
    fn no_strip_without_a_parallel_size_a_big_view_or_on_a_live_input() {
        assert_eq!(height(None, BigView::Waveform, false), None);
        assert_eq!(height(Some(91.0), BigView::Off, false), None);
        assert_eq!(height(Some(91.0), BigView::Waveform, true), None);
    }

    #[test]
    fn the_letter_fits_both_strips() {
        assert!((letter_size(35.0) - 21.0).abs() < 1e-4, "small strip");
        assert!((letter_size(91.0) - 24.0).abs() < 1e-4, "big strip");
        assert!((letter_size(10.0) - 14.0).abs() < 1e-4, "never tiny");
        assert!(letter_size(35.0) + 4.0 < 35.0, "inside the small strip");
    }

    #[test]
    fn the_letter_ends_just_left_of_the_playhead() {
        let rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(510.0, 120.0));
        let end = letter_end(rect, 185.0);
        assert!((end.x - (185.0 - LETTER_GAP)).abs() < 1e-4);
        assert!((end.y - 70.0).abs() < 1e-4, "centred in the strip");
    }
}

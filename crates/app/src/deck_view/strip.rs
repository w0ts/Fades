//! The deck's strip above the decks (the big waveform or the stem lanes in
//! the parallel sizes): which decks get one and how tall, whether it takes
//! room, and the gutter at its left that names the deck.

use eframe::egui::{Pos2, Rect, pos2};

use super::heights::Kind;

/// Whether each deck is given a strip. `asked` holds, for each deck on
/// display, whether its own parts ask for one, and `None` for a deck not on
/// display. As soon as one deck on display has a strip, every deck on
/// display gets one.
pub fn shared(asked: &[Option<bool>]) -> Vec<bool> {
    let any = asked.contains(&Some(true));
    asked.iter().map(|a| any && a.is_some()).collect()
}

/// The deck's kind, `given` a strip or not: a deck with a big view of its
/// own shows it in the strip instead (its card loses that view's room). A
/// Micro deck shows its big view in the strip too (the User, 2026-12-21);
/// sample decks have none.
pub fn kind(own: Kind, given: bool) -> Kind {
    match own {
        Kind::Standard { small, above } => Kind::Standard {
            small,
            above: above || given,
        },
        Kind::Micro { above } => Kind::Micro {
            above: above || given,
        },
        Kind::Sample => Kind::Sample,
    }
}

/// A strip's usual height.
pub const USUAL: f32 = 91.0;

/// The least height a strip is dragged to.
pub const LEAST: f32 = 35.0;

/// The least height of a strip with the stems' controls on it, one in front
/// of each lane; a shorter one leaves them to the deck.
const CONTROLS_LEAST: f32 = 68.0;

/// What a strip above the decks has room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// The waveform or the lanes alone.
    Waves,
    /// The stems' controls too, in front of their lanes.
    Controls,
}

/// The room of a strip `height` tall.
pub fn room(height: f32) -> Room {
    if height >= CONTROLS_LEAST {
        Room::Controls
    } else {
        Room::Waves
    }
}

/// The most the strips grow, to their usual height.
pub const MAX_SCALE: f32 = 4.0;

/// The strip's height at the `scale` the User dragged, in whole points.
pub fn scaled(scale: f32) -> f32 {
    // (A hair more: a scale worked out from a height gives it back.)
    (USUAL * scale.min(MAX_SCALE) + 0.01).floor().max(LEAST)
}

/// The scale at which `count` strips are `total` tall together, as near as
/// their least and greatest heights allow.
pub fn scale_for(count: usize, total: f32) -> f32 {
    if count == 0 {
        1.0
    } else {
        (total / (count as f32 * USUAL)).clamp(LEAST / USUAL, MAX_SCALE)
    }
}

/// The room between the deck's letter and the playhead.
pub const LETTER_GAP: f32 = 6.0;

/// The letter's size in a strip `height` tall: as large as a short strip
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
    use crate::deck_view::{BigWave, DeckSize};

    #[test]
    fn one_strip_on_display_gives_every_deck_on_display_one() {
        let (yes, no) = (Some(true), Some(false));
        assert_eq!(shared(&[yes, yes, no, no]), [true; 4]);
        assert_eq!(shared(&[no, yes, no, no]), [true; 4]);
        assert_eq!(shared(&[no; 4]), [false; 4], "none asked");
        // C and D not on display (two decks, or folded live inputs): they
        // neither give nor get one.
        assert_eq!(shared(&[no, yes, None, None]), [true, true, false, false]);
        assert_eq!(shared(&[no, no, None, None]), [false; 4]);
    }

    #[test]
    fn a_deck_given_a_strip_looks_as_with_its_own_big_waveform_there() {
        let of = |size, wave| Kind::of(size, wave, false);
        for size in [
            DeckSize::Micro,
            DeckSize::Essential,
            DeckSize::Full,
            DeckSize::Advanced,
        ] {
            let (inside, above) = (of(size, BigWave::InDeck), of(size, BigWave::Above));
            assert_eq!(kind(inside, true), above, "{size:?}");
            assert_eq!(kind(inside, false), inside, "{size:?}: none given");
            assert_eq!(kind(above, false), above, "{size:?}: its own stays");
        }
        assert_eq!(kind(Kind::Sample, true), Kind::Sample);
    }

    #[test]
    fn dragged_strips_grow_and_shrink_within_their_limits() {
        assert_eq!(scaled(1.0), 91.0);
        assert_eq!(scaled(0.0), 35.0);
        assert_eq!(scaled(100.0), 364.0, "a saved value too large");
        // Every whole height comes back from its scale.
        for h in 35_u16..=364 {
            let h = f32::from(h);
            assert_eq!(scaled(scale_for(2, 2.0 * h)), h);
        }
        assert_eq!(scaled(scale_for(1, 5.0)), 35.0);
        assert!((scale_for(0, 50.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_stems_controls_fit_the_usual_strip_and_not_the_shortest() {
        assert_eq!([USUAL, 68.0].map(room), [Room::Controls; 2]);
        assert_eq!([67.0, LEAST].map(room), [Room::Waves; 2]);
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

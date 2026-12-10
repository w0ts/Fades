//! The compact hub, for a small or touch screen (a phone held wide, a
//! tablet): one screen, one thing. The main screen is the mixer, with a
//! column of buttons on its right: a button for each deck, the FX, the
//! library and the preferences. Each opens a screen of its own, over the
//! whole window, with a back button. The rules for which one is open live
//! here, apart from the drawing (`app/hub.rs`).

/// What takes the whole screen over the mixer. The preferences are their own
/// screen too (`Prefs::screen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slide {
    Deck(usize),
    Library,
    /// The FX units, as a page of their own (a touch screen).
    Fx,
}

/// How near the screen's left edge a back swipe starts, and how far right it
/// goes (in points).
const SWIPE_EDGE: f32 = 32.0;
const SWIPE_REACH: f32 = 80.0;

/// Whether a touch from `from` to `to` is the swipe back: in from the left
/// edge, to the right, more across than up or down.
pub fn back_swipe(from: (f32, f32), to: (f32, f32)) -> bool {
    let (across, down) = (to.0 - from.0, (to.1 - from.1).abs());
    from.0 <= SWIPE_EDGE && across >= SWIPE_REACH && down < across / 2.0
}

/// How far into its track a deck is, from 0 to 1 (0 with no track).
pub fn progress(position_s: f64, duration_s: f64) -> f32 {
    if duration_s > 0.0 {
        (position_s / duration_s).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// What is open after `tapped` was tapped: the open one closes on its own
/// button, another replaces it.
pub fn tapped(open: Option<Slide>, tapped: Slide) -> Option<Slide> {
    (open != Some(tapped)).then_some(tapped)
}

/// What stays open when the decks change: a deck that is gone (fewer
/// decks) or folded into the mixer (a live input) has nothing to show.
pub fn still_open(
    open: Option<Slide>,
    deck_count: usize,
    folded: impl Fn(usize) -> bool,
) -> Option<Slide> {
    match open {
        Some(Slide::Deck(d)) if d >= deck_count || folded(d) => None,
        other => other,
    }
}

/// How far, in points, a dragged track card goes sideways before it picks a
/// deck, and how far up or down before it turns to the next or previous track.
const CARD_SIDE: f32 = 90.0;
const CARD_SWEEP: f32 = 80.0;

/// What letting go of the track card does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardDrop {
    /// The card goes back where it was.
    Stay,
    /// Load the track into this deck.
    Deck(usize),
    /// Show the track after this one (swiped up) or before it (swiped down).
    Next,
    Previous,
}

/// The deck a card dragged by `offset` (points from where it lay) is over:
/// A above the middle and C below it on the left, B and D on the right.
/// `None` while it is still in the middle, or the deck does not exist.
pub fn card_deck(offset: (f32, f32), decks: usize) -> Option<usize> {
    let right = offset.0 >= CARD_SIDE;
    if !right && offset.0 > -CARD_SIDE {
        return None;
    }
    let deck = usize::from(right) + if offset.1 > 0.0 { 2 } else { 0 };
    (deck < decks).then_some(deck)
}

/// What letting go of the card dragged by `offset` does: sideways loads a
/// deck, mostly up or down turns the card like a page of cards.
pub fn card_drop(offset: (f32, f32), decks: usize) -> CardDrop {
    if let Some(deck) = card_deck(offset, decks) {
        return CardDrop::Deck(deck);
    }
    let (across, down) = (offset.0.abs(), offset.1.abs());
    if across < CARD_SIDE && down >= CARD_SWEEP && down > across * 2.0 {
        return if offset.1 < 0.0 {
            CardDrop::Next
        } else {
            CardDrop::Previous
        };
    }
    CardDrop::Stay
}

#[cfg(test)]
mod card_tests {
    use super::*;

    #[test]
    fn the_card_picks_a_deck_by_side_and_height() {
        assert_eq!(card_drop((-120.0, -30.0), 4), CardDrop::Deck(0));
        assert_eq!(card_drop((120.0, -30.0), 4), CardDrop::Deck(1));
        assert_eq!(card_drop((-120.0, 40.0), 4), CardDrop::Deck(2));
        assert_eq!(card_drop((120.0, 40.0), 4), CardDrop::Deck(3));
    }

    #[test]
    fn a_deck_that_is_not_there_keeps_the_card() {
        assert_eq!(card_drop((-120.0, 40.0), 2), CardDrop::Stay);
        assert_eq!(card_drop((120.0, 40.0), 3), CardDrop::Stay);
    }

    #[test]
    fn up_and_down_turn_the_card_and_a_short_drag_stays() {
        assert_eq!(card_drop((10.0, -150.0), 4), CardDrop::Next);
        assert_eq!(card_drop((-10.0, 150.0), 4), CardDrop::Previous);
        assert_eq!(card_drop((60.0, -100.0), 4), CardDrop::Stay);
        assert_eq!(card_drop((5.0, -30.0), 4), CardDrop::Stay);
    }
}

//! The 16 track pads' colour: Note mode's track pads (TRIGGER, SELECT and
//! the overlays) and the drum step mode's 16 tracks. One state shows,
//! muted > cued > selected > plain. A muted or cued pad of the selected
//! track shows its hue at half; the selected track (neither muted nor cued)
//! AMBER; the rest the view's own plain colour. A track that plays (its pad
//! down, or a note of it pushed lately) lights its state full: RED, PURPLE,
//! and GREEN for a plain or selected one.

/// WHITE: SELECT, the overlays and the drum step mode's 16 tracks.
pub const PAD_PLAIN: u8 = 3;
/// YELLOW: Note mode's track pads in TRIGGER.
pub const PAD_PLAIN_TRIG: u8 = 13;
/// AMBER: the selected track.
pub const PAD_SELECTED: u8 = 9;
/// GREEN: a plain or selected track that plays.
pub const PAD_PLAYED: u8 = 21;
/// Red at a third, at half (selected), full (played).
pub const PAD_MUTED: u8 = 7;
pub const PAD_MUTED_SELECTED: u8 = 6;
pub const PAD_MUTED_PLAYED: u8 = 5;
/// Purple at a third (scene 7's dim), at half (selected), full (played;
/// scene 7's full).
pub const PAD_CUED: u8 = 51;
pub const PAD_CUED_SELECTED: u8 = 49;
pub const PAD_CUED_PLAYED: u8 = 48;

/// What a track pad shows besides selected and played: muted wins over
/// cued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    Muted,
    Cued,
}

impl Mark {
    /// The mark of a track that is `muted` and / or `cued`.
    #[must_use]
    pub fn of(muted: bool, cued: bool) -> Self {
        if muted {
            Self::Muted
        } else if cued {
            Self::Cued
        } else {
            Self::None
        }
    }
}

/// A track pad's state, as the pad colour needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PadState {
    pub mark: Mark,
    pub selected: bool,
    pub played: bool,
}

/// The colour of a track pad in `state`; `plain` is the view's own colour
/// for a track in none of the states.
#[must_use]
pub fn track_pad_colour(state: PadState, plain: u8) -> u8 {
    let level = |third: u8, half: u8, full: u8| {
        if state.played {
            full
        } else if state.selected {
            half
        } else {
            third
        }
    };
    match state.mark {
        Mark::Muted => level(PAD_MUTED, PAD_MUTED_SELECTED, PAD_MUTED_PLAYED),
        Mark::Cued => level(PAD_CUED, PAD_CUED_SELECTED, PAD_CUED_PLAYED),
        Mark::None => level(plain, PAD_SELECTED, PAD_PLAYED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(mark: Mark, selected: bool, played: bool) -> PadState {
        PadState {
            mark,
            selected,
            played,
        }
    }

    #[test]
    fn plain_selected_and_played() {
        assert_eq!(track_pad_colour(st(Mark::None, false, false), PAD_PLAIN), 3);
        assert_eq!(
            track_pad_colour(st(Mark::None, false, false), PAD_PLAIN_TRIG),
            13
        );
        assert_eq!(track_pad_colour(st(Mark::None, true, false), PAD_PLAIN), 9);
        assert_eq!(track_pad_colour(st(Mark::None, false, true), PAD_PLAIN), 21);
        assert_eq!(
            track_pad_colour(st(Mark::None, true, true), PAD_PLAIN_TRIG),
            21
        );
    }

    #[test]
    fn muted_and_cued_have_three_levels() {
        assert_eq!(
            track_pad_colour(st(Mark::Muted, false, false), PAD_PLAIN),
            7
        );
        assert_eq!(track_pad_colour(st(Mark::Muted, true, false), PAD_PLAIN), 6);
        assert_eq!(track_pad_colour(st(Mark::Muted, true, true), PAD_PLAIN), 5);
        assert_eq!(
            track_pad_colour(st(Mark::Cued, false, false), PAD_PLAIN),
            51
        );
        assert_eq!(track_pad_colour(st(Mark::Cued, true, false), PAD_PLAIN), 49);
        assert_eq!(track_pad_colour(st(Mark::Cued, false, true), PAD_PLAIN), 48);
    }

    #[test]
    fn muted_wins_over_cued() {
        assert_eq!(Mark::of(true, true), Mark::Muted);
        assert_eq!(Mark::of(false, true), Mark::Cued);
        assert_eq!(Mark::of(false, false), Mark::None);
    }
}

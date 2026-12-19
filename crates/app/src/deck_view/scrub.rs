//! Scrubbing a deck by grabbing its big waveform (the close-up in the
//! deck, the strip above the decks, the stem lanes): the track is held as a
//! touched jog holds it and follows the pointer, at the waveform's zoom
//! (`waveform::drag_seconds`); let go, the deck goes on as it was, playing
//! or paused. A click without a drag keeps doing what it did.
//!
//! A finger is not a mouse: slid on a playing deck's waveform it bends the
//! speed (`bend_seconds`), as a jog wheel's ring does, and two of them hold
//! the track (`two_fingers`). A stopped deck has no speed to bend: there one
//! finger moves the track too.

use fades_engine::DeckCommand;

/// Track seconds a point of a finger's slide moves the playing deck: 200
/// points a second play 8 % faster while they last, as a turn a second of a
/// jog's ring does.
const BEND_PER_POINT: f64 = 0.08 / 200.0;

/// Track seconds a finger slid `points` to the right moves the playing deck
/// by, smoothly: right speeds it up, left slows it down.
pub(crate) fn bend_seconds(points: f32) -> f64 {
    f64::from(points) * BEND_PER_POINT
}

/// What a drag on a deck's big waveforms does, from frame to frame.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Grab {
    /// The track is held.
    pub scrubbing: bool,
    /// Two fingers hold it (`hold_by_fingers`): no button is down.
    pub by_fingers: bool,
    /// The drag is a finger's, bending the playing deck's speed.
    pub bending: bool,
    /// How far that finger went since `take_bend`, in points.
    pub bent: f32,
}

/// What the pointer did on the waveform this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Drag {
    /// A drag of the waveform began.
    pub started: bool,
    /// Track seconds the drag moved this frame (0 when it did not).
    pub seconds: f64,
    /// The drag of the waveform ended.
    pub stopped: bool,
    /// The pointer's button is down.
    pub down: bool,
}

/// The commands a frame's `drag` sends, given whether the deck is `held`
/// by an earlier drag and is `loaded`; and whether it is held after.
/// A hold ends when its drag ends, when the button is up without the drag
/// saying so (the waveform no longer drawn), and when the track goes.
pub(crate) fn step(held: bool, loaded: bool, drag: Drag) -> (bool, Vec<DeckCommand>) {
    let mut out = Vec::new();
    let mut held = held;
    if !held && loaded && drag.started && drag.down {
        out.push(DeckCommand::ScratchStart);
        held = true;
    }
    if held && loaded && drag.seconds != 0.0 {
        out.push(DeckCommand::ScratchMove(drag.seconds));
    }
    if held && (drag.stopped || !drag.down || !loaded) {
        out.push(DeckCommand::ScratchEnd);
        held = false;
    }
    (held, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(out: &[DeckCommand]) -> Vec<String> {
        out.iter()
            .map(|c| format!("{c:?}").split('(').next().unwrap_or("").to_owned())
            .collect()
    }

    const DOWN: Drag = Drag {
        started: false,
        seconds: 0.0,
        stopped: false,
        down: true,
    };

    #[test]
    fn a_finger_slid_right_speeds_up_and_left_slows_down() {
        assert!((bend_seconds(200.0) - 0.08).abs() < 1e-9);
        assert!((bend_seconds(-10.0) + 0.004).abs() < 1e-9);
    }

    #[test]
    fn a_drag_holds_moves_and_lets_go() {
        let start = Drag {
            started: true,
            seconds: -0.25,
            ..DOWN
        };
        let (held, out) = step(false, true, start);
        assert!(held);
        assert_eq!(names(&out), ["ScratchStart", "ScratchMove"]);
        assert!(matches!(out[1], DeckCommand::ScratchMove(s) if (s + 0.25).abs() < 1e-12));
        let (held, out) = step(held, true, DOWN);
        assert!(held && out.is_empty(), "held still: nothing sent");
        let moved = Drag {
            seconds: 0.5,
            ..DOWN
        };
        assert_eq!(names(&step(held, true, moved).1), ["ScratchMove"]);
        let end = Drag {
            stopped: true,
            down: false,
            ..Drag::default()
        };
        let (held, out) = step(held, true, end);
        assert!(!held);
        assert_eq!(names(&out), ["ScratchEnd"]);
    }

    fn nothing(held: bool, loaded: bool, drag: Drag) -> bool {
        let (after, out) = step(held, loaded, drag);
        !after && out.is_empty()
    }

    #[test]
    fn a_click_or_a_hover_sends_nothing() {
        assert!(nothing(false, true, DOWN));
        assert!(nothing(false, true, Drag::default()));
        let stopped = Drag {
            stopped: true,
            ..Drag::default()
        };
        assert!(nothing(false, true, stopped), "no hold to end");
    }

    #[test]
    fn an_empty_deck_is_not_held() {
        let start = Drag {
            started: true,
            seconds: 1.0,
            ..DOWN
        };
        assert!(nothing(false, false, start));
    }

    #[test]
    fn a_hold_whose_drag_was_lost_ends_when_the_button_is_up() {
        let (held, out) = step(true, true, Drag::default());
        assert!(!held);
        assert_eq!(names(&out), ["ScratchEnd"]);
    }

    #[test]
    fn a_hold_ends_when_the_track_goes() {
        let (held, out) = step(true, false, DOWN);
        assert!(!held);
        assert_eq!(names(&out), ["ScratchEnd"]);
    }
}

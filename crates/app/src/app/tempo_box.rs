//! The tempo box in the app's bar: a click taps the clock's tempo, a drag
//! changes it, a double-click types it.

use fades_engine::{MAX_CLOCK_BPM, MIN_CLOCK_BPM};

/// What the pointer did on the tempo box this frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Pointer {
    pub clicked: bool,
    pub double_clicked: bool,
    /// How far a drag went this frame, right and up positive.
    pub dragged: f32,
}

impl Pointer {
    pub(crate) fn of(response: &eframe::egui::Response) -> Self {
        let delta = response.drag_delta();
        Self {
            clicked: response.clicked(),
            double_clicked: response.double_clicked(),
            dragged: delta.x - delta.y,
        }
    }
}

/// What the tempo box does with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Gesture {
    None,
    /// One tap of the clock's tempo, as a controller's tap button.
    Tap,
    /// Changes the clock's tempo by this many points of drag.
    Drag(f32),
    /// Opens the box to type the clock's tempo.
    Type,
}

/// The gesture for `pointer`; `clock`: the internal clock is the tempo
/// master (only then can the tempo be dragged or typed), `external`: an
/// external MIDI clock leads (taps do nothing then). The second click of a
/// double-click opens typing instead of tapping again, so a double-click
/// never sets a tempo from its two clicks.
pub(crate) fn gesture(pointer: Pointer, clock: bool, external: bool) -> Gesture {
    if pointer.double_clicked && clock {
        Gesture::Type
    } else if pointer.clicked && !external {
        Gesture::Tap
    } else if pointer.dragged != 0.0 && clock {
        Gesture::Drag(pointer.dragged)
    } else {
        Gesture::None
    }
}

/// The tempo typed into the box, kept within the clock's range; nothing
/// for what is not a number.
pub(crate) fn typed(text: &str) -> Option<f64> {
    let bpm: f64 = text.trim().replace(',', ".").parse().ok()?;
    bpm.is_finite()
        .then(|| bpm.clamp(MIN_CLOCK_BPM, MAX_CLOCK_BPM))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLICK: Pointer = Pointer {
        clicked: true,
        double_clicked: false,
        dragged: 0.0,
    };

    #[test]
    fn a_click_taps_unless_an_external_clock_leads() {
        assert_eq!(gesture(CLICK, true, false), Gesture::Tap);
        assert_eq!(gesture(CLICK, false, false), Gesture::Tap, "a deck leads");
        assert_eq!(gesture(CLICK, false, true), Gesture::None);
    }

    #[test]
    fn a_double_click_types_without_tapping_again() {
        let double = Pointer {
            double_clicked: true,
            ..CLICK
        };
        assert_eq!(gesture(double, true, false), Gesture::Type);
    }

    #[test]
    fn a_drag_changes_only_the_clocks_tempo() {
        let drag = Pointer {
            dragged: 4.0,
            ..Pointer::default()
        };
        assert_eq!(gesture(drag, true, false), Gesture::Drag(4.0));
        assert_eq!(gesture(drag, false, false), Gesture::None);
        assert_eq!(gesture(Pointer::default(), true, false), Gesture::None);
    }

    #[test]
    fn a_typed_tempo_is_read_and_kept_in_range() {
        assert_eq!(typed(" 125.5 "), Some(125.5));
        assert_eq!(typed("128,25"), Some(128.25));
        assert_eq!(typed("9999"), Some(MAX_CLOCK_BPM));
        assert_eq!(typed("fast"), None);
        assert_eq!(typed("NaN"), None);
    }
}

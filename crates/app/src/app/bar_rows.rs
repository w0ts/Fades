//! The app's bar in one row, or in two when its controls do not fit across
//! the window: the tools, transport, tempo and sync on the first row, the
//! master section (main knob, dynamics, meter) and the right side (REC,
//! "?", the layout, full screen) on the second.

/// One row of the bar: as tall as its buttons, which the tempo box, the
/// master meter and the main knob match.
pub(crate) const ROW: f32 = crate::widgets::TOGGLE_HEIGHT;
/// The bar's room above and below its rows: one row and this room make the
/// bar as tall as the macOS title bar the User picked, 28 points.
pub(crate) const MARGIN: i8 = 3;
/// The room between the bar's two rows.
pub(crate) const ROW_GAP: f32 = 4.0;

/// The widths of the bar's groups at the last frame, each without the
/// spacing after it.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Widths {
    /// Snap, quantize, the sync and clock buttons, the tempo, AUTO, MASTER.
    pub tools: f32,
    /// The main knob, the dynamics button and the master meter.
    pub master: f32,
    /// What the bar holds right of the master section: the update notice
    /// and the right side.
    pub others: f32,
}

/// How many rows the bar needs in `left..right`, its controls starting at
/// `at` (after the window buttons' room), `spacing` apart: one when the
/// two groups and the right side fit side by side, else two.
pub(crate) fn rows((_, right): (f32, f32), at: f32, widths: Widths, spacing: f32) -> usize {
    let one_row = at + widths.tools + spacing + widths.master + spacing + widths.others;
    if one_row <= right { 1 } else { 2 }
}

/// How tall the bar's controls are with `rows` rows.
pub(crate) fn height(rows: usize) -> f32 {
    let rows = rows.max(1) as f32;
    rows * ROW + (rows - 1.0) * ROW_GAP
}

/// The space to add at `at` before a block `width` wide: centred in
/// `left..right`, but never so far right that it runs under the `others`
/// wide right side, and never left of `at`.
pub(crate) fn centred_gap(
    (left, right): (f32, f32),
    at: f32,
    width: f32,
    (others, spacing): (f32, f32),
) -> f32 {
    let centred = super::centre::centred_gap((left, right), width, at);
    let room = (right - others - spacing - width - at).max(0.0);
    centred.min(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: (f32, f32) = (12.0, 1174.0);
    /// The groups as measured in the bar with every option shown.
    const WIDTHS: Widths = Widths {
        tools: 667.0,
        master: 347.0,
        others: 334.0,
    };

    #[test]
    fn one_row_makes_the_bar_28_points_tall_with_22_point_buttons() {
        assert!((ROW - 22.0).abs() < f32::EPSILON);
        assert!((height(1) + 2.0 * f32::from(MARGIN) - 28.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_wide_bar_is_one_row() {
        assert_eq!(rows((12.0, 1488.0), 84.0, WIDTHS, 6.0), 1);
        assert_eq!(rows((12.0, 1908.0), 84.0, WIDTHS, 6.0), 1);
        assert_eq!(height(1), ROW);
    }

    #[test]
    fn a_narrow_bar_is_two_rows() {
        assert_eq!(rows(BAR, 84.0, WIDTHS, 6.0), 2);
        assert_eq!(rows((12.0, 988.0), 84.0, WIDTHS, 6.0), 2);
        assert_eq!(height(2), 2.0 * ROW + ROW_GAP);
    }

    #[test]
    fn nothing_measured_yet_is_one_row() {
        assert_eq!(rows(BAR, 84.0, Widths::default(), 6.0), 1);
        assert_eq!(height(0), ROW, "never shorter than one row");
    }

    #[test]
    fn a_block_is_centred_while_it_clears_the_right_side() {
        // 1920 wide: centred, well clear of the right side.
        let gap = centred_gap((12.0, 1908.0), 84.0, 1020.0, (334.0, 6.0));
        assert_eq!(
            gap,
            super::super::centre::centred_gap((12.0, 1908.0), 1020.0, 84.0)
        );
        // 1500 wide: centred it would run under REC; it moves left to clear it.
        let gap = centred_gap((12.0, 1488.0), 84.0, 1020.0, (334.0, 6.0));
        assert!(84.0 + gap + 1020.0 + 6.0 + 334.0 <= 1488.0, "gap {gap}");
        assert!(gap > 0.0);
        // No room at all: it starts where it is.
        assert_eq!(centred_gap(BAR, 84.0, 1020.0, (334.0, 6.0)), 0.0);
    }
}

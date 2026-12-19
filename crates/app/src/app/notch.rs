//! The app's bar around a camera housing. In full screen on a screen that
//! has one, the bar takes the screen's top strip beside the housing
//! (`super::strip`): the tools, transport, tempo and sync left of it, the master section and
//! the bar's right side right of it, nothing under it.

use super::bar_rows::{self, Widths};

/// A camera housing at the top of the screen, in the window's points: where
/// it starts and ends across, and how tall the strip beside it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Notch {
    pub left: f32,
    pub right: f32,
    pub height: f32,
}

/// Only macOS reports a housing (`strip::system::housing`).
#[cfg(any(target_os = "macos", test))]
impl Notch {
    /// The housing from what the system tells of a screen `width` wide: the
    /// widths of the strip's free parts left and right of it, and the top
    /// strip's height. None when the screen has no housing.
    pub(crate) fn of_screen(width: f32, (left, right): (f32, f32), height: f32) -> Option<Self> {
        let notch = Self {
            left,
            right: width - right,
            height,
        };
        (height > 0.0 && left > 0.0 && right > 0.0 && notch.right > notch.left).then_some(notch)
    }
}

impl Notch {
    /// The housing in points `zoom` times larger (the app's zoom).
    pub(crate) fn zoomed(self, zoom: f32) -> Self {
        Self {
            left: self.left / zoom,
            right: self.right / zoom,
            height: self.height / zoom,
        }
    }
}

/// Where the bar's groups go beside the housing: each group's span, and how
/// tall the bar's row is so that it fills the strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Around {
    /// The tools, transport, tempo and sync, left of the housing.
    pub tools: (f32, f32),
    /// The master section and the bar's right side, right of it.
    pub rest: (f32, f32),
    /// The row's height: the strip's, less the bar's room above and below,
    /// never less than one row.
    pub row: f32,
}

/// The bar beside `notch` in `left..right`, its groups `widths` wide and
/// `spacing` apart, `spacing` clear of the housing: None when a side does
/// not hold its groups (the bar then stays in the window).
pub(crate) fn around(
    (left, right): (f32, f32),
    notch: Notch,
    widths: Widths,
    spacing: f32,
) -> Option<Around> {
    let tools = (left, notch.left - spacing);
    let rest = (notch.right + spacing, right);
    let tools_fit = widths.tools + spacing <= tools.1 - tools.0;
    let rest_fit = widths.master + spacing + widths.others <= rest.1 - rest.0;
    let inside = left < notch.left && notch.right < right;
    let margins = 2.0 * f32::from(bar_rows::MARGIN);
    (inside && tools_fit && rest_fit).then_some(Around {
        tools,
        rest,
        row: (notch.height - margins).max(bar_rows::ROW),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-inch laptop's built-in screen, as the system reports it
    /// (1728 points wide, 771.5 free each side, a 32-point strip).
    fn sixteen_inch() -> Notch {
        Notch::of_screen(1728.0, (771.5, 771.5), 32.0).expect("a housing")
    }

    /// The groups as measured in the bar with every option shown.
    const WIDTHS: Widths = Widths {
        tools: 667.0,
        master: 347.0,
        others: 334.0,
    };
    /// The bar's span in a 1728 wide window, inside its 12-point margins.
    const SPAN: (f32, f32) = (12.0, 1716.0);

    #[test]
    fn the_housing_is_read_from_the_free_parts_of_the_strip() {
        let notch = sixteen_inch();
        assert_eq!(notch.left, 771.5);
        assert_eq!(notch.right, 956.5);
        assert_eq!(notch.height, 32.0);
    }

    #[test]
    fn a_screen_without_a_housing_has_none() {
        assert_eq!(Notch::of_screen(2560.0, (0.0, 0.0), 0.0), None);
        assert_eq!(Notch::of_screen(1728.0, (0.0, 0.0), 32.0), None);
        assert_eq!(Notch::of_screen(1728.0, (900.0, 900.0), 32.0), None);
    }

    #[test]
    fn the_app_zoom_scales_the_housing() {
        let notch = sixteen_inch().zoomed(2.0);
        assert_eq!(
            (notch.left, notch.right, notch.height),
            (385.75, 478.25, 16.0)
        );
    }

    #[test]
    fn the_tools_go_left_and_the_rest_right_clear_of_the_housing() {
        let around = around(SPAN, sixteen_inch(), WIDTHS, 6.0).expect("fits a 16-inch screen");
        assert_eq!(around.tools, (12.0, 765.5));
        assert_eq!(around.rest, (962.5, 1716.0));
        assert!(around.tools.1 < 771.5 && around.rest.0 > 956.5);
    }

    #[test]
    fn the_row_fills_the_strip() {
        let around = around(SPAN, sixteen_inch(), WIDTHS, 6.0).expect("fits");
        assert_eq!(around.row + 2.0 * f32::from(bar_rows::MARGIN), 32.0);
        // A strip lower than the bar: one row all the same.
        let low = Notch {
            height: 20.0,
            ..sixteen_inch()
        };
        assert_eq!(around_row(low), bar_rows::ROW);
    }

    fn around_row(notch: Notch) -> f32 {
        around(SPAN, notch, WIDTHS, 6.0).expect("fits").row
    }

    #[test]
    fn a_side_too_narrow_for_its_groups_leaves_the_strip() {
        // A 14-inch screen: 1512 wide, about 661 free each side.
        let fourteen = Notch::of_screen(1512.0, (661.0, 661.0), 32.0).expect("a housing");
        assert_eq!(around((12.0, 1500.0), fourteen, WIDTHS, 6.0), None);
        let fewer = Widths {
            tools: 560.0,
            others: 268.0,
            ..WIDTHS
        };
        assert!(around((12.0, 1500.0), fourteen, fewer, 6.0).is_some());
        let wider_right = Widths {
            others: 500.0,
            ..WIDTHS
        };
        assert_eq!(around(SPAN, sixteen_inch(), wider_right, 6.0), None);
    }

    #[test]
    fn nothing_measured_yet_fits() {
        assert!(around(SPAN, sixteen_inch(), Widths::default(), 6.0).is_some());
    }

    #[test]
    fn a_housing_outside_the_bar_is_not_worked_around() {
        assert_eq!(around((1000.0, 1716.0), sixteen_inch(), WIDTHS, 6.0), None);
    }
}

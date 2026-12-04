//! Who moves the window from the app's bar. On macOS the bar sits where
//! the system's title bar would be, and the system moves the window on any
//! drag there that the app's view lets through, a drag on a knob included.
//! So the system may move the window only while the pointer is on the
//! bar's empty band (or away from the bar): over a control, or while one
//! is held, the window stays put and the control gets the drag.

/// Whether the system may move the window from a press where the pointer
/// is: `on_band` the pointer is in the bar's band, `on_grab` the band's
/// empty part has it (nothing of the bar's on top), `held_elsewhere` a
/// press on something else is in progress.
pub(crate) fn system_may_move(on_band: bool, on_grab: bool, held_elsewhere: bool) -> bool {
    on_grab || !(on_band || held_elsewhere)
}

/// Lets the system move the app's window (the one whose content reaches
/// under the title bar) or not. Only on the main thread; a no-op elsewhere
/// and off macOS.
#[cfg(target_os = "macos")]
pub(crate) fn let_system_move(movable: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSWindowStyleMask};
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    for window in &NSApplication::sharedApplication(mtm).windows() {
        let ours = window
            .styleMask()
            .contains(NSWindowStyleMask::FullSizeContentView);
        if ours && window.isMovable() != movable {
            window.setMovable(movable);
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn let_system_move(_movable: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_band_moves_the_window() {
        assert!(system_may_move(true, true, false));
    }

    #[test]
    fn a_control_in_the_band_keeps_the_window_still() {
        assert!(!system_may_move(true, false, false));
    }

    #[test]
    fn a_held_control_keeps_the_window_still_wherever_the_pointer_goes() {
        assert!(!system_may_move(false, false, true));
        assert!(!system_may_move(true, false, true));
    }

    #[test]
    fn away_from_the_bar_the_system_keeps_its_say() {
        // So the system can still move the window back onto a screen
        // after the screens change.
        assert!(system_may_move(false, false, false));
    }
}

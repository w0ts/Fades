//! What the iOS window is asked for once: on an iPhone the landscape the
//! app is locked to, and the bottom edge's system swipe deferred (the
//! controls come within `phone::EDGE_MARGIN` of the edge).

use std::sync::atomic::{AtomicBool, Ordering};

use winit::platform::ios::{ScreenEdge, ValidOrientations, WindowExtIOS};

static DONE: AtomicBool = AtomicBool::new(false);

/// Sets the window's orientations and gesture edges, the first frame a
/// window and the screen's size are known. The Info.plist's
/// `UISupportedInterfaceOrientations` (iPhone: `LandscapeRight` only, see
/// `scripts/ios-bundle.sh`) is what locks the island on the left; the view
/// controller's own mask here is landscape, and iOS uses what both allow.
pub(crate) fn configure(frame: &eframe::Frame, phone: bool) {
    if !phone || DONE.load(Ordering::Relaxed) {
        return;
    }
    let Some(window) = frame.winit_window() else {
        return;
    };
    window.set_valid_orientations(ValidOrientations::Landscape);
    window.set_preferred_screen_edges_deferring_system_gestures(ScreenEdge::BOTTOM);
    DONE.store(true, Ordering::Relaxed);
}

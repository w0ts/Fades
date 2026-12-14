//! Full screen. On macOS the app's own switch covers the whole screen
//! itself rather than taking the system's full screen: on a screen with a
//! camera housing, the system keeps a black band the menu bar's height above
//! a full-screen window, while a window that covers the screen reaches the
//! top edge. The bar then takes the strip beside the housing, its groups
//! left and right of it (`super::notch`); when they do not fit there, the
//! band is kept clear of controls and drawn in the bar's colour.

use eframe::egui;

/// The window's full screen: whether it is on, and a switch asked by the
/// app's button or menu, done once the frame is drawn.
#[derive(Debug, Default)]
pub(crate) struct FullScreen {
    on: bool,
    /// The band at the screen's top that a camera housing takes, in points,
    /// while the app covers the screen.
    top_band: f32,
    /// The camera housing, in points, while the app covers a screen with one.
    notch: Option<super::notch::Notch>,
    switch: bool,
}

impl FullScreen {
    /// Whether the window fills the screen, the system's way or the app's.
    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    /// The room the app's bar leaves at its top for the camera housing.
    pub(crate) fn top_band(&self) -> f32 {
        self.top_band
    }

    /// The camera housing the app's bar works around, while the app covers
    /// a screen with one.
    pub(crate) fn notch(&self) -> Option<super::notch::Notch> {
        self.notch
    }

    /// Covers a screen with `notch`, for the tests.
    #[cfg(test)]
    pub(crate) fn cover_for_test(&mut self, notch: super::notch::Notch) {
        self.on = true;
        self.top_band = notch.height;
        self.notch = Some(notch);
    }

    /// Asks to switch full screen on or off at the end of the frame.
    pub(crate) fn switch(&mut self) {
        self.switch = true;
    }

    /// Does an asked switch and reads the window's state. Once a frame,
    /// after the app has drawn.
    #[cfg(target_os = "macos")]
    pub(crate) fn sync(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use winit::platform::macos::WindowExtMacOS;
        let system = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let switch = std::mem::take(&mut self.switch);
        let Some(window) = frame.winit_window() else {
            self.on = system;
            return;
        };
        if switch && system {
            // Full screen from the window's green button: left the system's way.
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        } else if switch {
            let cover = !window.simple_fullscreen();
            if cover {
                // Measured before covering, while the window's screen is
                // the main one.
                let zoom = ctx.zoom_factor();
                let (band, notch) = camera_housing();
                self.top_band = band / zoom;
                self.notch = notch.map(|n| n.zoomed(zoom));
            }
            window.set_simple_fullscreen(cover);
        }
        let covering = window.simple_fullscreen();
        if !covering {
            self.top_band = 0.0;
            self.notch = None;
        }
        self.on = system || covering;
    }

    /// Does an asked switch and reads the window's state. Once a frame,
    /// after the app has drawn.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn sync(&mut self, ctx: &egui::Context, _frame: &eframe::Frame) {
        let system = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if std::mem::take(&mut self.switch) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!system));
        }
        self.on = system;
    }
}

/// The main screen's top band out of the system's safe area (the camera
/// housing and the strip beside it), in the system's points, 0 on a screen
/// without a housing; and the housing itself, from the strip's free parts
/// left and right of it.
#[cfg(target_os = "macos")]
fn camera_housing() -> (f32, Option<super::notch::Notch>) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(screen) = MainThreadMarker::new().and_then(NSScreen::mainScreen) else {
        return (0.0, None);
    };
    let band = screen.safeAreaInsets().top as f32;
    let free = (
        screen.auxiliaryTopLeftArea().size.width as f32,
        screen.auxiliaryTopRightArea().size.width as f32,
    );
    let width = screen.frame().size.width as f32;
    (band, super::notch::Notch::of_screen(width, free, band))
}

/// The room the app's bar keeps on its left for the window buttons: none
/// in full screen, where the system hides them, nor off macOS.
pub(crate) fn window_buttons_room(full_screen: bool, room: f32) -> f32 {
    if cfg!(target_os = "macos") && !full_screen {
        room
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_windowed() {
        let full = FullScreen::default();
        assert!(!full.is_on());
        assert!(full.top_band().abs() < f32::EPSILON);
        assert_eq!(full.notch(), None);
    }

    #[test]
    fn window_buttons_room_only_out_of_full_screen() {
        assert!(window_buttons_room(true, 72.0).abs() < f32::EPSILON);
        let windowed = if cfg!(target_os = "macos") { 72.0 } else { 0.0 };
        assert!((window_buttons_room(false, 72.0) - windowed).abs() < f32::EPSILON);
    }
}

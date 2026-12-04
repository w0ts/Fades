//! Full screen. On macOS the app's own switch covers the whole screen
//! itself rather than taking the system's full screen: on a screen with a
//! camera housing, the system keeps a black band the menu bar's height above
//! a full-screen window, while a window that covers the screen reaches the
//! top edge. The band the housing takes is kept clear of controls and drawn
//! in the bar's colour.

use eframe::egui;

/// The window's full screen: whether it is on, and a switch asked by the
/// app's button or menu, done once the frame is drawn.
#[derive(Debug, Default)]
pub(crate) struct FullScreen {
    on: bool,
    /// The band at the screen's top that a camera housing takes, in points,
    /// while the app covers the screen.
    top_band: f32,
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
                self.top_band = camera_band() / ctx.zoom_factor();
            }
            window.set_simple_fullscreen(cover);
        }
        let covering = window.simple_fullscreen();
        if !covering {
            self.top_band = 0.0;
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
/// housing and the menu bar beside it), in the system's points; 0 on a
/// screen without a housing.
#[cfg(target_os = "macos")]
fn camera_band() -> f32 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    MainThreadMarker::new()
        .and_then(NSScreen::mainScreen)
        .map_or(0.0, |screen| screen.safeAreaInsets().top as f32)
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
    }

    #[test]
    fn window_buttons_room_only_out_of_full_screen() {
        assert!(window_buttons_room(true, 72.0).abs() < f32::EPSILON);
        let windowed = if cfg!(target_os = "macos") { 72.0 } else { 0.0 };
        assert!((window_buttons_room(false, 72.0) - windowed).abs() < f32::EPSILON);
    }
}

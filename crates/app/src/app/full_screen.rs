//! Full screen, the system's own on every platform. On macOS the window's
//! green button switches it, so the app's bar has no button of its own
//! there; the menu and Esc switch it too. Beside a laptop's camera the bar
//! goes up into the strip the system leaves (`super::strip`).

use eframe::egui;

/// The window's full screen: whether it is on, and a switch asked by the
/// app's button, menu or Esc, done once the frame is drawn.
#[derive(Debug, Default)]
pub(crate) struct FullScreen {
    on: bool,
    /// A switch asked, and by what (for the log).
    switch: Option<&'static str>,
    /// The camera housing beside which the bar goes, in the system's points.
    strip: Option<super::notch::Notch>,
    #[cfg(target_os = "macos")]
    settling: super::strip::Settling,
    /// The bar was drawn in the strip this frame, and whether something of
    /// its own is open under it.
    #[cfg(target_os = "macos")]
    drawn: Option<bool>,
}

impl FullScreen {
    /// Whether the window fills the screen.
    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    /// Full screen is on, for the tests.
    #[cfg(test)]
    pub(crate) fn on_for_test(&mut self) {
        self.on = true;
    }

    /// The camera housing the bar goes beside, in points at `zoom`.
    pub(crate) fn strip(&self, zoom: f32) -> Option<super::notch::Notch> {
        self.strip.map(|notch| notch.zoomed(zoom))
    }

    /// The bar was drawn in the strip; `open`: with a list, a menu or a
    /// tooltip under it.
    #[cfg(target_os = "macos")]
    pub(crate) fn strip_drawn(&mut self, open: bool) {
        self.drawn = Some(open);
    }

    /// Only macOS has the strip.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn strip_drawn(&mut self, _open: bool) {}

    /// Full screen with a camera housing, for the tests.
    #[cfg(test)]
    pub(crate) fn strip_for_test(&mut self, notch: super::notch::Notch) {
        self.on = true;
        self.strip = Some(notch);
    }

    /// Follows the camera housing and keeps the bar's window beside it.
    #[cfg(target_os = "macos")]
    fn follow_strip(&mut self, ctx: &egui::Context) {
        use super::strip::system;
        let time = ctx.input(|i| i.time);
        let seen = self.on.then(system::housing).flatten();
        let strip = self.settling.follow(seen, time);
        if strip != self.strip {
            log::info!("full screen: the strip beside the camera: {strip:?}");
            self.strip = strip;
            ctx.request_repaint();
        }
        if self.settling.waits(time) {
            ctx.request_repaint();
        }
        let drawn = self.drawn.take();
        if let Some(open) = drawn {
            system::place(open);
        }
        if self.on {
            system::keep_menu_away(drawn.is_some());
        }
    }

    /// Asks to switch full screen on or off at the end of the frame;
    /// `by` names what asked ("the button", "Esc"…) in the log.
    pub(crate) fn switch(&mut self, by: &'static str) {
        self.switch = Some(by);
    }

    /// Does an asked switch and reads the window's state. Once a frame,
    /// after the app has drawn.
    pub(crate) fn sync(&mut self, ctx: &egui::Context) {
        let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if on != self.on {
            log::info!("full screen {}", if on { "on" } else { "off" });
        }
        self.on = on;
        #[cfg(target_os = "macos")]
        self.follow_strip(ctx);
        if let Some(by) = self.switch.take() {
            log::info!(
                "full screen: {by} asks for {}",
                if on { "off" } else { "on" }
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
        }
    }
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

    /// One frame of a window the system has in full screen or not: the
    /// full screen the app asks for after it.
    fn frame(full: &mut FullScreen, system: bool) -> Vec<bool> {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .fullscreen = Some(system);
        let mut output = ctx.run_ui(input, |ui| full.sync(ui.ctx()));
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .map_or_default(|v| v.commands)
            .into_iter()
            .filter_map(|command| match command {
                egui::ViewportCommand::Fullscreen(on) => Some(on),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_switch_asks_the_system_for_the_other_state_once() {
        let mut full = FullScreen::default();
        assert!(!full.is_on());
        full.switch("the menu");
        assert_eq!(frame(&mut full, false), [true]);
        assert_eq!(frame(&mut full, true), [] as [bool; 0]);
        assert!(full.is_on());
        full.switch("Esc");
        assert_eq!(frame(&mut full, true), [false]);
    }

    #[test]
    fn the_windows_own_button_is_followed() {
        let mut full = FullScreen::default();
        assert_eq!(frame(&mut full, true), [] as [bool; 0]);
        assert!(full.is_on());
        assert_eq!(frame(&mut full, false), [] as [bool; 0]);
        assert!(!full.is_on());
    }

    #[test]
    fn window_buttons_room_only_out_of_full_screen() {
        assert!(window_buttons_room(true, 72.0).abs() < f32::EPSILON);
        let windowed = if cfg!(target_os = "macos") { 72.0 } else { 0.0 };
        assert!((window_buttons_room(false, 72.0) - windowed).abs() < f32::EPSILON);
    }
}

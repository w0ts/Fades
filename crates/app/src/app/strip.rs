//! The strip beside a laptop's camera, in macOS's own full screen. The
//! system keeps the app's window under that strip and holds it there
//! whatever the app asks, but a small window of its own, above the menu
//! bar's level, may take it. So the app's bar goes there, its groups left
//! and right of the camera (`super::notch`), and the decks get its row.
//! Where the bar does not fit, and on screens without a camera in them,
//! nothing changes.

use eframe::egui;
use fades_engine::EngineState;

use super::bar_rows;
use super::notch::{self, Notch};
use crate::{App, theme};

/// How long the window must stand still in full screen before the strip is
/// taken: the system moves it there for a moment, over another desktop.
#[cfg(any(target_os = "macos", test))]
const SETTLE: f64 = 0.6;
/// The bar's room at its left and right.
const SIDE: i8 = 12;

/// The strip window's title: how the app finds it among its windows.
const TITLE: &str = "Fades bar";

/// The camera housing as the system tells it, once it stands still.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default)]
pub(crate) struct Settling {
    seen: Option<(Notch, f64)>,
}

#[cfg(any(target_os = "macos", test))]
impl Settling {
    /// The housing to use at `time`, from the one seen now: the same one
    /// for [`SETTLE`] seconds, none as soon as it is gone or another.
    pub(crate) fn follow(&mut self, now: Option<Notch>, time: f64) -> Option<Notch> {
        let since = match (self.seen, now) {
            (Some((before, since)), Some(now)) if before == now => since,
            _ => time,
        };
        self.seen = now.map(|notch| (notch, since));
        now.filter(|_| time - since >= SETTLE)
    }

    /// Whether a housing was seen that is not to be used yet.
    pub(crate) fn waits(&self, time: f64) -> bool {
        self.seen.is_some_and(|(_, since)| time - since < SETTLE)
    }
}

/// Whether something of the bar's (a list, a menu, a tooltip) is open over
/// it in the window `ctx` draws: the strip's window then reaches down.
fn overlay_open(ctx: &egui::Context) -> bool {
    ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .iter()
            .any(|layer| layer.order != egui::Order::Background)
    })
}

impl App {
    /// Draws the app's bar in the strip beside the camera. `false` when
    /// there is none to take or the bar does not fit: it then goes at the
    /// window's top.
    pub(crate) fn strip_bar(&mut self, ui: &egui::Ui, state: &EngineState) -> bool {
        let ctx = ui.ctx().clone();
        let Some(notch) = self.full_screen.strip(ctx.zoom_factor()) else {
            return false;
        };
        let width = ctx.content_rect().width();
        let Some(around) = self.around_camera(ui, notch, width) else {
            return false;
        };
        #[cfg(target_os = "macos")]
        if !system::on_view() {
            self.full_screen.strip_drawn(false);
            return true;
        }
        // A press on the decks closes what is open in the bar, as it does
        // when they share a window.
        let pressed = ctx.input(|i| i.pointer.any_pressed());
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_position([0.0, 0.0])
            .with_inner_size([width, notch.height])
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_has_shadow(false)
            .with_active(false)
            .with_always_on_top();
        let id = egui::ViewportId::from_hash_of("strip-bar");
        ctx.show_viewport_immediate(id, builder, |root, _| {
            // Right before it is painted: a change of size made it solid.
            #[cfg(target_os = "macos")]
            system::clear_ground();
            self.strip_contents(root, state, around);
            let ctx = root.ctx();
            if pressed {
                egui::Popup::close_all(ctx);
            }
            let open = overlay_open(ctx);
            // The app's keys work in its own window: a click up here must
            // not keep them, unless a list is open or a number is typed.
            let focused =
                ctx.input(|i| i.viewport().focused == Some(true) && !i.pointer.any_down());
            if focused && !open && !ctx.egui_wants_keyboard_input() {
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            }
            #[cfg(target_os = "macos")]
            self.full_screen.strip_drawn(open);
        });
        true
    }

    /// Where the bar's groups go in a strip `width` wide beside `notch`.
    pub(crate) fn around_camera(
        &self,
        ui: &egui::Ui,
        notch: Notch,
        width: f32,
    ) -> Option<notch::Around> {
        let side = f32::from(SIDE);
        let spacing = ui.spacing().item_spacing.x;
        // Measured the first time in the window.
        let measured = self.bar_widths.tools > 0.0 && self.bar_widths.master > 0.0;
        (measured && self.master_in_bar())
            .then(|| notch::around((side, width - side), notch, self.bar_widths, spacing))
            .flatten()
    }

    /// The strip's window: the bar on its ground, nothing under it.
    pub(crate) fn strip_contents(
        &mut self,
        root: &mut egui::Ui,
        state: &EngineState,
        around: notch::Around,
    ) {
        let t = theme::get(root.ctx());
        let ground = egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(SIDE, bar_rows::MARGIN));
        egui::Panel::top("strip")
            .frame(ground)
            .show_separator_line(false)
            .show(root, |ui| self.bar_around_notch(ui, state, &t, around));
    }
}

/// The system's side: where the camera is, and the strip window's place.
#[cfg(target_os = "macos")]
pub(crate) mod system {
    use dispatch2::DispatchQueue;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplication, NSApplicationPresentationOptions as Bars, NSStatusWindowLevel, NSWindow,
        NSWindowCollectionBehavior as Behaviour, NSWindowOcclusionState,
        NSWindowStyleMask as Style,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use objc2_quartz_core::CALayer;

    use super::Notch;

    /// How far down the strip's window reaches while a list, a menu or a
    /// tooltip of the bar's is open, in the system's points.
    const REACH: f64 = 560.0;

    fn window(wanted: impl Fn(&NSWindow) -> bool) -> Option<Retained<NSWindow>> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
        app.windows().iter().find(|w| wanted(w))
    }

    /// The app's window while the system has it in full screen.
    fn full_window() -> Option<Retained<NSWindow>> {
        window(|w| {
            w.styleMask()
                .contains(Style::FullSizeContentView | Style::FullScreen)
        })
    }

    /// The strip the system left above the app's window.
    fn strip(full: &NSWindow) -> Option<NSRect> {
        let (window, screen) = (full.frame(), full.screen()?.frame());
        let foot = window.origin.y + window.size.height;
        let height = screen.origin.y + screen.size.height - foot;
        let across = (window.size.width - screen.size.width).abs() < 1.0;
        (across && height >= 1.0).then(|| {
            NSRect::new(
                NSPoint::new(screen.origin.x, foot),
                NSSize::new(screen.size.width, height),
            )
        })
    }

    /// The camera housing in the strip above the app's window, while the
    /// window is in full screen on a screen that has one.
    pub(crate) fn housing() -> Option<Notch> {
        let full = full_window()?;
        let screen = full.screen()?;
        if screen.safeAreaInsets().top <= 0.0 {
            return None;
        }
        let strip = strip(&full)?;
        let free = (
            screen.auxiliaryTopLeftArea().size.width as f32,
            screen.auxiliaryTopRightArea().size.width as f32,
        );
        Notch::of_screen(strip.size.width as f32, free, strip.size.height as f32)
    }

    /// The layer the window's picture is drawn on, the topmost one there.
    fn drawn_on(window: &NSWindow) -> Option<Retained<CALayer>> {
        let layer = window.contentView()?.layer()?;
        let place = layer.frame();
        layer.hitTest(NSPoint::new(
            place.origin.x + place.size.width / 2.0,
            place.origin.y + place.size.height / 2.0,
        ))
    }

    /// Lets the decks show through what the window leaves empty. The drawing
    /// library makes every window's picture as solid as the main window's,
    /// again at each change of size; until it draws at the new size, the
    /// picture it has stays at the top as it is, not stretched.
    fn see_through(window: &NSWindow) {
        let Some(layer) = drawn_on(window) else {
            return;
        };
        if layer.isOpaque() {
            layer.setOpaque(false);
        }
        let top = if layer.contentsAreFlipped() {
            "bottomLeft"
        } else {
            "topLeft"
        };
        if layer.contentsGravity().to_string() != top {
            layer.setContentsGravity(&NSString::from_str(top));
        }
    }

    /// [`see_through`], for the strip's window.
    pub(crate) fn clear_ground() {
        if let Some(bar) = window(|w| w.title().to_string() == super::TITLE) {
            see_through(&bar);
        }
    }

    /// Whether the app's window in full screen is on view: not while
    /// another desktop is. Drawing a window that is not would wait a second
    /// for the system each frame.
    pub(crate) fn on_view() -> bool {
        full_window().is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible))
    }

    /// The strip's window and its place, reaching down while `open`.
    fn bar_and_place(open: bool) -> Option<(Retained<NSWindow>, NSRect)> {
        let place = strip(&*full_window()?)?;
        let bar = window(|w| w.title().to_string() == super::TITLE)?;
        let down = if open { REACH } else { 0.0 };
        let frame = NSRect::new(
            NSPoint::new(place.origin.x, place.origin.y - down),
            NSSize::new(place.size.width, place.size.height + down),
        );
        Some((bar, frame))
    }

    /// Keeps the strip's window in the strip, over the menu bar's level and
    /// in the full screen's own space; reaching down while `open`.
    pub(crate) fn place(open: bool) {
        let Some((bar, frame)) = bar_and_place(open) else {
            return;
        };
        if bar.level() != NSStatusWindowLevel {
            bar.setLevel(NSStatusWindowLevel);
            bar.setCollectionBehavior(Behaviour::FullScreenAuxiliary);
        }
        see_through(&bar);
        if bar.frame() != frame {
            // After this frame: the drawing library then takes the new size
            // at once, and its solid picture never reaches the screen.
            DispatchQueue::main().exec_async(move || resize(open));
        }
    }

    fn resize(open: bool) {
        let Some((bar, frame)) = bar_and_place(open) else {
            return;
        };
        bar.setFrame_display(frame, true);
        see_through(&bar);
        let got = bar.frame();
        if got != frame {
            log::warn!("full screen: the bar asked for {frame:?} and got {got:?}");
        }
    }

    /// In full screen, whether the menu bar stays away when the pointer
    /// reaches the top (the app's bar is there) or comes as usual.
    pub(crate) fn keep_menu_away(away: bool) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(main);
        let now = app.presentationOptions();
        if !now.contains(Bars::FullScreen) {
            return;
        }
        let wanted = Bars::FullScreen
            | if away {
                Bars::HideDock | Bars::HideMenuBar
            } else {
                Bars::AutoHideDock | Bars::AutoHideMenuBar
            };
        if now != wanted {
            app.setPresentationOptions(wanted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Notch {
        Notch::of_screen(1728.0, (771.5, 771.5), 33.0).expect("a housing")
    }

    #[test]
    fn the_strip_is_taken_once_the_window_stands_still() {
        let mut settling = Settling::default();
        assert_eq!(settling.follow(Some(camera()), 10.0), None);
        assert!(settling.waits(10.0));
        assert_eq!(settling.follow(Some(camera()), 10.0 + SETTLE / 2.0), None);
        let still = 10.1 + SETTLE;
        assert_eq!(settling.follow(Some(camera()), still), Some(camera()));
        assert!(!settling.waits(still));
    }

    #[test]
    fn a_moving_window_starts_the_wait_again() {
        let mut settling = Settling::default();
        settling.follow(Some(camera()), 0.0);
        let moved = camera().zoomed(2.0);
        assert_eq!(settling.follow(Some(moved), 5.0), None);
        assert_eq!(settling.follow(Some(moved), 5.1 + SETTLE), Some(moved));
    }

    #[test]
    fn the_strip_is_let_go_of_at_once() {
        let mut settling = Settling::default();
        settling.follow(Some(camera()), 0.0);
        assert!(settling.follow(Some(camera()), 5.0).is_some());
        assert_eq!(settling.follow(None, 5.1), None);
        assert!(!settling.waits(5.1));
    }
}

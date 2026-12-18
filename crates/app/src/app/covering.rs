//! What the window that covers the screen really is, for the log. The window
//! library only remembers that it was asked to cover the screen: when the
//! system or another part of the app gives the window its frame, its title
//! bar or the menu bar back, it still says it covers.

/// A rectangle of the system's: left, bottom, width, height, whole points.
type Frame = [i64; 4];

/// The window and the app as the system has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Covering {
    pub window: Frame,
    pub screen: Frame,
    /// The window's style bits, the title bar's among them.
    pub style: usize,
    /// What the app asked for the menu bar and the Dock.
    pub bars: usize,
    /// The app is the one in front.
    pub active: bool,
}

impl Covering {
    /// Whether the window fills its screen, whatever else changed.
    pub fn fills(&self) -> bool {
        self.window == self.screen
    }

    /// The line for the log.
    pub fn line(&self) -> String {
        format!(
            "full screen: the window {} (window {:?}, screen {:?}, style {:#x}, bars {:#x}, app {})",
            if self.fills() {
                "fills the screen"
            } else {
                "does NOT fill the screen"
            },
            self.window,
            self.screen,
            self.style,
            self.bars,
            if self.active { "in front" } else { "behind" },
        )
    }
}

/// The covering window now; `None` when the app's window is not found or on
/// no screen. Only on the main thread.
#[cfg(target_os = "macos")]
pub(crate) fn now() -> Option<Covering> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSWindowStyleMask};
    use objc2_foundation::NSRect;
    let whole =
        |r: NSRect| [r.origin.x, r.origin.y, r.size.width, r.size.height].map(|v| v.round() as i64);
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    let window = app.windows().iter().find(|w| {
        w.styleMask()
            .contains(NSWindowStyleMask::FullSizeContentView)
    })?;
    Some(Covering {
        window: whole(window.frame()),
        screen: whole(window.screen()?.frame()),
        style: window.styleMask().0,
        bars: app.presentationOptions().0,
        active: app.isActive(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_whether_the_window_fills_its_screen() {
        let screen = [0, 0, 2560, 1440];
        let full = Covering {
            window: screen,
            screen,
            style: 0x8000,
            bars: 0x5,
            active: true,
        };
        assert!(full.fills());
        assert!(full.line().contains("the window fills the screen"));
        let smaller = Covering {
            window: [0, 0, 2560, 1410],
            active: false,
            ..full
        };
        assert!(!smaller.fills());
        let line = smaller.line();
        assert!(line.contains("does NOT fill"), "{line}");
        assert!(line.contains("app behind"), "{line}");
    }
}

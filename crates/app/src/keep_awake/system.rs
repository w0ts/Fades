//! The system's screen inhibitor, without unsafe code: a small helper
//! program the system ships (`helper`).
//!
//! - macOS: `caffeinate -d -w <pid>` holds the display on (a display-sleep
//!   assertion) until it is stopped or Fades ends.
//! - Linux: `systemd-inhibit --what=idle` holds the session's idle off while
//!   a helper waits for Fades to end. Whether the desktop's screen saver
//!   honours it depends on the desktop.
//! - iOS: the idle timer is disabled while a deck plays.
//! - Elsewhere (Windows): not supported; the screen is never held and the
//!   system's settings apply.

use super::Inhibitor;

/// The system's screen inhibitor.
#[cfg(target_os = "macos")]
pub(super) fn inhibitor() -> Box<dyn Inhibitor> {
    let pid = std::process::id().to_string();
    Box::new(super::helper::Helper::new(
        "caffeinate",
        &["-d", "-w", &pid],
    ))
}

/// The system's screen inhibitor.
#[cfg(target_os = "linux")]
pub(super) fn inhibitor() -> Box<dyn Inhibitor> {
    let pid = format!("--pid={}", std::process::id());
    Box::new(super::helper::Helper::new(
        "systemd-inhibit",
        &[
            "--what=idle",
            "--who=Fades",
            "--why=A deck is playing",
            "--mode=block",
            "tail",
            &pid,
            "-f",
            "/dev/null",
        ],
    ))
}

/// iOS: the application's idle timer, which dims and locks the screen, is
/// switched off while a deck plays.
#[cfg(target_os = "ios")]
pub(super) fn inhibitor() -> Box<dyn Inhibitor> {
    Box::new(IdleTimer)
}

#[cfg(target_os = "ios")]
#[derive(Debug)]
struct IdleTimer;

#[cfg(target_os = "ios")]
impl IdleTimer {
    /// Switches the idle timer on or off, on the main thread.
    fn disable(disabled: bool) {
        dispatch2::DispatchQueue::main().exec_async(move || {
            if let Some(main) = objc2_foundation::MainThreadMarker::new() {
                objc2_ui_kit::UIApplication::sharedApplication(main).setIdleTimerDisabled(disabled);
            }
        });
    }
}

#[cfg(target_os = "ios")]
impl Inhibitor for IdleTimer {
    fn hold(&mut self) -> Result<(), String> {
        Self::disable(true);
        Ok(())
    }

    fn release(&mut self) {
        Self::disable(false);
    }
}

/// Not supported here.
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "ios")))]
pub(super) fn inhibitor() -> Box<dyn Inhibitor> {
    Box::new(NoInhibitor)
}

/// Holds nothing.
#[derive(Debug)]
pub(super) struct NoInhibitor;

impl Inhibitor for NoInhibitor {
    fn hold(&mut self) -> Result<(), String> {
        Err("not supported on this system".into())
    }

    fn release(&mut self) {}
}

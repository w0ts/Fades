//! Who hears where a block read begins and ends (the app's Diagnose
//! recorder): the reader thread tells it, never the audio thread.

use std::sync::OnceLock;

/// The name reads are told by.
pub const READ: &str = "stream read";

static HOOK: OnceLock<fn(&'static str, bool)> = OnceLock::new();

/// Sets the hook, once for the process (a second call is ignored): the
/// name, true at a read's start, false at its end.
pub fn set_read_hook(hook: fn(&'static str, bool)) {
    let _ = HOOK.set(hook);
}

/// A block read: told at its creation and at its drop.
pub(super) struct Reading;

impl Reading {
    pub(super) fn begin() -> Self {
        if let Some(hook) = HOOK.get() {
            hook(READ, true);
        }
        Self
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        if let Some(hook) = HOOK.get() {
            hook(READ, false);
        }
    }
}

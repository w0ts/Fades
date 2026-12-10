//! The system pasteboard on iOS, for copying and pasting a device ID: the
//! iOS build of eframe has no clipboard of its own.

#![allow(unsafe_code, reason = "UIPasteboard through objc2")]

use objc2_foundation::NSString;
use objc2_ui_kit::UIPasteboard;

/// The text on the pasteboard, if any. The system may ask the person first.
pub fn read() -> Option<String> {
    let board = UIPasteboard::generalPasteboard();
    // SAFETY: a plain property read on the general pasteboard.
    unsafe { board.string() }.map(|text| text.to_string())
}

/// Puts `text` on the pasteboard (and so on the person's other devices
/// that share their clipboard).
pub fn write(text: &str) {
    let board = UIPasteboard::generalPasteboard();
    // SAFETY: a plain property write with a valid string.
    unsafe { board.setString(Some(&NSString::from_str(text))) };
}

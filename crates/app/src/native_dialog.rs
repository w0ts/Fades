//! The system's file and message dialogs: `rfd` where it has them, and on
//! iOS the same calls answered by `ios` (the Files app's picker for opening
//! files and folders; saving is still cancelled).

#[cfg(not(target_os = "ios"))]
pub(crate) use rfd::{FileDialog, MessageDialog, MessageLevel};

#[cfg(any(target_os = "ios", test))]
mod gone;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub(crate) use ios::{
    FileDialog, MessageDialog, MessageLevel, pasteboard, release_access, restore_access, scan_qr,
    share_file,
};

/// Nothing to restore: the desktop's dialogs hand out plain paths.
#[cfg(not(target_os = "ios"))]
pub(crate) fn restore_access() {}

/// Nothing to give back on the desktop.
#[cfg(not(target_os = "ios"))]
pub(crate) fn release_access(_path: &std::path::Path) {}

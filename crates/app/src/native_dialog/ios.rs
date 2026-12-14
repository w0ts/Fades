//! `rfd`'s calls as the app uses them, on iOS: the Files app's picker opens
//! files and folders (`picker`); saving a file is not there yet and is
//! cancelled. Also the system pasteboard (`pasteboard`) and the camera's QR
//! code scanner (`scanner`).

use std::path::{Path, PathBuf};

pub mod pasteboard;
mod picker;
mod scanner;
mod share;

use picker::{Kind, pick};
pub use picker::{release_access, restore_access};
pub use scanner::scan_qr;
pub use share::share_file;

fn unavailable(what: &str) {
    log::warn!("{what}: not available in the iOS build yet");
}

#[derive(Debug, Default, Clone)]
pub struct FileDialog;

impl FileDialog {
    pub fn new() -> Self {
        Self
    }

    #[must_use]
    pub fn add_filter(self, _name: impl Into<String>, _extensions: &[impl ToString]) -> Self {
        self
    }

    #[must_use]
    pub fn set_directory(self, _path: impl AsRef<Path>) -> Self {
        self
    }

    #[must_use]
    pub fn set_file_name(self, _name: impl Into<String>) -> Self {
        self
    }

    pub fn pick_file(self) -> Option<PathBuf> {
        pick(Kind::Files, false).into_iter().next()
    }

    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        Some(pick(Kind::Files, true)).filter(|paths| !paths.is_empty())
    }

    pub fn pick_folder(self) -> Option<PathBuf> {
        pick(Kind::Folders, false).into_iter().next()
    }

    pub fn pick_folders(self) -> Option<Vec<PathBuf>> {
        Some(pick(Kind::Folders, true)).filter(|paths| !paths.is_empty())
    }

    pub fn save_file(self) -> Option<PathBuf> {
        unavailable("save a file");
        None
    }
}

/// The levels the app uses (`rfd` has more).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageLevel {
    Error,
}

#[derive(Debug, Clone)]
pub struct MessageDialog {
    title: String,
    description: String,
}

impl MessageDialog {
    pub fn new() -> Self {
        Self {
            title: String::new(),
            description: String::new(),
        }
    }

    #[must_use]
    pub fn set_level(self, _level: MessageLevel) -> Self {
        self
    }

    #[must_use]
    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    #[must_use]
    pub fn set_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn show(self) {
        log::error!("{}: {}", self.title, self.description);
    }
}

impl Default for MessageDialog {
    fn default() -> Self {
        Self::new()
    }
}

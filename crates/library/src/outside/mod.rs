pub mod anlz;
pub mod collection_file;
pub mod engine;
pub mod guest;
pub mod onelibrary;
pub mod serato;
mod sqlcipher;
pub mod virtualdj;

use std::path::{Path, PathBuf};

use crate::external::ExternalLibrary;

pub fn drives() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(windows) {
        for letter in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", char::from(letter)));
            if root.is_dir() {
                out.push(root);
            }
        }
        return out;
    }
    let user = std::env::var("USER").unwrap_or_default();
    let parents = if cfg!(target_os = "macos") {
        vec![PathBuf::from("/Volumes")]
    } else {
        vec![
            PathBuf::from("/media").join(&user),
            PathBuf::from("/run/media").join(&user),
        ]
    };
    for parent in parents {
        if let Ok(entries) = std::fs::read_dir(&parent) {
            out.extend(
                entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir() && !p.is_symlink()),
            );
        }
    }
    out
}

/// Another DJ program whose library the app reads, on the computer or on a
/// drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Program {
    Serato,
    VirtualDj,
    EngineDj,
    OneLibrary,
}

impl Program {
    pub const ALL: [Self; 4] = [
        Self::Serato,
        Self::VirtualDj,
        Self::EngineDj,
        Self::OneLibrary,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Serato => "Serato",
            Self::VirtualDj => "VirtualDJ",
            Self::EngineDj => "Engine DJ",
            Self::OneLibrary => "OneLibrary",
        }
    }

    /// Its libraries on this computer and its drives. Reads the disk.
    pub fn find(self) -> Vec<PathBuf> {
        match self {
            Self::Serato => serato::find(),
            Self::VirtualDj => virtualdj::find(),
            Self::EngineDj => engine::find(),
            Self::OneLibrary => onelibrary::find(),
        }
    }

    /// Its library on the drive mounted at `drive`, if it holds one. Reads
    /// the disk.
    pub fn on_drive(self, drive: &Path) -> Option<PathBuf> {
        match self {
            Self::Serato => serato::on_drive(drive),
            Self::VirtualDj => virtualdj::on_drive(drive),
            Self::EngineDj => engine::on_drive(drive),
            Self::OneLibrary => onelibrary::on_drive(drive),
        }
    }

    /// Reads the library at `root` (as `find` or `on_drive` gave it).
    pub fn read(self, root: &Path) -> crate::Result<ExternalLibrary> {
        match self {
            Self::Serato => serato::read(root),
            Self::VirtualDj => virtualdj::read(root),
            Self::EngineDj => engine::read(root),
            Self::OneLibrary => onelibrary::read(root),
        }
    }
}

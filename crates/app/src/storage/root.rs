//! What the settings keep about the root folder: which kind of place it is,
//! and how the move of the earlier files into it stands.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Which of the places offered the root is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RootKind {
    /// Fades' own place: `Music/Fades` on a computer, the app's folder in
    /// the Files app on an iPhone or iPad (deleted with the app).
    #[default]
    InFades,
    /// The `Music` folder of On My iPhone or On My iPad, picked in Files.
    DeviceMusic,
    /// Any other folder.
    Custom,
}

/// The move of the files Fades kept elsewhere into the root.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MoveState {
    /// Not asked yet.
    #[default]
    Never,
    /// Asked for, not begun.
    Offered,
    /// Under way, or cut short: its log. It goes on at the next start.
    Running(PathBuf),
    /// Made, but for what the decks had loaded: that goes at the next
    /// start.
    Waiting(PathBuf),
    /// The person stopped it, or a drive was gone: the rest goes when they
    /// say so.
    Stopped(PathBuf),
    /// Made: its log, for the undo.
    Done(PathBuf),
    /// The undo is under way, or was cut short.
    Undoing(PathBuf),
    /// The files stay where they are.
    Declined,
}

impl MoveState {
    /// The log of the move made or begun last.
    pub fn log(&self) -> Option<&Path> {
        match self {
            Self::Running(log)
            | Self::Waiting(log)
            | Self::Stopped(log)
            | Self::Done(log)
            | Self::Undoing(log) => Some(log),
            Self::Never | Self::Offered | Self::Declined => None,
        }
    }

    /// Files are on their way: nothing else may look at them.
    pub fn under_way(&self) -> bool {
        matches!(self, Self::Running(_) | Self::Undoing(_))
    }
}

//! What the settings keep about the root folder: which kind of place it is,
//! and how the move of the earlier files into it stands.

use std::path::PathBuf;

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
    /// Under way, or stopped halfway: its log.
    Running(PathBuf),
    /// Made: its log, for the undo.
    Done(PathBuf),
    /// The files stay where they are.
    Declined,
}

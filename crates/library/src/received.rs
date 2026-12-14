//! Received music: where a track another device sent lands on this one.
//!
//! A received file goes to `<received folder>/<sender's folder>/<place>`,
//! where the place is the file's path inside the sender's music folder
//! (`Techno/2024/track.mp3`), worked out on the sender ([`place_of`]) and
//! cleaned here ([`safe_place`]) whatever was sent. A sender that sends no
//! place (an earlier version) gets the fallback: the file name alone.
//!
//! The rules are pure ([`rules`]); the tables that remember where each
//! received file went and which folder each sender has are in [`tables`].

pub mod rules;
pub mod tables;

pub use rules::{
    Target, clean_name, clean_part, fallback_place, free_path, place_of, safe_place, sender_folder,
    target,
};
pub use tables::{Origin, PlacedFile, ReceivedFile, Sender};

/// What a sender's places are worked out from: its music folders (all its
/// collections') and its destination folders for receiving.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    pub music: Vec<std::path::PathBuf>,
    pub received: Vec<std::path::PathBuf>,
}

impl Roots {
    pub fn is_empty(&self) -> bool {
        self.music.is_empty() && self.received.is_empty()
    }
}

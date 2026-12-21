//! Snapshots of Overbridge boxes: a box's whole live project kept as a
//! file of Fades' own (`.fsnap`, the box's bytes inside), one folder per
//! device type in the app's data, shown in the library's Overbridge
//! section. Taken from an Overbridge deck, loaded back onto one of the same
//! device type after a question (`crate::dn2` runs the jobs).

pub mod fsnap;
pub mod listing;
pub mod rules;
pub mod store;

pub use rules::{Facts, LoadPlan};
pub use store::{Entry, Store};

/// A snapshot dragged from the library onto a deck: its file, and its
/// folder's device type and description (a deck it is carried over says
/// whether it takes it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotDrag {
    pub path: std::path::PathBuf,
    pub device_type: String,
    pub meta: fsnap::Meta,
}

impl SnapshotDrag {
    /// The library's snapshot `entry`, carried.
    pub fn of(entry: &Entry) -> Self {
        Self {
            path: entry.path.clone(),
            device_type: entry.device_type.clone(),
            meta: entry.meta.clone(),
        }
    }

    /// The name the library shows for it: its file's.
    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    }
}

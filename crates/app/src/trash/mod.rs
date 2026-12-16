//! Where the files a person deletes go: the system's Trash on computers,
//! which keeps and empties it its own way; Fades' own on iPhone and iPad,
//! where there is none ([`own`]).
//!
//! [`Trash::put`] is the one way in. It blocks (a network drive can take
//! seconds), so it is called off the interface's thread, and it never
//! deletes: when the trash does not take a file, the file is where it was.

mod deletion;
mod keep;
mod memory;
mod own;
mod record;
pub mod rules;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::looked_at;

use std::path::{Path, PathBuf};

use fades_library::KeptTrack;

pub use deletion::{delete_for_good, gone_already};
pub use memory::{FOLDER as MEMORY_FOLDER, Found, Identity, Index, Memory};
pub use own::{Emptied, FOLDER, Item, Listing, Own, Returned};
pub use record::{LostSound, Reason, What};
pub use rules::KeepFor;

use crate::i18n::tr;

/// A file to put in the trash, with what goes with it.
#[derive(Debug, Clone, Default)]
pub struct Put {
    pub file: PathBuf,
    pub reason: Reason,
    /// What the library had on it, to bring the track back whole
    /// (`Library::keep_track`); only Fades' own trash keeps it.
    pub kept: Option<KeptTrack>,
    pub what: What,
}

/// Puts a file in the system's Trash, or says why not.
pub type Trasher = fn(&Path) -> Result<(), String>;

/// The trash of this device.
#[derive(Debug, Clone)]
pub enum Trash {
    System(Trasher),
    Own(Own),
}

impl Default for Trash {
    /// One that takes nothing, until the app's start sets the device's: a
    /// test never reaches the person's Trash.
    fn default() -> Self {
        Self::System(none)
    }
}

impl Trash {
    /// The trash the files deleted on this device go to.
    pub fn of_this_device() -> Self {
        Self::with(SYSTEM, || crate::dirs::data().join(FOLDER))
    }

    /// The system's Trash where there is one, else Fades' own in `folder`.
    fn with(system: Option<Trasher>, folder: impl FnOnce() -> PathBuf) -> Self {
        system.map_or_else(|| Self::Own(Own::new(folder())), Self::System)
    }

    /// Fades' own trash, where that is the one in use.
    pub fn own(&self) -> Option<&Own> {
        match self {
            Self::System(_) => None,
            Self::Own(own) => Some(own),
        }
    }

    /// Puts a file in the trash, and the track list beside a recording with
    /// it. Ok: it is there. An error says why it is not, and the file is
    /// where it was.
    pub fn put(&self, put: &Put) -> Result<(), String> {
        match self {
            Self::System(trasher) => {
                trasher(&put.file)?;
                for companion in companions(put) {
                    if let Err(e) = trasher(&companion) {
                        log::warn!("trash: {} stays: {e}", companion.display());
                    }
                }
                Ok(())
            }
            Self::Own(own) => own.put(put, now_ms()),
        }
    }
}

/// The files that mean nothing without the one of `put`: they go and come
/// back with it.
fn companions(put: &Put) -> Vec<PathBuf> {
    let list = crate::track_list::file::beside(&put.file);
    let there = put.what == What::File && list != put.file && list.is_file();
    there.then_some(list).into_iter().collect()
}

/// A folder, not a link to one.
fn is_folder(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn none(_: &Path) -> Result<(), String> {
    Err(tr("There is no Trash here.").to_owned())
}

/// The system's Trash; iPhone and iPad have none.
#[cfg(target_os = "ios")]
const SYSTEM: Option<Trasher> = None;
#[cfg(not(target_os = "ios"))]
const SYSTEM: Option<Trasher> = Some(system);

#[cfg(not(target_os = "ios"))]
fn system(file: &Path) -> Result<(), String> {
    #[cfg_attr(
        not(target_os = "macos"),
        expect(unused_mut, reason = "set on macOS only")
    )]
    let mut context = ::trash::TrashContext::default();
    // The system's own call: no request to control the Finder, no sound.
    #[cfg(target_os = "macos")]
    ::trash::macos::TrashContextExtMacos::set_delete_method(
        &mut context,
        ::trash::macos::DeleteMethod::NsFileManager,
    );
    context.delete(file).map_err(|e| e.to_string())
}

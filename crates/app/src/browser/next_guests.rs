//! The guest drives ticked as collections, in Next: the tracks their
//! analysis files describe join the suggestions (`guests::next_pool`), but
//! those the active collections hold already (the same file or the same
//! song: the library's copy wins, as in the Collection list).

use std::hash::{Hash, Hasher};

use fades_library::external::ExternalTrack;

use super::Browser;
use crate::guests::next_pool::{self, Drive, DriveFile, next_index};
use crate::guests::same_song::Songs;

/// A guest's analysis file as read (`None` while it is not), and a count
/// of its changes.
#[derive(Debug, Default)]
pub(super) struct GuestFile {
    pub(super) read: Option<DriveFile>,
    pub(super) version: u64,
}

/// The guests' tracks in Next, what they were built from, and the drive
/// analysed for it.
#[derive(Default)]
pub(super) struct InNext {
    pub(super) pool: next_pool::NextPool,
    pub(super) signature: Option<u64>,
    pub(super) analysing: crate::guest_analysis::GuestAnalysis,
}

impl super::guests::Guest {
    /// What its analysis file gave (`None`: not read yet).
    pub(super) fn set_file(&mut self, file: Option<DriveFile>) {
        self.file = GuestFile {
            read: file,
            version: self.file.version + 1,
        };
    }
}

impl Browser {
    /// The ticked guest drives' analysis files, `None` for one not read
    /// yet.
    pub(super) fn ticked_guest_files(&self) -> Vec<Option<&DriveFile>> {
        self.scan
            .guests
            .list
            .iter()
            .filter(|g| self.in_collection(g))
            .map(|g| g.file.read.as_ref())
            .collect()
    }

    /// What Next's guest tracks are built from: the ticked guests, their
    /// tracks and files, and the collection the same songs are looked for
    /// in.
    fn next_guest_signature(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for g in self
            .scan
            .guests
            .list
            .iter()
            .filter(|g| self.in_collection(g))
        {
            (g.id, g.library.tracks.len(), g.file.version).hash(&mut h);
        }
        (self.collections.members_version, self.rows.len()).hash(&mut h);
        h.finish()
    }

    /// Builds Next's guest tracks again when what they come from changed,
    /// and hands them to the matching.
    pub(super) fn refresh_next_guests(&mut self) {
        let signature = self.next_guest_signature();
        if self.scan.guests.in_next.signature == Some(signature) {
            return;
        }
        self.scan.guests.in_next.signature = Some(signature);
        let mut pool = self.next_pool();
        self.sounds.retain(|id, _| next_index(*id).is_none());
        self.sounds.extend(std::mem::take(&mut pool.sounds));
        self.suggestions
            .matching
            .set_guests(pool.rows.clone(), std::mem::take(&mut pool.measures));
        self.scan.guests.in_next.pool = pool;
    }

    fn next_pool(&self) -> next_pool::NextPool {
        let collection = self.collection_tracks();
        let songs = Songs::new(
            collection
                .iter()
                .filter_map(|&id| self.row(id))
                .map(|r| (r.artist.as_str(), r.title.as_str(), r.duration_s)),
        );
        let drives: Vec<Drive> = self
            .scan
            .guests
            .list
            .iter()
            .filter(|g| self.in_collection(g))
            .filter_map(|g| {
                Some(Drive {
                    guest: g.id,
                    root: &g.root,
                    tracks: &g.library.tracks,
                    file: g.file.read.as_ref()?,
                })
            })
            .collect();
        // On the user's own key, the tracks exported from the library's files.
        let held: std::collections::HashSet<&str> = self
            .scan
            .guests
            .list
            .iter()
            .filter(|g| self.in_collection(g))
            .flat_map(|g| {
                (0..g.library.tracks.len())
                    .filter(|&t| self.guest_track_held(g, t))
                    .map(|t| g.library.tracks[t].path.as_str())
            })
            .collect();
        let left_out = |t: &ExternalTrack| {
            held.contains(t.path.as_str()) || songs.has(&t.artist, &t.title, t.duration_s)
        };
        next_pool::build(
            &drives,
            &left_out,
            &super::external::row,
            fades_separate::embed::MODEL,
        )
    }

    /// `ids` (Next's list) without the library tracks outside the active
    /// collections; the ticked guests' tracks stay.
    pub(super) fn next_only(&self, ids: Vec<i64>) -> Vec<i64> {
        let (guests, library): (Vec<i64>, Vec<i64>) =
            ids.iter().partition(|id| next_index(**id).is_some());
        let kept: std::collections::HashSet<i64> = self
            .collection_only(library)
            .into_iter()
            .chain(guests)
            .collect();
        ids.into_iter().filter(|id| kept.contains(id)).collect()
    }

    /// The notes under Next's bar (tests).
    #[cfg(test)]
    pub(crate) fn next_notes(&self) -> Vec<&'static str> {
        next_pool::notes(&self.ticked_guest_files())
    }

    /// The guest `id`'s analysis file is `file` (tests).
    #[cfg(test)]
    pub(crate) fn set_guest_file(&mut self, id: u64, file: DriveFile) {
        if let Some(g) = self.scan.guests.list.iter_mut().find(|g| g.id == id) {
            g.set_file(Some(file));
        }
    }
}

#[cfg(test)]
#[path = "next_guests_tests.rs"]
mod tests;

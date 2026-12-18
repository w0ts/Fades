//! Second copies in a shared collection. Two files of one recording were
//! merged on another device: its one track is in a collection of its own
//! there, that is not shared with this device, and the file that came from
//! the shared one is still here, beside the copy that is shared. It goes to
//! the trash.
//!
//! Only when the other copy is sure: the two go by one identity (the merge
//! came here), and that copy is in the same collection there and here, with
//! its file. A track that is merely no longer in the shared collection there
//! stays (its folder may have been taken off it): that is `leaving`'s to say.
//! So does one that something else here points to.
//!
//! Nothing of it is told to the other devices: the track did not leave the
//! shared collection, it never was in it there.

use std::path::Path;

use fades_syncdata::leaving::{Look, Shared};
use fades_syncdata::scope_db;

use super::Run;
use crate::browser::is_inside_other_app_data;

impl Run<'_> {
    /// Puts the second copies in collection `id` in the trash; whether any
    /// went. `now`: what it holds.
    pub(super) fn second_copies(
        &mut self,
        id: &str,
        shared: &Shared,
        now: &Look,
    ) -> Result<bool, String> {
        if !shared.looked {
            return Ok(false);
        }
        let mut went = false;
        for (uid, file) in &now.members {
            if !self.stray(uid, id) {
                continue;
            }
            let path = Path::new(file);
            let row = match self.lib.row_at_path(file) {
                Ok(Some((row, Some(it)))) if it == *uid => row,
                _ => continue,
            };
            let Some(by) = self.shared_copy(id, row, (uid, file), now)? else {
                continue;
            };
            if !path.is_file() || is_inside_other_app_data(path) {
                continue;
            }
            let mut left = self.left(uid);
            left.insert(id.to_owned());
            if !self.pointers(uid, row, path, &left)?.is_empty() {
                continue;
            }
            if self.job.loaded.contains(file) {
                self.done.waiting += 1;
                continue;
            }
            went |= self.trash(uid, row, path, &by);
        }
        Ok(went)
    }

    /// The device (its ID) that shares another copy of track `uid` in the
    /// collection `id`, where that copy is in it here too, with its file.
    fn shared_copy(
        &mut self,
        id: &str,
        row: i64,
        (uid, file): (&str, &str),
        now: &Look,
    ) -> Result<Option<String>, String> {
        let names =
            scope_db::earlier_uids(self.lib.sync_connection(), row).map_err(|e| e.to_string())?;
        let copy = |name: &String| {
            let other = now.members.get(name)?;
            let there = name != uid && other != file && Path::new(other).is_file();
            there.then(|| self.offers().sharing(name, id))?
        };
        Ok(names.iter().find_map(copy).map(str::to_owned))
    }
}

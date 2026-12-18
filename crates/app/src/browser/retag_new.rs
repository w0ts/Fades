//! New files an add-on brought: looked up by themselves once they are in the
//! library, and their empty fields filled from the sure answers. Quietly: an
//! unsure one waits in the review, as after any lookup.

use std::collections::HashSet;
use std::path::PathBuf;

use fades_library::TrackRow;
use fades_library::retag::store;

use super::Browser;
use crate::track_edit::Edit;

/// The new files on their way through a lookup.
#[derive(Debug, Default)]
pub(super) struct NewFiles {
    /// Not in the library yet, or behind a running lookup.
    waiting: HashSet<String>,
    /// The tracks of the running lookup to fill when it ends.
    filling: HashSet<i64>,
}

impl Browser {
    /// Looks `files` up as soon as the library has them. A track with an
    /// answer is not asked about again, but filled from it when it has
    /// neither genre nor label yet.
    pub(crate) fn look_up_new(&mut self, files: &[PathBuf]) {
        let files = files.iter().map(|f| f.to_string_lossy().into_owned());
        self.retag.new.waiting.extend(files);
    }

    /// Starts the lookup of the new files that joined the library, when none
    /// runs.
    pub(super) fn start_new_lookup(&mut self) {
        if self.retag.new.waiting.is_empty() || self.retag.job.is_some() {
            return;
        }
        let (here, waiting) = std::mem::take(&mut self.retag.new.waiting)
            .into_iter()
            .partition(|path| self.by_path.contains_key(path));
        self.retag.new.waiting = waiting;
        let here: HashSet<String> = here;
        let rows: Vec<TrackRow> = here
            .iter()
            .filter_map(|path| self.row(self.track_of_file(path)?).cloned())
            .collect();
        if rows.is_empty() {
            return;
        }
        let lookups = self.with_lib_value(|lib| lib.lookups()).unwrap_or_default();
        let asked = Self::catalogue().filter(|c| c.ready()).map(|_| {
            self.with_lib_value(|lib| lib.catalogue_rows())
                .unwrap_or_default()
        });
        let todo = store::pending(&rows, &lookups, asked.as_ref(), false);
        let bare = rows
            .iter()
            .filter(|t| t.genre.is_empty() && t.label.is_empty())
            .map(|t| t.id);
        self.retag.new.filling = todo.iter().map(|(id, _)| *id).chain(bare).collect();
        if todo.is_empty() {
            self.fill_new();
            return;
        }
        self.start_lookup(todo, false);
        // Only a lookup asked for one track from its menu is reported.
        if let Some(job) = &mut self.retag.job {
            job.single = None;
        }
    }

    /// The lookup ended: the new tracks' empty fields take what it found. No
    /// step of Undo: the user changed nothing.
    pub(super) fn fill_new(&mut self) {
        let ids = std::mem::take(&mut self.retag.new.filling);
        if ids.is_empty() {
            return;
        }
        let plan = self.fill_plan(Some(&ids));
        let edits: Vec<(i64, Vec<Edit>)> = self.fill_edits(&plan);
        self.apply_edits(&edits);
    }
}

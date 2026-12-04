//! The browser's side of automatic cues: keeping what an analysis found in
//! the library, and giving the section-cue runs the stored cues instead of
//! looking at the audio again (rules in `crate::automatic_cues`).

use fades_library::automatic_cues::{AutomaticCue, AutomaticCues};

use crate::automatic_cues;
use crate::section_cues::{Found, Job, Purpose};

use super::Browser;

impl Browser {
    /// Keeps the automatic cues an analysis found for `track`.
    pub(super) fn store_automatic_cues(&mut self, track: i64, found: &AutomaticCues) {
        if track <= 0 {
            return;
        }
        let saved = self.with_lib(|lib| lib.save_automatic_cues(track, found));
        if saved.is_ok() {
            self.automatic_changed.push(track);
        }
        Self::report(saved);
    }

    /// The tracks whose automatic cues changed since the last call.
    pub(crate) fn take_automatic_changed(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.automatic_changed)
    }

    /// The stored automatic cues of `track`, in time order.
    pub(crate) fn automatic_cues(&self, track: i64) -> Vec<AutomaticCue> {
        let Ok(lib) = &self.lib else {
            return Vec::new();
        };
        match lib.automatic_cues(track) {
            Ok(found) => found.map_or_else(Vec::new, |f| f.cues),
            Err(e) => {
                log::warn!("cannot read the automatic cues of track {track}: {e}");
                Vec::new()
            }
        }
    }

    /// Looks for the automatic cues of a track analysed outside the queue
    /// (on load), on the grid stored for it.
    pub(crate) fn find_automatic_cues(&mut self, track: i64) {
        let Some(row) = self.row_or_library(track) else {
            return;
        };
        let grid = fades_library::grid::track_map(&row, &[]);
        let file = fades_library::paths::local_file(&row.path);
        if let (Some(grid), Some(file)) = (grid, file) {
            self.queue_sections(vec![(track, file, grid)], Purpose::Store);
        }
    }

    /// Runs `jobs`: a track whose automatic cues were found on its grid as
    /// it is now is answered from them; the others are looked at.
    pub(super) fn queue_sections(&mut self, jobs: Vec<Job>, purpose: Purpose) {
        let Some(ctx) = self.ctx.clone() else { return };
        let mut look = Vec::new();
        for (track, file, grid) in jobs {
            let stored = self
                .lib
                .as_ref()
                .ok()
                .and_then(|lib| lib.automatic_cues(track).ok().flatten())
                .filter(|found| automatic_cues::fresh(found, &grid));
            match stored {
                Some(found) => {
                    let sections = automatic_cues::candidates(&found);
                    self.section_jobs.ready(Found {
                        track,
                        grid,
                        why: if sections.is_empty() {
                            crate::section_cues::no_sections_reason(f64::INFINITY)
                        } else {
                            ""
                        },
                        sections: Ok(sections),
                        purpose,
                        from_store: true,
                    });
                }
                None => look.push((track, file, grid)),
            }
        }
        if !look.is_empty() {
            self.section_jobs.add(look, purpose, &ctx);
        }
        ctx.request_repaint();
    }
}

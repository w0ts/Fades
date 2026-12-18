//! The browser's side of automatic cues: keeping what an analysis found in
//! the library, and giving the section-cue runs the stored cues and map
//! instead of looking at the audio again (rules in `crate::automatic_cues`).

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

    /// Looks at the section map of a loaded track, once a session: one is
    /// found when its stored cues have none (tracks analysed before section
    /// maps, or outside the decks), and found again from its stems when the
    /// stored one came from the mix but stems are there now (made, synced,
    /// shared or put beside the track since).
    pub(crate) fn find_section_map(&mut self, track: i64, stored: &[AutomaticCue]) {
        if track <= 0 || self.maps_asked.contains(&track) {
            return;
        }
        if !stored.iter().any(crate::track_sections::is_section) {
            self.maps_asked.insert(track);
            if let Some(job) = self.section_job(track) {
                self.queue_sections(vec![job], Purpose::Map);
            }
        } else if !crate::track_sections::map_from_stems(stored) {
            self.find_section_map_from_stems(track);
        }
    }

    /// Looks for `track`'s section map again from its stems, when it has
    /// some now, which give the finer map: the found map is replaced, the
    /// user's own sections (cues and removed marks) stay as they are.
    pub(crate) fn find_section_map_from_stems(&mut self, track: i64) {
        let Some(ctx) = self.ctx.clone() else { return };
        self.maps_asked.insert(track);
        // Looked for afresh: stems may have come since the last look.
        self.generated.borrow_mut().remove(&track);
        let Some(stems) = self.stems_path(track) else {
            return;
        };
        if let Some(job) = self.section_job(track) {
            self.section_jobs
                .add(vec![job], vec![Some(stems)], Purpose::Map, &ctx);
        }
    }

    /// `track`'s grid changed: the sections and automatic cues found on the
    /// earlier one are looked for again on it, and the pads filled from them
    /// follow. A track never looked at is left for when it is loaded.
    pub(super) fn sections_on_new_grid(&mut self, track: i64) {
        let looked_at = self
            .lib
            .as_ref()
            .is_ok_and(|lib| matches!(lib.automatic_cues(track), Ok(Some(_))));
        if !looked_at {
            return;
        }
        if let Some(job) = self.section_job(track) {
            self.queue_sections(vec![job], Purpose::Map);
        }
    }

    /// The section job of `track`: its file and its stored grid.
    pub(super) fn section_job(&self, track: i64) -> Option<Job> {
        let row = self.row_or_library(track)?;
        let grid = fades_library::grid::track_map(&row, &[])?;
        let file = fades_library::paths::local_file(&row.path)?;
        Some((track, file, grid))
    }

    /// Runs `jobs`: a track whose automatic cues (and, unless only they are
    /// wanted, its section map, which the pads come from) were found on its
    /// grid as it is now is answered from them; the others are looked at,
    /// from their stems when they have some.
    pub(super) fn queue_sections(&mut self, jobs: Vec<Job>, purpose: Purpose) {
        let Some(ctx) = self.ctx.clone() else { return };
        let mut look = Vec::new();
        for (track, file, grid) in jobs {
            let stored = self
                .lib
                .as_ref()
                .ok()
                .and_then(|lib| lib.automatic_cues(track).ok().flatten())
                .filter(|found| {
                    automatic_cues::fresh(found, &grid)
                        && (purpose == Purpose::Store || crate::track_sections::has_map(found))
                });
            match stored {
                Some(found) => {
                    let sections = automatic_cues::candidates(&found);
                    self.section_jobs.ready(Found {
                        track,
                        grid,
                        sections: Ok(sections),
                        map: crate::track_sections::FoundMap::default(),
                        purpose,
                        from_store: true,
                    });
                }
                None => look.push((track, file, grid)),
            }
        }
        if !look.is_empty() {
            let stems = look
                .iter()
                .map(|(track, _, _)| self.stems_path(*track))
                .collect();
            self.section_jobs.add(look, stems, purpose, &ctx);
        }
        ctx.request_repaint();
    }
}

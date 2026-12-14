//! "Analyse harder" in a track's menu: the beat model on the track's stems
//! (drums and bass, and the drums alone) rather than the whole mix, for
//! the tracks whose grid the usual analysis cannot place. A track without
//! stems is separated first, as "Generate Stems" does (asking for the stem
//! model when it is not there). The grid found replaces the track's only
//! when it is clearly tighter at the same beat
//! ([`fades_analysis::flexgrid::harder`]); the grid it had stays in the
//! Track Editor to go back to. Locked tracks are left alone.

use std::path::PathBuf;

use super::Browser;
use crate::activity::Level;
use crate::beat_grid_queue::Job;
use crate::i18n::tr;

impl Browser {
    /// "Analyse harder" on the selected tracks.
    pub(super) fn harder_on_selection(&mut self) {
        let tracks = self.resolve_selection();
        self.analyse_harder(&tracks);
    }

    /// The job "Analyse harder" gives track `id`, once it has stems.
    fn harder_job(&self, id: i64, stems: PathBuf) -> Option<Job> {
        let job = self.beat_grid_job(id)?;
        Some(Job {
            stems: Some(stems),
            harder: true,
            ..job
        })
    }

    /// Runs "Analyse harder" on `tracks`: those with stems go to the beat
    /// model now, the others are separated first. Locked tracks, tracks
    /// whose file is away, and tracks that cannot have stems are left out.
    /// Nothing with the feature off; without the model, asks to download
    /// it first.
    pub(crate) fn analyse_harder(&mut self, tracks: &[i64]) {
        if !self.beat_grids.on {
            return;
        }
        let Some(ctx) = self.ctx.clone() else { return };
        if self.beat_grids.model.is_none() {
            self.ask_beat_model(tracks, true);
            return;
        }
        let mut jobs = Vec::new();
        let mut left = 0;
        for &id in tracks {
            let open = self.row_or_library(id).is_some_and(|r| !r.locked);
            match self.stems_path(id) {
                Some(stems) if open => match self.harder_job(id, stems) {
                    Some(job) => jobs.push(job),
                    None => left += 1,
                },
                None if open && self.can_generate_stems(id) => {
                    self.harder_waiting.insert(id);
                    self.generate_stems(id);
                }
                _ => left += 1,
            }
        }
        if left > 0 {
            self.activity.push(
                Level::Info,
                format!(
                    "{} {}",
                    tr("Not analysed harder (locked, the file is away, or no stems):"),
                    super::analysis::count(left)
                ),
            );
        }
        self.beat_grids.now(jobs, &ctx);
    }

    /// A separation of `track` ended: when "Analyse harder" waits for it,
    /// the track goes on to the beat model, or is dropped if it failed. A
    /// refusal for memory is tried again later, so the track keeps waiting.
    pub(super) fn harder_after_stems(&mut self, track: i64, result: &Result<PathBuf, String>) {
        if !self.harder_waiting.contains(&track) {
            return;
        }
        let stems = match result {
            Err(e) if crate::memory::is_memory_refusal(e) => return,
            Err(_) => None,
            Ok(stems) => Some(stems.clone()),
        };
        self.harder_waiting.remove(&track);
        let job = stems.and_then(|s| self.harder_job(track, s));
        match (job, self.ctx.clone()) {
            (Some(job), Some(ctx)) => {
                self.beat_grids.now(vec![job], &ctx);
            }
            _ => self.activity.push(
                Level::Info,
                format!(
                    "{} {}",
                    tr("Not analysed harder (no stems):"),
                    self.track_label(track)
                ),
            ),
        }
    }

    /// "Analyse harder" gave `name` a tighter grid.
    pub(super) fn harder_found(&mut self, name: &str) {
        crate::toast::info(format!("{} {name}", tr("Tighter grid found:")));
        self.activity
            .push(Level::Done, format!("{} {name}", tr("Tighter grid found:")));
    }

    /// "Analyse harder" kept `name`'s grid.
    pub(super) fn harder_kept(&mut self, name: &str) {
        crate::toast::info(format!("{} {name}", tr("No better grid found:")));
        self.activity.push(
            Level::Done,
            format!("{} {name}", tr("No better grid found:")),
        );
    }
}

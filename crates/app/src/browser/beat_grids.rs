//! The beat grid analysis in the browser: which tracks it takes, and where
//! its grids go. "Analyse beat grid" in a track's menu takes the tracks picked and
//! replaces their grid; on its own only bar one is looked for (`bar_one`).
//! A grid it gives is
//! stored with the one the track had before
//! ([`fades_library::grid_versions`]), and goes to the decks holding the
//! track.

use std::path::PathBuf;

use fades_formats::tempo::TempoMap;

use super::{AnalysedGrid, Browser};
use crate::activity::Level;
use crate::beat_grid_queue::{Done, Job, What};
use crate::i18n::tr;

impl Browser {
    /// The beat model's file, when it is there.
    pub fn set_beat_model(&mut self, model: Option<PathBuf>) {
        self.beat_grids.model = model;
    }

    /// The job for track `id`, when its file is there.
    pub(super) fn beat_grid_job(&self, id: i64) -> Option<Job> {
        let row = self.row_or_library(id)?;
        if self.unavailable(&row.path).is_some() {
            return None;
        }
        let file = fades_library::paths::local_file(&row.path)?;
        let lib = self.lib.as_ref().ok();
        let today = lib.and_then(|lib| lib.tempo_map(id).ok().flatten());
        let before = lib.and_then(|lib| lib.grid_before_unsettled(id).ok().flatten());
        Some(Job {
            track: id,
            stems: self.generated_stems(id),
            before: before.or_else(|| today.clone()),
            today,
            file,
            what: What::Grid,
            own: row.analysis_version.is_some(),
        })
    }

    /// "Analyse beat grid" on the selected tracks.
    pub(super) fn beat_grid_on_selection(&mut self) {
        let tracks = self.resolve_selection();
        self.analyse_beat_grids(&tracks);
    }

    /// Gives `tracks` a grid from the beat model now: the locked ones and
    /// those whose file is away are left out. Without the model, asks to
    /// download it first.
    pub(crate) fn analyse_beat_grids(&mut self, tracks: &[i64]) {
        let Some(ctx) = self.ctx.clone() else { return };
        if self.beat_grids.model.is_none() {
            self.ask_beat_model(tracks, false);
            return;
        }
        let jobs: Vec<Job> = tracks
            .iter()
            .filter(|&&id| self.row_or_library(id).is_some_and(|r| !r.locked))
            .filter_map(|&id| self.beat_grid_job(id))
            .collect();
        let left = tracks.len() - jobs.len();
        if left > 0 {
            self.activity.push(
                Level::Info,
                format!(
                    "{} {}",
                    tr("Beat grid not analysed (locked, or the file is away):"),
                    super::analysis::count(left)
                ),
            );
        }
        self.beat_grids.now(jobs, &ctx);
    }

    /// Stores the grids the analysis gave, and follows the beat model's
    /// download. Returns the grids for the decks.
    pub(crate) fn collect_beat_grids(&mut self) -> Vec<AnalysedGrid> {
        self.poll_beat_model();
        let done = self.beat_grids.poll();
        done.into_iter()
            .filter_map(|d| self.store_beat_grid(d))
            .collect()
    }

    pub(crate) fn store_beat_grid(&mut self, done: Done) -> Option<AnalysedGrid> {
        if done.what == What::BarOne {
            return self.store_bar_one(done);
        }
        let track = done.track;
        let harder = done.what == What::Harder;
        let name = self.track_label(track);
        let map = match done.result {
            Ok(Some(map)) => map,
            Ok(None) if harder => {
                self.harder_kept(&name);
                return None;
            }
            Ok(None) => {
                self.activity.push(
                    Level::Done,
                    format!("{} {name}", tr("Beat grid: no clearer grid found, kept:")),
                );
                return None;
            }
            Err(e) => {
                log::warn!("beat grids: track {track}: {e}");
                self.activity.push(
                    Level::Error,
                    format!("{} {name}: {e}", tr("Beat grid failed:")),
                );
                return None;
            }
        };
        let stored = self.with_lib_value(|lib| lib.save_analysed_grid(track, &map));
        self.refresh_track(track);
        self.tags_changed(&[track]);
        match stored {
            Ok(true) => {
                self.sections_on_new_grid(track);
                if harder {
                    self.harder_found(&name);
                } else {
                    self.activity
                        .push(Level::Done, format!("{} {name}", tr("Beat grid analysed:")));
                }
                Some(analysed(
                    track,
                    map,
                    self.row(track).and_then(|r| r.duration_s),
                ))
            }
            Ok(false) => None,
            Err(e) => {
                crate::toast::error(e.to_string());
                None
            }
        }
    }
}

/// The grid for the decks holding `track`.
pub(crate) fn analysed(track: i64, map: TempoMap, duration_s: Option<f64>) -> AnalysedGrid {
    let end = duration_s.unwrap_or_else(|| map.anchors()[map.anchors().len() - 1].time_s);
    AnalysedGrid {
        track,
        bpm: Some(map.main_bpm(end)),
        anchor_s: Some(map.first_bar_s()),
        map: Some(map),
        unasked: false,
    }
}

#[cfg(test)]
impl Browser {
    /// The analysis itself, for a test to give it a run without the model.
    pub(crate) fn beat_grids_mut(&mut self) -> &mut crate::beat_grid_queue::BeatGridQueue {
        &mut self.beat_grids
    }
}

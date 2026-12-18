//! Bar one of the tracks' grids. The tempo analysis finds the beats but not
//! which of them starts a bar: it takes the first beat of the file. The beat
//! model finds the bars, so a track just analysed, and a track loaded on a
//! deck that still has the grid of that analysis, has its bars numbered from
//! the model's downbeats where the low end agrees, in the background. The
//! tempo stays, and the beats too unless the model finds them halfway between
//! the grid's: the tempo analysis took the off-beat for the beat.
//!
//! A grid the analysis gave has no stored map; one the user edited, or the
//! beat grid analysis gave, has one. The grids the beat grid analysis of
//! earlier versions gave took the model's word for bar one, so they are
//! looked at too, until the user changes them. Looked at, a track's grid is stored as
//! its map, moved or not, so it is looked at once. Locked tracks, and every
//! track while the model is not there, are left alone.

use super::beat_grids::analysed;
use super::{AnalysedGrid, Browser};
use crate::activity::Level;
use crate::beat_grid_queue::{Done, Job, What};
use crate::i18n::tr;

impl Browser {
    /// `track` was just analysed: looks for bar one of its new grid.
    pub(crate) fn find_bar_one(&mut self, track: i64) {
        let Some(ctx) = self.ctx.clone().filter(|_| track > 0) else {
            return;
        };
        if self.row_or_library(track).is_none_or(|r| r.locked) {
            return;
        }
        if let Some(job) = self.beat_grid_job(track).filter(|j| j.today.is_some()) {
            let job = Job {
                what: What::BarOne,
                ..job
            };
            self.beat_grids.later(job, &ctx);
        }
    }

    /// `track` was loaded on a deck: looks for bar one when its grid is
    /// still the one an analysis gave and nobody looked yet.
    pub(crate) fn check_bar_one(&mut self, track: i64) {
        let imported = self
            .row_or_library(track)
            .is_some_and(|r| r.grid_map.is_none());
        if imported || self.unsettled(track) {
            self.find_bar_one(track);
        }
    }

    /// Whether `track` has an earlier version's analysed grid.
    fn unsettled(&self, track: i64) -> bool {
        self.lib
            .as_ref()
            .is_ok_and(|lib| matches!(lib.grid_before_unsettled(track), Ok(Some(_))))
    }

    /// Stores the grid with its bar one found. When the track's grid changed
    /// meanwhile the answer is for another grid: a new analysis's is looked
    /// at again, the user's stays. Returns the grid for the decks.
    pub(super) fn store_bar_one(&mut self, done: Done) -> Option<AnalysedGrid> {
        let track = done.track;
        let today = done.today?;
        let map = match done.result {
            Ok(found) => found.unwrap_or_else(|| today.clone()),
            Err(e) => {
                log::warn!("bar one: track {track}: {e}");
                return None;
            }
        };
        let now = self.with_lib_value(|lib| lib.tempo_map(track));
        if !matches!(now, Ok(Some(now)) if now == today) {
            self.check_bar_one(track);
            return None;
        }
        let moved = map != today;
        let analysed_before = self.unsettled(track);
        let stored = self.with_lib_value(|lib| {
            if moved || analysed_before {
                lib.save_analysed_grid(track, &map)
            } else {
                lib.save_grid_map(track, &map)
            }
        });
        match stored {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => {
                log::warn!("bar one: track {track}: {e}");
                return None;
            }
        }
        self.refresh_track(track);
        if moved {
            self.tags_changed(&[track]);
            self.sections_on_new_grid(track);
            let name = self.track_label(track);
            self.activity
                .push(Level::Done, format!("{} {name}", tr("Bar lines moved:")));
        }
        let end = self.row_or_library(track).and_then(|r| r.duration_s);
        Some(AnalysedGrid {
            unasked: true,
            ..analysed(track, map, end)
        })
    }
}

//! The browser's side of section cues: starting the look at the selected
//! tracks, storing what it finds and setting the pads from the track's
//! section map.

use std::path::PathBuf;

use fades_library::CuePoint;
use fades_library::automatic_cues::FilledSlot;

use crate::activity::Level;
use crate::automatic_cues;
use crate::cue_list::CueList;
use crate::i18n::tr;
use crate::section_cues::{self, Job, Purpose};
use crate::track_sections::{self, Section};

use super::Browser;

impl Browser {
    pub(super) fn section_cues_on_selection(&mut self) {
        let tracks = self.resolve_selection();
        self.set_section_cues(&tracks);
    }

    /// Starts the detection on the tracks that have a file and a beatgrid.
    pub(super) fn set_section_cues(&mut self, tracks: &[i64]) {
        if self.ctx.is_none() {
            return;
        }
        let (jobs, no_grid): (Vec<Option<Job>>, Vec<_>) = tracks
            .iter()
            .filter_map(|&id| {
                let row = self.row_or_library(id)?;
                let file: PathBuf = fades_library::paths::local_file(&row.path)?;
                let grid = fades_library::grid::track_map(&row, &[]);
                Some(grid.map(|grid| (id, file, grid)))
            })
            .partition(Option::is_some);
        let jobs: Vec<Job> = jobs.into_iter().flatten().collect();
        if !no_grid.is_empty() {
            self.activity.push(
                Level::Info,
                format!(
                    "{} {}",
                    tr("Section cues need a beatgrid; analyze first:"),
                    super::analysis::count(no_grid.len())
                ),
            );
        }
        if !jobs.is_empty() {
            self.activity.push(
                Level::Info,
                format!(
                    "{} {}",
                    tr("Looking for section starts:"),
                    super::analysis::count(jobs.len())
                ),
            );
            self.queue_sections(jobs, Purpose::Hotcues);
        }
    }

    /// What to keep of a track's look (its changes `all` and its map): a map alone
    /// joins the drops and breaks already kept for the track's grid.
    fn kept_with_map(
        &self,
        (track, purpose, grid): (i64, Purpose, &fades_formats::tempo::TempoMap),
        map: &crate::track_sections::FoundMap,
        all: &[fades_analysis::sections::Candidate],
    ) -> fades_library::automatic_cues::AutomaticCues {
        let stored = (purpose == Purpose::Map)
            .then(|| self.lib.as_ref().ok())
            .flatten()
            .and_then(|lib| lib.automatic_cues(track).ok().flatten())
            .filter(|s| automatic_cues::fresh(s, grid));
        let kept = stored.unwrap_or_else(|| automatic_cues::from_found(grid, all));
        crate::track_sections::with_map(kept, map)
    }

    /// Stores the cues of the tracks finished since the last call and sets
    /// their pads. Returns each changed track with its new cues, for the
    /// decks holding it.
    pub fn collect_section_cues(&mut self) -> Vec<(i64, Vec<CuePoint>)> {
        let mut changed = Vec::new();
        for found in self.section_jobs.poll() {
            // Found on a grid the track no longer has: looked for again.
            if !found.from_store
                && let Some(job) = self.section_job(found.track)
                && job.2 != found.grid
            {
                self.queue_sections(vec![job], found.purpose);
                continue;
            }
            let all = match found.sections {
                Ok(s) => s,
                Err(e) => {
                    let name = self.track_label(found.track);
                    if !matches!(found.purpose, Purpose::Hotcues) {
                        log::warn!("automatic cues of {name}: {e}");
                        continue;
                    }
                    self.activity.push(
                        Level::Error,
                        format!("{} {name}: {e}", tr("Section cues failed:")),
                    );
                    continue;
                }
            };
            if !found.from_store {
                let kept =
                    self.kept_with_map((found.track, found.purpose, &found.grid), &found.map, &all);
                self.store_automatic_cues(found.track, &kept);
            }
            let cues = match found.purpose {
                Purpose::Store => continue,
                // A map found again changes the pads filled from it.
                Purpose::Map if found.from_store || !self.fill_hotcues => continue,
                Purpose::Map | Purpose::Fill => self.fill_hotcues_of(found.track),
                Purpose::Hotcues => self.set_asked_section_cues(found.track),
            };
            if let Some(cues) = cues {
                changed.push((found.track, cues));
            }
        }
        changed
    }

    /// The section cues the user asked for on `track` (track menu,
    /// collection tool), stored: the new cues when they changed.
    fn set_asked_section_cues(&mut self, track: i64) -> Option<Vec<CuePoint>> {
        let name = self.track_label(track);
        let (existing, memory, bpm) = self.cues_for_pads(track)?;
        let starts = self.pad_starts(track, &existing, bpm);
        let Some(cues) = section_cues::plan(&existing, &starts, bpm, &memory) else {
            let why = if section_cues::has_own_hotcues(&existing, &memory) {
                tr("Section cues: kept the track's own hotcues on")
            } else {
                tr("Section cues: nothing new on")
            };
            self.activity.push(Level::Info, format!("{why} {name}"));
            return None;
        };
        let saved = self.save_section_cues(track, &cues);
        let done = saved.is_ok();
        Self::report(saved);
        if !done {
            return None;
        }
        self.remember_asked_for(track, &cues);
        self.activity
            .push(Level::Done, format!("{} {name}", tr("Section cues set on")));
        self.refresh_track(track);
        Some(cues)
    }

    /// The cues of `track`, what the filling remembers of its slots and its
    /// tempo; `None` when they cannot be read (logged).
    fn cues_for_pads(&self, track: i64) -> Option<(Vec<CuePoint>, Vec<FilledSlot>, f64)> {
        let bpm = self
            .row_or_library(track)
            .and_then(|r| r.bpm)
            .unwrap_or_default();
        let lib = self.lib.as_ref().ok()?;
        match (lib.cues(track), lib.filled_slots(track)) {
            (Ok(cues), Ok(memory)) => Some((cues, memory, bpm)),
            (Err(e), _) | (_, Err(e)) => {
                log::warn!("cannot read the cues of track {track}: {e}");
                None
            }
        }
    }

    /// The section starts the pads of `track` take: its stored section map
    /// with the user's own sections among `cues`, as a deck shows them
    /// (`track_sections::starts`), a bar of `bpm` apart.
    fn pad_starts(&self, track: i64, cues: &[CuePoint], bpm: f64) -> Vec<Section> {
        let found = self.automatic_cues(track);
        let beat_s = if bpm > 0.0 { 60.0 / bpm } else { 0.0 };
        let list = CueList::new(cues);
        track_sections::starts(Some(&list), &found, track_sections::near_s(beat_s))
    }

    /// Starts filling the empty hotcue slots of `track` with its section
    /// cues, when it has a beatgrid and a slot that could change. Returns
    /// whether it started.
    pub(crate) fn fill_section_cues(&mut self, track: i64) -> bool {
        let Some(row) = self.row_or_library(track) else {
            return false;
        };
        let grid = fades_library::grid::track_map(&row, &[]);
        let file = fades_library::paths::local_file(&row.path);
        let (Some(grid), Some(file)) = (grid, file) else {
            return false;
        };
        let Ok(lib) = &self.lib else { return false };
        let (Ok(existing), Ok(memory)) = (lib.cues(track), lib.filled_slots(track)) else {
            return false;
        };
        if !section_cues::worth_filling(&existing, &memory) {
            return false;
        }
        self.queue_sections(vec![(track, file, grid)], Purpose::Fill);
        true
    }

    /// Fills the empty hotcue slots of `track` from its section map and
    /// stores the result: the new cues when they changed.
    fn fill_hotcues_of(&mut self, track: i64) -> Option<Vec<CuePoint>> {
        let (existing, memory, bpm) = self.cues_for_pads(track)?;
        let starts = self.pad_starts(track, &existing, bpm);
        let (cues, remembered) = section_cues::fill(&existing, &starts, bpm, &memory);
        if let Some(cues) = &cues {
            let saved = self.save_section_cues(track, cues);
            if saved.is_err() {
                Self::report(saved);
                return None;
            }
        }
        if remembered != memory {
            Self::report(self.with_lib(|lib| lib.save_filled_slots(track, &remembered)));
        }
        let cues = cues?;
        let name = self.track_label(track);
        self.activity
            .push(Level::Done, format!("{} {name}", tr("Section cues set on")));
        self.refresh_track(track);
        Some(cues)
    }

    /// After section cues the user asked for: their slots are no longer
    /// taken back from the automatic filling.
    fn remember_asked_for(&mut self, track: i64, cues: &[CuePoint]) {
        let Ok(lib) = &self.lib else { return };
        let Ok(memory) = lib.filled_slots(track) else {
            return;
        };
        let remembered = section_cues::asked_for(cues);
        if remembered != memory {
            Self::report(self.with_lib(|lib| lib.save_filled_slots(track, &remembered)));
        }
    }

    /// Before the user moves a pad of `track` to another (`cues`, the
    /// track's cues as they are): a track never filled remembers its
    /// section cues now (`section_cues::before_move`), so the one moved is
    /// the user's and the filling leaves the pad it left alone.
    pub(crate) fn remember_before_pad_move(&mut self, track: i64, cues: &[CuePoint]) {
        let Ok(lib) = &self.lib else { return };
        let memory = match lib.filled_slots(track) {
            Ok(memory) => memory,
            Err(e) => {
                log::warn!("cannot read the filled slots of track {track}: {e}");
                return;
            }
        };
        if let Some(remembered) = section_cues::before_move(cues, &memory) {
            Self::report(self.with_lib(|lib| lib.save_filled_slots(track, &remembered)));
        }
    }

    /// Stores a track's cues; the beatgrid marker is kept by the library
    /// itself, so it is not written again.
    fn save_section_cues(&mut self, track: i64, cues: &[CuePoint]) -> fades_library::Result<()> {
        let cues: Vec<CuePoint> = cues.iter().filter(|c| !c.is_beatgrid()).cloned().collect();
        self.with_lib(|lib| lib.save_cues(track, &cues))
    }
}

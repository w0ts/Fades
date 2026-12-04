//! The browser's side of the library tools: section cues across the whole
//! collection (detect, reprocess, clean up) and the tracks the library
//! checker goes through. The window is drawn by the app
//! (`app/housekeeping.rs`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use crate::section_cues::{self, Job, Look, Skip};

use super::Browser;

/// A detection run over the collection: what it found so far.
#[derive(Debug, Default)]
pub(crate) struct HotcueRun {
    /// Reprocess tracks that already have hotcues.
    pub include_existing: bool,
    /// Tracks waiting for the user's go, newest file first.
    pub confirm: Option<Vec<Job>>,
    pub skipped: BTreeMap<Skip, usize>,
    pub total: usize,
    pub done: usize,
    pub written: usize,
    pub failed: usize,
    pub reasons: BTreeMap<&'static str, usize>,
    /// The changed tracks with their new cues, one line each.
    pub changed: Vec<String>,
    pub stopped: bool,
    pub status: String,
}

impl HotcueRun {
    pub fn running(&self) -> bool {
        self.total > 0 && self.done < self.total && !self.stopped
    }

    /// The run's outcome in one line: the failures and why tracks were left out.
    pub fn detail(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        parts.extend(self.reasons.iter().map(|(why, n)| format!("{n} {why}")));
        parts.extend(
            self.skipped
                .iter()
                .map(|(skip, n)| format!("skipped {n}: {}", skip.label())),
        );
        parts.join(" · ")
    }
}

#[derive(Debug, Default)]
pub(crate) struct BrowserTools {
    /// The collection's menu asked for the tools window.
    pub open_requested: bool,
    pub hotcues: HotcueRun,
}

impl Browser {
    /// The tracks a collection run would look at, newest file first, and
    /// why the others are left out.
    pub(crate) fn plan_hotcue_run(&mut self, include_existing: bool) {
        let mut jobs: Vec<(SystemTime, Job)> = Vec::new();
        let mut skips = Vec::new();
        let Ok(lib) = &self.lib else { return };
        for row in &self.rows {
            let hotcues = lib
                .cues(row.id)
                .map_or(0, |c| c.iter().filter(|c| c.hotcue.is_some()).count());
            let file = fades_library::paths::local_file(&row.path);
            let modified = file
                .as_ref()
                .and_then(|f| std::fs::metadata(f).ok())
                .map(|m| m.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            let look = Look {
                bpm: row.bpm,
                grid_anchor_s: row.grid_anchor_s,
                hotcues,
                file_exists: modified.is_some(),
            };
            if let Err(skip) = section_cues::eligible(look, include_existing) {
                skips.push(skip);
                continue;
            }
            let (Some(file), Some(grid)) = (file, fades_library::grid::track_map(row, &[])) else {
                continue;
            };
            let when = modified.unwrap_or(SystemTime::UNIX_EPOCH);
            jobs.push((when, (row.id, file, grid)));
        }
        jobs.sort_by_key(|j| std::cmp::Reverse(j.0));
        let run = &mut self.tools.hotcues;
        *run = HotcueRun {
            include_existing,
            skipped: section_cues::count_skips(skips),
            ..HotcueRun::default()
        };
        log::info!(
            "hotcues: {} candidate(s); skipped {}",
            jobs.len(),
            run.detail()
        );
        run.confirm = Some(jobs.into_iter().map(|(_, j)| j).collect());
    }

    /// Starts the run the user agreed to.
    pub(crate) fn start_hotcue_run(&mut self) {
        if self.ctx.is_none() {
            return;
        }
        let run = &mut self.tools.hotcues;
        let Some(jobs) = run.confirm.take() else {
            return;
        };
        run.total = jobs.len();
        run.status = format!("Processing {} tracks…", jobs.len());
        let force = run.include_existing;
        self.queue_sections(jobs, section_cues::Purpose::Hotcues { force });
    }

    pub(crate) fn stop_hotcue_run(&mut self) {
        self.section_jobs.stop();
        self.tools.hotcues.stopped = true;
        self.tools.hotcues.status = "Stopping…".into();
    }

    /// Counts one finished track of a collection run.
    pub(super) fn note_hotcue(
        &mut self,
        name: &str,
        outcome: Result<Option<String>, &'static str>,
    ) {
        let run = &mut self.tools.hotcues;
        if run.total == 0 {
            return;
        }
        run.done += 1;
        match outcome {
            Ok(Some(cues)) => {
                run.written += 1;
                run.changed.push(format!("{name}\n    {cues}"));
            }
            Ok(None) => {}
            Err("") => run.failed += 1,
            Err(why) => *run.reasons.entry(why).or_insert(0) += 1,
        }
        run.status = format!("[{}/{}]  {name}", run.done, run.total);
        if run.done >= run.total || (run.stopped && !self.section_jobs.busy()) {
            let prefix = if run.stopped { "Stopped" } else { "Done" };
            run.status = if run.written > 0 {
                format!("{prefix}: hotcues written for {} track(s).", run.written)
            } else {
                format!("{prefix}: no hotcues were written.")
            };
        }
    }

    /// Removes every section cue from the collection: (tracks, cues).
    pub(crate) fn cleanup_section_cues(
        &mut self,
    ) -> (usize, usize, Vec<(i64, Vec<fades_library::CuePoint>)>) {
        let ids: Vec<i64> = self.rows.iter().map(|r| r.id).collect();
        let mut changed = Vec::new();
        let mut removed = 0;
        for id in ids {
            let Some(Ok(cues)) = self.lib.as_ref().ok().map(|lib| lib.cues(id)) else {
                continue;
            };
            let Some((kept, gone)) = section_cues::without_ours(&cues) else {
                continue;
            };
            let saved = self.with_lib(|lib| lib.save_cues(id, &kept));
            if saved.is_ok() {
                removed += gone;
                self.refresh_track(id);
                changed.push((id, kept));
            }
            Self::report(saved);
        }
        (changed.len(), removed, changed)
    }

    /// Every track of the collection with a file: (id, file, label).
    pub(crate) fn collection_files(&self) -> Vec<(i64, PathBuf, String)> {
        self.rows
            .iter()
            .map(|r| {
                let file = fades_library::paths::local_file(&r.path)
                    .unwrap_or_else(|| PathBuf::from(&r.path));
                (r.id, file, self.track_label(r.id))
            })
            .collect()
    }

    /// What a history replay needs: the library and the transitions of
    /// the sessions started before `before` (a packed date) if given.
    pub(crate) fn replay_input(
        &self,
        before: Option<u32>,
    ) -> (
        crate::history_replay::Snapshot,
        Vec<crate::history_replay::Transition>,
    ) {
        let snap = crate::history_replay::Snapshot {
            rows: self.rows.clone(),
            sounds: self.sounds.clone(),
        };
        let Ok(lib) = &self.lib else {
            return (snap, Vec::new());
        };
        let sessions: Vec<Vec<fades_library::HistoryEntry>> = lib
            .history_sessions()
            .unwrap_or_default()
            .iter()
            .filter_map(|s| lib.history_entries(s.id).ok())
            .collect();
        let library: std::collections::HashSet<i64> = self.rows.iter().map(|r| r.id).collect();
        let played = crate::history_replay::transitions(&sessions, &library, before);
        (snap, played)
    }

    /// Whether a section-cue run is going.
    pub(crate) fn hotcues_busy(&self) -> bool {
        self.section_jobs.busy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_detail_names_failures_reasons_and_skips() {
        let mut run = HotcueRun {
            failed: 1,
            ..HotcueRun::default()
        };
        run.reasons.insert("no drop or break found", 3);
        run.skipped.insert(Skip::NoGrid, 2);
        assert_eq!(
            run.detail(),
            "1 failed · 3 no drop or break found · skipped 2: no beat grid"
        );
    }
}

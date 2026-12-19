use crate::toolkit::Space;
use std::path::PathBuf;

use eframe::egui;

use crate::activity::Level;
use crate::analysis_queue::Parts;
use crate::i18n::tr;
use crate::toolkit::popup::{self, Answer, Popup};

use super::Browser;
use super::analysis_scope::{self, Scope};

#[derive(Debug, Clone, PartialEq)]
pub struct AnalysedGrid {
    pub track: i64,
    pub bpm: Option<f64>,
    pub anchor_s: Option<f64>,
    /// The tempo map stored for a track whose tempo changes: the decks
    /// take it as it is.
    pub map: Option<fades_formats::tempo::TempoMap>,
    /// Found without the user asking: a playing deck is not moved by it.
    pub unasked: bool,
}

impl Browser {
    pub fn set_analysis_defaults(
        &mut self,
        range: fades_analysis::BpmRange,
        analyze_imports: bool,
    ) {
        self.analysis_range = range;
        self.analyze_imports = analyze_imports;
    }

    /// "Fill empty hotcues 1–8 with section cues": after each analysis.
    pub fn set_fill_hotcues(&mut self, on: bool) {
        self.fill_hotcues = on;
    }

    pub(super) fn analyse(&mut self, tracks: &[i64], parts: Parts) {
        let Some(ctx) = self.ctx.clone() else { return };
        let tracks = self.without_away(tracks);
        let jobs: Vec<(i64, PathBuf, Option<f64>)> = tracks
            .iter()
            .filter_map(|&id| {
                let row = self.row_or_library(id)?;
                let keeps_tempo =
                    !(parts.bpm || parts.grid) || (row.locked && !parts.replace_locked);
                let tempo = row.bpm.filter(|_| keeps_tempo);
                fades_library::paths::local_file(&row.path).map(|file| (id, file, tempo))
            })
            .collect();
        if !jobs.is_empty() {
            self.activity.push(
                Level::Info,
                format!("{} {}", tr("Analysis queued:"), count(jobs.len())),
            );
            let ids: Vec<i64> = jobs.iter().map(|&(id, ..)| id).collect();
            let noted = self.with_lib(|lib| lib.analysis_waits(&ids, &parts.to_text()));
            Self::report(noted);
            self.analysis.add(jobs, parts, &ctx);
        }
    }

    /// Once after the start: goes on with the tracks whose analysis was still
    /// to come when the app closed.
    fn resume_analysis(&mut self) {
        if self.analysis_resumed || self.ctx.is_none() {
            return;
        }
        self.analysis_resumed = true;
        match self.with_lib_value(|lib| lib.analysis_waiting()) {
            Ok(waiting) => {
                for (parts, tracks) in waiting {
                    let parts = Parts::from_text(&parts).unwrap_or_else(|| self.default_parts());
                    self.analyse(&tracks, parts);
                }
            }
            Err(e) => log::warn!("analysis: what waited cannot be read: {e}"),
        }
    }

    /// Drops the tracks that wait to be analysed, for good.
    pub(super) fn stop_analysis(&mut self) {
        self.analysis.cancel();
        let forgotten = self.with_lib(fades_library::Library::analysis_stopped);
        Self::report(forgotten);
    }

    /// The background work now, for the memory log.
    pub(crate) fn work_counters(&self) -> crate::memory::Counters {
        let (analysis_workers, analysis_queued) = self.analysis.load();
        let own = self
            .covers
            .borrow()
            .as_ref()
            .map_or(0, crate::covers::CoverCache::kept);
        let card = self.card_covers_kept();
        crate::memory::Counters {
            analysis_workers,
            analysis_queued,
            measures_queued: self.measures.waiting_count(),
            stem_jobs: self.stem_jobs().waiting(),
            covers: own + card,
            ..crate::memory::Counters::default()
        }
    }

    /// The similarity model the analysis and the measures share (tests).
    #[cfg(test)]
    pub(crate) fn sound_model(&self) -> crate::sound_model::Shared {
        std::sync::Arc::clone(&self.analysis.sound)
    }

    pub(super) fn default_parts(&self) -> Parts {
        Parts {
            range: self.analysis_range,
            ..Parts::default()
        }
    }

    pub fn store_overview(&mut self, track: i64, overview: &[u8]) {
        if overview.is_empty() || self.row(track).is_some_and(|t| t.overview == overview) {
            return;
        }
        let result = self.with_lib(|lib| lib.save_overview(track, overview));
        Self::report(result);
        self.refresh_track(track);
    }

    pub fn reanalyse_grid(&mut self, track: i64, grid: bool) {
        let parts = Parts {
            bpm: true,
            grid,
            key: false,
            gain: false,
            ..self.default_parts()
        };
        self.analyse(&[track], parts);
    }

    /// Analyses tracks whose audio was replaced again, all of it: what was
    /// measured on the old audio goes. Locked values stay.
    pub fn reanalyse_replaced(&mut self, tracks: &[i64]) {
        let parts = self.default_parts();
        self.analyse(tracks, parts);
    }

    pub fn collect_analysis(&mut self) -> Vec<AnalysedGrid> {
        self.resume_analysis();
        self.collect_measures();
        let mut grids = self.collect_beat_grids();
        self.collect_rescan();
        self.collect_deletion();
        for mut done in self.analysis.poll() {
            self.store_overview(done.track, &done.overview);
            if let Some(sound) = done.sound.take() {
                self.store_sound(done.track, sound);
            }
            self.store_measures(done.track, &done.measures);
            if let Some(found) = done.automatic.take() {
                self.store_automatic_cues(done.track, &found);
            }
            let name = self.track_label(done.track);
            let result = match done.result {
                Ok(analysis) => {
                    self.activity
                        .push(Level::Done, analysed_text(&name, &analysis));
                    let update = crate::track_store::batch_update(&analysis, &done.parts);
                    let applies =
                        update.replace_locked || !self.row(done.track).is_some_and(|t| t.locked);
                    let saved = self.with_lib(|lib| lib.save_analysis(done.track, &update));
                    let grid_set = applies && saved.is_ok() && update.grid_anchor_s.is_some();
                    let map = analysis
                        .tempo_map
                        .filter(|map| grid_set && self.store_tempo_map(done.track, map));
                    if applies && saved.is_ok() && update.bpm.is_some() {
                        grids.push(AnalysedGrid {
                            track: done.track,
                            bpm: update.bpm,
                            anchor_s: update.grid_anchor_s,
                            map,
                            unasked: false,
                        });
                    }
                    self.refresh_track(done.track);
                    self.tags_changed(&[done.track]);
                    if saved.is_ok() {
                        self.facts_changed.push(done.track);
                    }
                    if self.fill_hotcues && saved.is_ok() {
                        self.fill_section_cues(done.track);
                    }
                    if grid_set {
                        self.find_bar_one(done.track);
                    }
                    saved
                }
                Err(e) => {
                    log::warn!("analysis of track {} failed: {e}", done.track);
                    self.activity.push(
                        Level::Error,
                        format!("{} {name}: {e}", tr("Analysis failed:")),
                    );
                    Ok(())
                }
            };
            Self::report(result);
            let ended = self.with_lib(|lib| lib.analysis_ended(done.track));
            Self::report(ended);
            self.refresh_track(done.track);
        }
        grids
    }

    /// The tracks whose key or loudness may have changed since the last
    /// call (see `facts_changed`).
    pub(crate) fn take_facts_changed(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.facts_changed)
    }

    /// Stores the tempo map an analysis found for a track whose tempo
    /// changes (never over a locked grid); whether it was stored.
    fn store_tempo_map(&mut self, track: i64, map: &fades_formats::tempo::TempoMap) -> bool {
        match self.with_lib_value(|lib| lib.save_grid_map(track, map)) {
            Ok(stored) => stored,
            Err(e) => {
                Self::report(Err(e));
                false
            }
        }
    }

    pub(super) fn store_measures(&mut self, track: i64, measures: &[(&'static str, f64)]) {
        if measures.is_empty() {
            return;
        }
        let family = crate::matching::SIGNAL;
        let saved = self.with_lib(|lib| lib.save_measures(track, family, measures));
        Self::report(saved);
        self.measures.knows([track]);
        self.suggestions.matching.measures_arrived();
    }

    pub(super) fn store_sound(&mut self, track: i64, sound: Result<Vec<f32>, String>) {
        match sound {
            Ok(vector) => {
                let model = fades_separate::embed::MODEL;
                let saved = self.with_lib(|lib| {
                    lib.save_sound(track, model, &vector)?;
                    crate::matching::save_heard(lib, track, &vector)
                });
                if saved.is_ok() {
                    self.suggestions.matching.measures_arrived();
                    self.sounds.insert(track, vector);
                }
                Self::report(saved);
            }
            Err(e) => {
                log::warn!("the similarity model cannot run: {e}");
                self.activity.push(
                    Level::Error,
                    format!("{} {e}", tr("The similarity model cannot run:")),
                );
            }
        }
    }

    pub(super) fn track_label(&self, id: i64) -> String {
        let Some(row) = self.row(id) else {
            return format!("#{id}");
        };
        match (row.artist.is_empty(), row.title.is_empty()) {
            (_, true) => std::path::Path::new(fades_library::drives::file_part(&row.path))
                .file_name()
                .map_or_else(|| row.path.clone(), |n| n.to_string_lossy().into_owned()),
            (true, false) => row.title.clone(),
            (false, false) => format!("{} - {}", row.artist, row.title),
        }
    }

    pub(super) fn analysis_options_dialog(&mut self, ctx: &egui::Context) {
        let Some((tracks, mut parts, mut scope)) = self.analysis_dialog.take() else {
            return;
        };
        let warning = if parts.parallel {
            tr("This uses a lot of CPU: avoid it while playing live.")
        } else {
            ""
        };
        let states = self.analysis_states(&tracks);
        let counts = analysis_scope::counts(&states.iter().map(|&(_, s)| s).collect::<Vec<_>>());
        let answer = Popup::new("analysis-options", "Analysis Options")
            .cancel("Cancel")
            .primary("Analyse")
            .error(warning)
            .show(ctx, |ui| {
                popup::lead(ui, &format!("{} {}", tracks.len(), tr("track(s)")));
                ui.add_space(Space::S);
                for (choice, label) in [
                    (
                        Scope::Outdated,
                        "Skip tracks already analysed and up to date",
                    ),
                    (Scope::Missing, "Only tracks never analysed"),
                    (Scope::All, "All of them again (force)"),
                ] {
                    let text = format!("{} ({})", tr(label), counts.of(choice));
                    ui.radio_value(&mut scope, choice, text);
                }
                ui.add_space(Space::S);
                crate::widgets::check(ui, &mut parts.grid, "Set Beatgrid");
                crate::widgets::check(ui, &mut parts.bpm, "BPM");
                crate::widgets::check(ui, &mut parts.key, "Key");
                crate::widgets::check(ui, &mut parts.gain, "Gain");
                crate::widgets::check(ui, &mut parts.replace_locked, "Replace Locked Values");
                crate::widgets::check(ui, &mut parts.parallel, "Parallel Processing");
            })
            .answer;
        match answer {
            Some(Answer::Primary) => {
                let chosen =
                    analysis_scope::select(&states, scope, fades_library::ANALYSIS_VERSION);
                self.analyse(&chosen, parts);
            }
            Some(Answer::Cancel) => {}
            Some(Answer::Extra(_)) | None => self.analysis_dialog = Some((tracks, parts, scope)),
        }
    }

    pub(super) fn analyse_imported(&mut self, ids: &[i64]) {
        if !self.analyze_imports {
            return;
        }
        let fresh: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| self.row_or_library(*id).is_some_and(|t| !t.analyzed))
            .collect();
        let parts = self.default_parts();
        self.analyse(&fresh, parts);
    }
}

pub(super) fn count(n: usize) -> String {
    if n == 1 {
        tr("1 track").to_owned()
    } else {
        format!("{n} {}", tr("tracks"))
    }
}

fn analysed_text(name: &str, analysis: &fades_analysis::Analysis) -> String {
    let mut found = Vec::new();
    if let Some(g) = analysis.beatgrid {
        found.push(format!("{:.2} BPM", g.bpm));
    }
    if let Some(k) = analysis.key
        && let Some(key) = fades_formats::nml::MusicalKey::from_value(k.nml_value())
    {
        found.push(key.open_key());
    }
    if found.is_empty() {
        format!("{} {name}", tr("Analysed:"))
    } else {
        format!("{} {name} ({})", tr("Analysed:"), found.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_analysis_reads_with_its_tempo() {
        let analysis = fades_analysis::Analysis {
            beatgrid: Some(fades_analysis::Beatgrid {
                bpm: 128.0,
                anchor_s: 0.1,
            }),
            tempo_map: None,
            key: None,
            loudness: None,
        };
        assert_eq!(
            analysed_text("A - B", &analysis),
            "Analysed: A - B (128.00 BPM)"
        );
        let none = fades_analysis::Analysis {
            beatgrid: None,
            ..analysis
        };
        assert_eq!(analysed_text("A - B", &none), "Analysed: A - B");
        assert_eq!(count(1), "1 track");
        assert_eq!(count(3), "3 tracks");
    }
}

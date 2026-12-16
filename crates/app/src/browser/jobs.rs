//! The browser's background jobs in one list ([`Browser::background_jobs`]):
//! the status row draws a bar for each whatever page is open, a touch
//! screen shows them as one line of its column that opens a popup, and the
//! other layouts with no status row show them over the foot of the screen. A
//! bar's Stop reaches its queue ([`Browser::stop_job`]); a click on a bar
//! opens the Activity window.

use eframe::egui::{self, Ui};

use super::Browser;
use crate::activity::Level;
use crate::background_jobs::{Job, JobKind};
use crate::i18n::tr;
use crate::toolkit::job_bar::{self, Clicked};
use crate::toolkit::popup::{self, Answer, Popup, Size};

impl Browser {
    /// Every background job running now, in the order the bars show.
    pub fn background_jobs(&self) -> Vec<Job> {
        let name = |id: i64| self.track_label(id);
        [
            self.stems_job(),
            self.beat_model_job(),
            self.analysis.job(&name),
            self.beat_grids.job(&name),
            self.harder_waiting_job(),
            self.section_jobs.job(&name),
            self.rescan.job(),
            self.measures.job(&name),
            self.deletion_job(),
            self.tag_writer.job(),
            self.import_job(),
            self.lookups_job(),
            self.dupes_job(),
            self.drive_analysis_job(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Stops the job of `kind`: what waits is dropped, the track being
    /// worked on finishes. A job that cannot stop is left as it is.
    pub fn stop_job(&mut self, kind: JobKind) {
        match kind {
            JobKind::Analysis => {
                self.analysis.cancel();
                self.activity.push(Level::Info, tr("Analysis cancelled"));
            }
            JobKind::BeatGrids => {
                self.beat_grids.cancel();
                self.activity.push(Level::Info, tr("Beat grids stopped"));
            }
            JobKind::HarderWaiting => {
                self.harder_waiting.clear();
                self.activity
                    .push(Level::Info, tr("Analyse harder stopped"));
            }
            JobKind::Sections => {
                self.section_jobs.cancel();
                self.activity
                    .push(Level::Info, tr("Section detection stopped"));
            }
            JobKind::Measures => self.measures.cancel(),
            JobKind::Rescan => {
                self.rescan.cancel();
                self.activity.push(Level::Info, tr("Rescan cancelled"));
            }
            JobKind::Stems => self.stem_jobs.cancel(),
            JobKind::BeatModel => self.stop_beat_model(),
            JobKind::TagLookups => self.stop_lookup(),
            JobKind::Duplicates => self.stop_dupes(),
            JobKind::DriveAnalysis => self.scan.guests.in_next.analysing.cancel(),
            JobKind::Deletion
            | JobKind::TagWrites
            | JobKind::FolderImport
            | JobKind::DeckAnalysis => {}
        }
    }

    /// The bars of the background jobs and of `extra` (the decks'
    /// analysis), in the status row.
    pub fn progress(&mut self, ui: &mut Ui, extra: &[Job]) {
        let mut jobs = self.background_jobs();
        jobs.extend_from_slice(extra);
        let clicked = job_bar::job_bars(ui, &jobs);
        self.follow_bar_click(clicked);
        self.activity.window(ui.ctx());
    }

    /// The bars over the foot of the screen, for the layouts with no
    /// status row (the compact hub).
    pub(crate) fn jobs_overlay(&mut self, ctx: &egui::Context) {
        let jobs = self.background_jobs();
        let clicked = job_bar::overlay(ctx, &jobs);
        self.follow_bar_click(clicked);
        self.activity.window(ctx);
    }

    /// The jobs and `extra` (the decks' analysis) as one line of a touch
    /// screen's column, `width` wide; a tap opens their popup.
    pub(crate) fn jobs_column(&mut self, ui: &mut Ui, extra: &[Job], width: f32) {
        let mut jobs = self.background_jobs();
        jobs.extend_from_slice(extra);
        if job_bar::column(ui, &jobs, width) {
            self.jobs_open = !self.jobs_open;
        }
    }

    /// The running tasks in a popup, while it is open: each with its Stop
    /// button. It stays when the last one ends, until it is closed.
    pub(crate) fn jobs_popup(&mut self, ctx: &egui::Context, extra: &[Job]) {
        self.activity.window(ctx);
        if !self.jobs_open {
            return;
        }
        let mut jobs = self.background_jobs();
        jobs.extend_from_slice(extra);
        let shown = Popup::new("running tasks", "Tasks")
            .size(Size::Medium)
            .extra("Activity")
            .cancel("Close")
            .show(ctx, |ui| {
                if jobs.is_empty() {
                    popup::hint(ui, "Nothing is running.");
                }
                job_bar::job_list(ui, &jobs)
            });
        let clicked = shown.inner.flatten();
        let history = clicked == Some(Clicked::Bar) || shown.answer == Some(Answer::Extra(0));
        if history {
            self.activity.open = true;
        }
        if history || shown.answer.is_some() {
            self.jobs_open = false;
        }
        if let Some(Clicked::Stop(kind)) = clicked {
            self.stop_job(kind);
        }
    }

    fn follow_bar_click(&mut self, clicked: Option<Clicked>) {
        match clicked {
            Some(Clicked::Stop(kind)) => self.stop_job(kind),
            Some(Clicked::Bar) => self.activity.open = !self.activity.open,
            None => {}
        }
    }

    /// The separation running (or the separation model's download), or
    /// the separations waiting for their turn (while the app sleeps).
    fn stems_job(&self) -> Option<Job> {
        let Some(progress) = self.stem_jobs.progress() else {
            let waiting = self.stem_jobs.waiting();
            return (waiting > 0).then(|| {
                Job::new(JobKind::Stems, "Generating stems")
                    .on(Some(format!(
                        "{} {}",
                        tr("waiting:"),
                        super::analysis::count(waiting)
                    )))
                    .stoppable()
            });
        };
        Some(
            Job::new(JobKind::Stems, &progress.label)
                .shared(progress.done)
                .since(progress.started)
                .on(progress.track.map(|t| self.track_label(t)))
                .stoppable(),
        )
    }

    /// "Analyse harder" tracks waiting for their stems.
    fn harder_waiting_job(&self) -> Option<Job> {
        let waiting = self.harder_waiting.len();
        (waiting > 0).then(|| {
            Job::new(JobKind::HarderWaiting, "Analysing harder")
                .on(Some(format!(
                    "{} {}",
                    tr("waiting for stems:"),
                    super::analysis::count(waiting)
                )))
                .stoppable()
        })
    }

    /// The Tagging page's lookup running.
    fn lookups_job(&self) -> Option<Job> {
        let job = self.retag.job.as_ref()?;
        let (done, total, what) = &job.progress;
        Some(
            Job::new(JobKind::TagLookups, "Looking up tags")
                .counted(*done, *total)
                .since(job.started)
                .on((!what.is_empty()).then(|| what.clone()))
                .stoppable(),
        )
    }
}

#[cfg(test)]
impl Browser {
    /// A full rescan of `tracks`, as the track menu starts it.
    pub(crate) fn rescan_tracks(&mut self, tracks: &[i64]) {
        self.rescan(tracks, false);
    }

    /// The section detection on `tracks`, as the track menu starts it.
    pub(crate) fn look_for_sections(&mut self, tracks: &[i64]) {
        self.set_section_cues(tracks);
    }

    /// Measures `tracks` before anything else waiting.
    pub(crate) fn measure_first(&mut self, tracks: &[i64]) {
        let Some(ctx) = self.ctx.clone() else { return };
        let needs = crate::measure_queue::Needs {
            measures: true,
            sound: false,
        };
        for &id in tracks {
            let file = self
                .row_or_library(id)
                .and_then(|r| fades_library::paths::local_file(&r.path));
            if let Some(file) = file {
                self.measures.first((id, file, None, needs), &ctx);
            }
        }
    }

    /// Hands an analysis result to the next frame, as a worker does.
    pub(crate) fn deliver_analysis(&self, done: crate::analysis_queue::Done) {
        self.analysis.deliver(done);
    }

    /// Hands a rescan's outcome to the next frame, as a reader does.
    pub(crate) fn deliver_rescan(&mut self, track: i64, outcome: crate::rescan_queue::Outcome) {
        self.rescan.deliver((track, outcome));
    }
}

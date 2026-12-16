//! The background jobs as the status row lists them: one [`Job`] per queue
//! that has work (the analysis, the beat grids, the section detection, the
//! measures, the rescan, the stems…), each with how far it is, the track it
//! is on and how long it has left. While sound plays the paced queues
//! (`crate::background_pace`) take one track at a time, so their pace says
//! nothing about the time left: they read "paced" instead of an estimate.
//! The rules here are pure; the queues fill the jobs, `toolkit::job_bar`
//! draws them.

use std::time::{Duration, Instant};

use crate::i18n::tr;

/// Which queue a job is, for its Stop button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobKind {
    Analysis,
    BeatGrids,
    /// "Analyse harder" tracks waiting for their stems.
    HarderWaiting,
    Sections,
    Measures,
    Rescan,
    Deletion,
    Stems,
    TagWrites,
    FolderImport,
    BeatModel,
    TagLookups,
    Duplicates,
    /// A deck analysing the track it loaded.
    DeckAnalysis,
    /// A guest drive analysed for Next ("Analyse").
    DriveAnalysis,
}

/// One running background job.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub kind: JobKind,
    /// Its name, translated.
    pub label: String,
    /// Tracks (or files) done.
    pub done: usize,
    /// Of how many; `None` when the end is not known.
    pub total: Option<usize>,
    /// How far a job measured as a share is (a download, a separation),
    /// `0..=1`.
    pub share: Option<f32>,
    /// What it works on now (a track's name).
    pub current: Option<String>,
    pub started: Instant,
    /// Sound plays: it takes one track at a time with the other paced work.
    pub paced: bool,
    /// It can be stopped from its bar.
    pub stoppable: bool,
}

impl Job {
    /// A job `kind` named `label` (translated here), started now, with no
    /// measure yet.
    #[must_use]
    pub fn new(kind: JobKind, label: &str) -> Self {
        Self {
            kind,
            label: tr(label).to_owned(),
            done: 0,
            total: None,
            share: None,
            current: None,
            started: Instant::now(),
            paced: false,
            stoppable: false,
        }
    }

    /// `done` of `total`.
    #[must_use]
    pub fn counted(self, done: usize, total: usize) -> Self {
        Self {
            done,
            total: Some(total),
            ..self
        }
    }

    /// `done` so far, the end not known.
    #[must_use]
    pub fn so_far(self, done: usize) -> Self {
        Self { done, ..self }
    }

    /// How far, as a share.
    #[must_use]
    pub fn shared(self, share: f32) -> Self {
        Self {
            share: Some(share.clamp(0.0, 1.0)),
            ..self
        }
    }

    #[must_use]
    pub fn since(self, started: Instant) -> Self {
        Self { started, ..self }
    }

    #[must_use]
    pub fn on(self, current: Option<String>) -> Self {
        Self { current, ..self }
    }

    #[must_use]
    pub fn paced(self, paced: bool) -> Self {
        Self { paced, ..self }
    }

    #[must_use]
    pub fn stoppable(self) -> Self {
        Self {
            stoppable: true,
            ..self
        }
    }

    /// How far it is, `0..=1`; `None` while that is not known.
    pub fn fraction(&self) -> Option<f32> {
        match (self.share, self.total) {
            (Some(share), _) => Some(share),
            (None, Some(total)) => Some(if total == 0 {
                0.0
            } else {
                (self.done as f64 / total as f64).min(1.0) as f32
            }),
            (None, None) => None,
        }
    }

    /// How long it has left at `now`, when that can be told: not while
    /// paced, nor before anything is done.
    pub fn left(&self, now: Instant) -> Option<Duration> {
        if self.paced {
            return None;
        }
        let elapsed = now.saturating_duration_since(self.started);
        match (self.share, self.total) {
            (Some(share), _) => eta(per_mille(share), 1000, elapsed),
            (None, Some(total)) => eta(self.done, total, elapsed),
            (None, None) => None,
        }
    }

    /// The bar's text at `now`: "Analysing 3/10 · 2 min left · A - B".
    pub fn text(&self, now: Instant) -> String {
        let mut parts = vec![self.measure()];
        if self.paced {
            parts.push(tr("paced").to_owned());
        } else if let Some(left) = self.left(now) {
            parts.push(left_text(left));
        }
        parts.extend(self.current.clone());
        parts.join(" · ")
    }

    /// The name with how far it is: "Analysing 3/10", "Downloading 45%",
    /// "Importing music folders 120".
    fn measure(&self) -> String {
        match (self.share, self.total) {
            (Some(share), _) => format!("{} {:.0}%", self.label, 100.0 * share),
            (None, Some(total)) => format!("{} {}/{total}", self.label, self.done),
            (None, None) if self.done > 0 => format!("{} {}", self.label, self.done),
            (None, None) => self.label.clone(),
        }
    }
}

fn per_mille(share: f32) -> usize {
    (share.clamp(0.0, 1.0) * 1000.0).round() as usize
}

/// How long the rest takes at the pace so far: `elapsed` for `done` of
/// `total`. `None` before anything is done, and once all of it is.
pub fn eta(done: usize, total: usize, elapsed: Duration) -> Option<Duration> {
    if done == 0 || done >= total {
        return None;
    }
    let left = (total - done) as f64;
    Some(elapsed.mul_f64(left / done as f64))
}

/// "less than a minute left", "about 3 min left", "about 1 h 5 min left".
pub fn left_text(left: Duration) -> String {
    let minutes = (left.as_secs() + 30) / 60;
    match minutes {
        0 => tr("less than a minute left").to_owned(),
        1..60 => format!("{} {minutes} {}", tr("about"), tr("min left")),
        _ => format!(
            "{} {} h {} {}",
            tr("about"),
            minutes / 60,
            minutes % 60,
            tr("min left")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn the_rest_takes_as_long_as_what_was_done_took_per_track() {
        assert_eq!(eta(1, 4, 10 * S), Some(30 * S));
        assert_eq!(eta(3, 4, 30 * S), Some(10 * S));
        assert_eq!(eta(0, 4, 10 * S), None, "nothing done yet: no pace");
        assert_eq!(eta(4, 4, 10 * S), None, "all done");
        assert_eq!(eta(5, 4, 10 * S), None, "more done than asked");
    }

    #[test]
    fn the_time_left_reads_in_minutes_and_hours() {
        assert_eq!(left_text(20 * S), "less than a minute left");
        assert_eq!(left_text(150 * S), "about 3 min left");
        assert_eq!(left_text(3900 * S), "about 1 h 5 min left");
    }

    #[test]
    fn a_counted_job_tells_how_far_and_how_long_unless_paced() {
        let start = Instant::now();
        let job = Job::new(JobKind::Analysis, "Analysing")
            .counted(1, 4)
            .since(start)
            .on(Some("A - B".into()));
        assert_eq!(job.fraction(), Some(0.25));
        assert_eq!(
            job.text(start + 60 * S),
            "Analysing 1/4 · about 3 min left · A - B"
        );
        let paced = job.paced(true);
        assert_eq!(paced.left(start + 60 * S), None);
        assert_eq!(paced.text(start + 60 * S), "Analysing 1/4 · paced · A - B");
    }

    #[test]
    fn a_share_or_an_open_count_reads_as_it_is() {
        let start = Instant::now();
        let download = Job::new(JobKind::BeatModel, "Downloading").shared(0.5);
        let download = download.since(start);
        assert_eq!(download.fraction(), Some(0.5));
        assert_eq!(download.left(start + 10 * S), Some(10 * S));
        assert_eq!(
            download.text(start + 10 * S),
            "Downloading 50% · less than a minute left"
        );
        let import = Job::new(JobKind::FolderImport, "Importing").since(start);
        assert_eq!(import.fraction(), None, "no end known");
        assert_eq!(import.text(start), "Importing");
        assert_eq!(import.so_far(120).text(start + S), "Importing 120");
        let empty = Job::new(JobKind::Rescan, "Scanning").counted(0, 0);
        assert_eq!(empty.fraction(), Some(0.0));
    }
}

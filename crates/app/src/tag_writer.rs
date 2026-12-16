use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use fades_formats::nml::KeyNotation;
use fades_library::TrackRow;

struct Job {
    path: PathBuf,
    track: TrackRow,
    notation: KeyNotation,
}

/// A file whose tags could not be written: its path and the full message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub path: String,
    pub message: String,
}

pub type Done = (i64, Result<(), Failure>);

/// What to tell the user once a batch of writes is over: nothing when all
/// went through, the message itself for one file, and one line for many
/// (their count and the first file) instead of one pop-up per file.
pub fn summary(failed: &[Failure]) -> Option<String> {
    match failed {
        [] => None,
        [one] => Some(one.message.clone()),
        [first, ..] => Some(format!(
            "{} {} {}",
            failed.len(),
            crate::i18n::tr(
                "files could not be tagged: they are not taggable, missing or write protected. The first:"
            ),
            first.path
        )),
    }
}

pub struct TagWriter {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    pending: usize,
    /// The files written in the batch running, and when it began.
    written: usize,
    started: std::time::Instant,
    /// The failures of the batch running, told in one message at its end.
    failed: Vec<Failure>,
    pub after_changes: bool,
    pub notation: KeyNotation,
}

impl Default for TagWriter {
    fn default() -> Self {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (report, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("tag-writer".into())
            .spawn(move || {
                for job in inbox {
                    let result = fades_library::tags::write(&job.path, &job.track, job.notation)
                        .map_err(|e| Failure {
                            message: e.to_string(),
                            path: e.path,
                        });
                    if report.send((job.track.id, result)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn the tag writer");
        Self {
            jobs,
            done,
            pending: 0,
            written: 0,
            started: std::time::Instant::now(),
            failed: Vec::new(),
            after_changes: false,
            notation: KeyNotation::OpenKey,
        }
    }
}

impl std::fmt::Debug for TagWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TagWriter")
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

impl TagWriter {
    pub fn schedule(&mut self, track: &TrackRow) {
        let path = PathBuf::from(fades_library::drives::file_part(&track.path));
        let job = Job {
            path,
            track: track.clone(),
            notation: self.notation,
        };
        if self.pending == 0 {
            self.written = 0;
            self.started = std::time::Instant::now();
        }
        if self.jobs.send(job).is_ok() {
            self.pending += 1;
        }
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.done.try_iter().collect();
        self.pending = self.pending.saturating_sub(done.len());
        self.written += done.len();
        done
    }

    /// The batch as the status row shows it; `None` once written.
    pub fn job(&self) -> Option<crate::background_jobs::Job> {
        use crate::background_jobs::{Job, JobKind};
        self.busy().then(|| {
            Job::new(JobKind::TagWrites, "Writing tags")
                .counted(self.written, self.written + self.pending)
                .since(self.started)
        })
    }

    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    /// Keeps a failure for the batch's one message.
    pub fn failed(&mut self, failure: Failure) {
        self.failed.push(failure);
    }

    /// The batch's one message, once no write is left (see [`summary`]).
    pub fn report(&mut self) -> Option<String> {
        if self.busy() {
            return None;
        }
        summary(&std::mem::take(&mut self.failed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_reports_the_failure() {
        let mut w = TagWriter::default();
        let track = TrackRow {
            id: 7,
            path: "/nonexistent/x.mp3".into(),
            ..TrackRow::default()
        };
        w.schedule(&track);
        assert!(w.busy());
        let mut done = Vec::new();
        for _ in 0..200 {
            done.extend(w.poll());
            if !done.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(done.as_slice(), [(7, Err(_))]), "{done:?}");
        assert!(!w.busy());
    }

    fn failure(path: &str) -> Failure {
        Failure {
            path: path.into(),
            message: format!("Could not write the tags of {path}"),
        }
    }

    #[test]
    fn a_batch_of_failures_is_told_once_with_its_count_and_first_file() {
        assert_eq!(summary(&[]), None);
        assert_eq!(
            summary(&[failure("/a.mp3")]).as_deref(),
            Some("Could not write the tags of /a.mp3"),
            "one file: its own message"
        );
        let many = summary(&[failure("/a.mp3"), failure("/b.mp3"), failure("/c.mp3")]).unwrap();
        assert!(many.starts_with("3 files could not be tagged"), "{many}");
        assert!(
            many.ends_with("/a.mp3") && !many.contains("/b.mp3"),
            "{many}"
        );
    }

    #[test]
    fn the_message_waits_for_the_batch_to_end_and_is_given_once() {
        let mut w = TagWriter::default();
        w.failed(failure("/a.mp3"));
        w.failed(failure("/b.mp3"));
        w.pending = 1;
        assert_eq!(w.report(), None, "a write is still running");
        w.pending = 0;
        assert!(w.report().unwrap().starts_with("2 files"));
        assert_eq!(w.report(), None, "told once");
    }
}

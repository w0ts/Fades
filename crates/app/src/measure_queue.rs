//! Measures tracks for matching in the background, one track at a time on
//! one thread: the tracks the decks load first, then the rest of the
//! collection. A track is measured once.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A track, its file, and the tempo its bars are counted at.
pub type Job = (i64, PathBuf, Option<f64>);

/// A track's measures, or why there are none.
#[derive(Debug)]
pub struct Measured {
    pub track: i64,
    pub result: Result<Vec<(&'static str, f64)>, String>,
    /// Decoding and measuring together.
    pub took: Duration,
}

/// What the worker shares with the queue.
#[derive(Debug, Default)]
struct Shared {
    jobs: VecDeque<Job>,
    running: bool,
}

#[derive(Debug)]
pub struct MeasureQueue {
    shared: Arc<Mutex<Shared>>,
    done_tx: Sender<Measured>,
    done: Receiver<Measured>,
    /// Tracks measured, being measured or waiting, so none is asked twice.
    known: HashSet<i64>,
    /// Whether the tracks the library has measures of are known.
    pub library_read: bool,
}

impl Default for MeasureQueue {
    fn default() -> Self {
        let (done_tx, done) = mpsc::channel();
        Self {
            shared: Arc::default(),
            done_tx,
            done,
            known: HashSet::new(),
            library_read: false,
        }
    }
}

/// Where `job`'s track goes in `jobs`: the front when it is `first`, else
/// the back; a track already waiting moves to the front when `first`.
fn place(jobs: &mut VecDeque<Job>, job: Job, first: bool) {
    if let Some(at) = jobs.iter().position(|j| j.0 == job.0) {
        if first && let Some(waiting) = jobs.remove(at) {
            jobs.push_front(waiting);
        }
        return;
    }
    if first {
        jobs.push_front(job);
    } else {
        jobs.push_back(job);
    }
}

impl MeasureQueue {
    /// Counts `tracks` as measured already.
    pub fn knows(&mut self, tracks: impl IntoIterator<Item = i64>) {
        self.known.extend(tracks);
    }

    pub fn is_known(&self, track: i64) -> bool {
        self.known.contains(&track)
    }

    /// Measures `job` before anything else waiting (a deck loads it).
    pub fn first(&mut self, job: Job, wake: &eframe::egui::Context) {
        let waiting = self.known.contains(&job.0);
        if waiting && !self.waiting(job.0) {
            return;
        }
        self.known.insert(job.0);
        self.push(vec![job], true, wake);
    }

    /// Measures `jobs` after everything else, skipping the known ones.
    pub fn later(&mut self, jobs: Vec<Job>, wake: &eframe::egui::Context) {
        let fresh: Vec<Job> = jobs
            .into_iter()
            .filter(|j| self.known.insert(j.0))
            .collect();
        if !fresh.is_empty() {
            self.push(fresh, false, wake);
        }
    }

    /// How many tracks wait.
    #[cfg(test)]
    fn waiting_count(&self) -> usize {
        self.shared.lock().map_or(0, |s| s.jobs.len())
    }

    fn waiting(&self, track: i64) -> bool {
        self.shared
            .lock()
            .is_ok_and(|s| s.jobs.iter().any(|j| j.0 == track))
    }

    fn push(&mut self, jobs: Vec<Job>, first: bool, wake: &eframe::egui::Context) {
        let start = match self.shared.lock() {
            Ok(mut shared) => {
                for job in jobs {
                    place(&mut shared.jobs, job, first);
                }
                !std::mem::replace(&mut shared.running, true)
            }
            Err(_) => false,
        };
        if start {
            self.spawn(wake.clone());
        }
    }

    fn spawn(&self, wake: eframe::egui::Context) {
        let (shared, done) = (Arc::clone(&self.shared), self.done_tx.clone());
        let spawned = std::thread::Builder::new()
            .name("measures".into())
            .spawn(move || {
                loop {
                    let job = shared.lock().ok().and_then(|mut s| {
                        let job = s.jobs.pop_front();
                        s.running = job.is_some();
                        job
                    });
                    let Some((track, path, tempo)) = job else {
                        break;
                    };
                    let started = Instant::now();
                    let result = crate::support::crash::job(|| {
                        fades_decode::decode_file(&path)
                            .map(|t| fades_analysis::measures::measure_track(&t, tempo))
                            .map_err(|e| e.to_string())
                    });
                    let took = started.elapsed();
                    if done
                        .send(Measured {
                            track,
                            result,
                            took,
                        })
                        .is_err()
                    {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("measures: cannot start the worker: {e}");
            if let Ok(mut s) = self.shared.lock() {
                s.running = false;
            }
        }
    }

    pub fn poll(&mut self) -> Vec<Measured> {
        self.done.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: i64) -> Job {
        (id, PathBuf::from(format!("/m/{id}.mp3")), None)
    }

    #[test]
    fn a_deck_load_goes_first_and_a_waiting_track_moves_up() {
        let mut jobs = VecDeque::new();
        for id in [1, 2, 3] {
            place(&mut jobs, job(id), false);
        }
        place(&mut jobs, job(9), true);
        place(&mut jobs, job(3), true);
        let order: Vec<i64> = jobs.iter().map(|j| j.0).collect();
        assert_eq!(order, [3, 9, 1, 2]);
        place(&mut jobs, job(1), false);
        assert_eq!(jobs.len(), 4, "never twice");
    }

    #[test]
    fn known_tracks_are_not_asked_again() {
        let mut q = MeasureQueue::default();
        q.knows([1, 2]);
        let ctx = eframe::egui::Context::default();
        q.later(vec![job(1), job(2)], &ctx);
        assert_eq!(q.waiting_count(), 0);
        q.first(job(2), &ctx);
        assert_eq!(q.waiting_count(), 0, "measured already");
    }
}

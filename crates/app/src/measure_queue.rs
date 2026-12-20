//! Measures tracks for matching in the background, one track at a time on
//! one thread: the tracks the decks load first, then the rest of the
//! collection. A track is measured once; a track analysed before the
//! similarity model was there gets its sound vector here too.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::background_jobs::{Job as BackgroundJob, JobKind};

/// A track, its file, the tempo its bars are counted at, and what it lacks.
pub type Job = (i64, PathBuf, Option<f64>, Needs);

/// What a track lacks for matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    pub measures: bool,
    /// Its sound vector, from the similarity model.
    pub sound: bool,
}

impl Needs {
    fn any(self) -> bool {
        self.measures || self.sound
    }
}

/// A track's measures, or why there are none.
#[derive(Debug)]
pub struct Measured {
    pub track: i64,
    /// Empty when the track had its measures.
    pub result: Result<Vec<(&'static str, f64)>, String>,
    /// The sound vector, when the track lacked one and the model is there.
    pub sound: Option<Result<Vec<f32>, String>>,
    /// Decoding and measuring together.
    pub took: Duration,
}

/// What the worker shares with the queue.
#[derive(Debug, Default)]
struct Shared {
    jobs: VecDeque<Job>,
    running: bool,
    /// The track the worker took last.
    current: Option<i64>,
}

#[derive(Debug)]
pub struct MeasureQueue {
    shared: Arc<Mutex<Shared>>,
    done_tx: Sender<Measured>,
    done: Receiver<Measured>,
    /// Tracks that have their measures.
    known: HashSet<i64>,
    /// Tracks asked for, waiting or done, so none is asked twice.
    asked: HashSet<i64>,
    /// Whether the tracks the library has measures of are known.
    pub library_read: bool,
    /// The tracks were asked for with the similarity model there, and when
    /// it was last looked for while it was not.
    pub with_sound: bool,
    pub model_looked: Option<Instant>,
    /// The similarity model, shared with the analysis.
    pub sound: crate::sound_model::Shared,
    /// The worker waits here, before its next track, while the app sleeps.
    pub(crate) hold: crate::idle_sleep::Hold,
    /// One track at a time while sound plays (shared with the other queues).
    pub(crate) pace: crate::background_pace::Pace,
    /// The tracks of this run (since the queue was idle), and those done.
    total: usize,
    finished: usize,
    started: Instant,
}

impl Default for MeasureQueue {
    fn default() -> Self {
        let (done_tx, done) = mpsc::channel();
        Self {
            shared: Arc::default(),
            done_tx,
            done,
            known: HashSet::new(),
            asked: HashSet::new(),
            library_read: false,
            with_sound: false,
            model_looked: None,
            sound: Arc::default(),
            hold: crate::idle_sleep::Hold::default(),
            pace: crate::background_pace::Pace::default(),
            total: 0,
            finished: 0,
            started: Instant::now(),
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

    /// Those of `tracks` neither known as measured nor asked for.
    pub fn not_seen(&self, tracks: impl IntoIterator<Item = i64>) -> Vec<i64> {
        let seen = |id: &i64| self.known.contains(id) || self.asked.contains(id);
        tracks.into_iter().filter(|id| !seen(id)).collect()
    }

    /// `job` without the measures its track has; `None` when it lacks nothing.
    fn still_needed(&self, mut job: Job) -> Option<Job> {
        job.3.measures &= !self.known.contains(&job.0);
        job.3.any().then_some(job)
    }

    /// Measures `job` before anything else waiting (a deck loads it).
    pub fn first(&mut self, job: Job, wake: &eframe::egui::Context) {
        if crate::memory::flags().no_measures {
            return;
        }
        let Some(job) = self.still_needed(job) else {
            return;
        };
        if self.asked.contains(&job.0) && !self.waiting(job.0) {
            return;
        }
        self.asked.insert(job.0);
        self.push(vec![job], true, wake);
    }

    /// Measures `jobs` after everything else, skipping the tracks that lack
    /// nothing or were asked for already.
    pub fn later(&mut self, jobs: Vec<Job>, wake: &eframe::egui::Context) {
        if crate::memory::flags().no_measures {
            return;
        }
        let needed: Vec<Job> = jobs
            .into_iter()
            .filter_map(|j| self.still_needed(j))
            .collect();
        let fresh: Vec<Job> = needed
            .into_iter()
            .filter(|j| self.asked.insert(j.0))
            .collect();
        if !fresh.is_empty() {
            self.push(fresh, false, wake);
        }
    }

    /// Takes in which tracks have their sound vector (`has`): one that came
    /// from another device while its track waited is not worked out again.
    pub fn vectors_here(&mut self, has: impl Fn(i64) -> bool) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        let before = shared.jobs.len();
        shared.jobs.retain_mut(|job| {
            job.3.sound &= !has(job.0);
            job.3.any()
        });
        self.total = self.total.saturating_sub(before - shared.jobs.len());
    }

    /// The similarity model came while the app ran: the tracks waiting
    /// were asked for without it, and every track may be asked for again.
    pub fn ask_again(&mut self) {
        if let Ok(mut shared) = self.shared.lock() {
            self.total = self.total.saturating_sub(shared.jobs.len());
            shared.jobs.clear();
        }
        self.asked.clear();
    }

    /// How many tracks wait.
    pub fn waiting_count(&self) -> usize {
        self.shared.lock().map_or(0, |s| s.jobs.len())
    }

    fn waiting(&self, track: i64) -> bool {
        self.shared
            .lock()
            .is_ok_and(|s| s.jobs.iter().any(|j| j.0 == track))
    }

    fn push(&mut self, jobs: Vec<Job>, first: bool, wake: &eframe::egui::Context) {
        if self.counts().is_none() {
            self.total = 0;
            self.finished = 0;
            self.started = Instant::now();
        }
        let start = match self.shared.lock() {
            Ok(mut shared) => {
                let before = shared.jobs.len();
                if !shared.running {
                    shared.current = None;
                }
                if first {
                    for job in jobs {
                        place(&mut shared.jobs, job, true);
                    }
                    self.total += shared.jobs.len() - before;
                } else {
                    self.total += jobs.len();
                    // Asked for the first time (`later`), so none waits
                    // already: no need to look for it in the queue (a scan
                    // of the queue per track, thousands of times).
                    shared.jobs.extend(jobs);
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
        let (shared, done, model, hold, pace) = (
            Arc::clone(&self.shared),
            self.done_tx.clone(),
            Arc::clone(&self.sound),
            self.hold.clone(),
            self.pace.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("measures".into())
            .spawn(move || {
                crate::background_pace::lowest_priority();
                loop {
                    hold.wait();
                    // One track at a time already: wait while the system is
                    // short, and while a deck loads (its decode and its
                    // analysis come first).
                    crate::memory::wait_for_quiet(|| false);
                    let _turn = pace.turn();
                    let job = shared.lock().ok().and_then(|mut s| {
                        let job = s.jobs.pop_front();
                        s.running = job.is_some();
                        s.current = job.as_ref().map(|j| j.0);
                        job
                    });
                    let Some((track, path, tempo, needs)) = job else {
                        break;
                    };
                    let started = Instant::now();
                    let mut sound = None;
                    let result = if let Some(why) = crate::memory::skip_reason(&path) {
                        Err(why)
                    } else {
                        // The track goes by in pieces: never held whole.
                        crate::support::crash::job(|| {
                            crate::measure_stream::measure(
                                &path,
                                &model,
                                tempo,
                                (needs.measures, needs.sound),
                            )
                        })
                        .map(|(measured, vector)| {
                            sound = vector;
                            measured
                        })
                    };
                    let took = started.elapsed();
                    if done
                        .send(Measured {
                            track,
                            result,
                            sound,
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
        let done: Vec<Measured> = self.done.try_iter().collect();
        self.finished += done.len();
        done
    }

    /// The tracks measured and asked for in this run; `None` while the
    /// queue is idle or everything asked for is done.
    fn counts(&self) -> Option<(usize, usize)> {
        let busy = self
            .shared
            .lock()
            .is_ok_and(|s| s.running || !s.jobs.is_empty());
        (busy && self.finished < self.total).then_some((self.finished, self.total))
    }

    /// The run as the status row shows it, `name` naming its tracks.
    pub fn job(&self, name: &dyn Fn(i64) -> String) -> Option<BackgroundJob> {
        let (done, total) = self.counts()?;
        let current = self.shared.lock().ok().and_then(|s| s.current);
        Some(
            BackgroundJob::new(JobKind::Measures, "Measuring for matching")
                .counted(done, total)
                .since(self.started)
                .on(current.map(name))
                .paced(self.pace.is_paced())
                .stoppable(),
        )
    }

    /// Drops the tracks not started yet (the one being measured finishes);
    /// they may be asked for again later.
    pub fn cancel(&mut self) {
        let dropped: Vec<i64> = match self.shared.lock() {
            Ok(mut shared) => shared.jobs.drain(..).map(|j| j.0).collect(),
            Err(_) => return,
        };
        self.total = self.total.saturating_sub(dropped.len());
        for track in dropped {
            self.asked.remove(&track);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEASURES: Needs = Needs {
        measures: true,
        sound: false,
    };

    fn job(id: i64) -> Job {
        (id, PathBuf::from(format!("/m/{id}.mp3")), None, MEASURES)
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
    fn the_run_counts_its_tracks_and_a_stop_lets_them_be_asked_again() {
        let ctx = eframe::egui::Context::default();
        let mut q = MeasureQueue::default();
        let name = |t: i64| format!("#{t}");
        assert!(q.job(&name).is_none(), "idle");
        q.hold.set(true);
        q.later(vec![job(1), job(2)], &ctx);
        q.first(job(2), &ctx);
        let bar = q.job(&name).expect("held: it shows");
        assert_eq!(
            (bar.done, bar.total),
            (0, Some(2)),
            "a track moved up counts once"
        );
        q.cancel();
        assert!(q.job(&name).is_none(), "stopped");
        assert_eq!(q.waiting_count(), 0);
        q.later(vec![job(1)], &ctx);
        assert_eq!(q.waiting_count(), 1, "asked again after the stop");
        q.cancel();
        q.hold.set(false);
    }

    #[test]
    fn once_the_model_came_every_track_is_asked_again_with_its_sound() {
        let ctx = eframe::egui::Context::default();
        let mut q = MeasureQueue::default();
        q.hold.set(true);
        let without = |id| (id, PathBuf::from("/m/a.mp3"), None, MEASURES);
        q.later(vec![without(1), without(2)], &ctx);
        q.later(vec![without(2)], &ctx);
        let before = q.waiting_count();
        assert!(before >= 1, "the worker may have taken the first");
        q.ask_again();
        assert_eq!((q.waiting_count(), q.total), (0, 0), "asked without it");
        let with = Needs {
            measures: true,
            sound: true,
        };
        q.later(vec![(2, PathBuf::from("/m/a.mp3"), None, with)], &ctx);
        let left: Vec<(i64, Needs)> = {
            let shared = q.shared.lock().unwrap();
            shared.jobs.iter().map(|j| (j.0, j.3)).collect()
        };
        assert_eq!(left, [(2, with)], "asked again, its sound too");
        q.cancel();
        q.hold.set(false);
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

    #[test]
    fn a_waiting_track_whose_vector_arrived_lacks_it_no_more() {
        let ctx = eframe::egui::Context::default();
        let mut q = MeasureQueue::default();
        q.hold.set(true);
        let needs = |measures| Needs {
            measures,
            sound: true,
        };
        let job = |id: i64, measures| (id, PathBuf::from("/m/a.mp3"), None, needs(measures));
        // The worker may take the first one before it sees the hold.
        q.later(vec![job(1, false), job(2, false), job(3, true)], &ctx);
        q.vectors_here(|id| id != 1);
        let left: Vec<(i64, Needs)> = {
            let shared = q.shared.lock().unwrap();
            shared.jobs.iter().map(|j| (j.0, j.3)).collect()
        };
        assert!(left.contains(&(3, MEASURES)), "{left:?}");
        assert!(left.iter().all(|(id, _)| *id != 2), "{left:?}");
        assert_eq!(q.total, 2, "the one that left is not counted");
        q.cancel();
        q.hold.set(false);
    }

    #[test]
    fn a_measured_track_is_still_asked_for_its_sound_vector() {
        let mut q = MeasureQueue::default();
        q.knows([1]);
        let both = Needs {
            measures: true,
            sound: true,
        };
        let asked = q.still_needed((1, PathBuf::from("/m/1.mp3"), None, both));
        let sound_only = Needs {
            measures: false,
            sound: true,
        };
        assert_eq!(asked.map(|j| j.3), Some(sound_only));
        assert!(q.still_needed(job(1)).is_none(), "lacks nothing");
        assert_eq!(q.still_needed(job(2)).map(|j| j.3), Some(MEASURES));
    }
}

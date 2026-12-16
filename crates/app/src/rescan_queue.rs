use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fades_library::scan::{self, FileScan};

use crate::background_jobs::{Job as BackgroundJob, JobKind};

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub track: i64,
    pub file: PathBuf,
    pub stamp: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Read(Box<FileScan>),
    Unchanged,
    Failed,
}

type Finished = (i64, Outcome);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub read: usize,
    pub unchanged: usize,
    pub failed: usize,
}

pub fn process(job: &Job, quick: bool) -> Outcome {
    if quick && !scan::changed(job.stamp, scan::file_mtime(&job.file)) {
        return Outcome::Unchanged;
    }
    scan::read(&job.file).map_or(Outcome::Failed, |s| Outcome::Read(Box::new(s)))
}

/// Most files read at once: about half the cores, so the machine keeps
/// room for playing while a large rescan runs.
const MOST_READERS: usize = 8;

pub fn readers(cores: usize) -> usize {
    (cores / 2).clamp(1, MOST_READERS)
}

/// The waiting files and the readers working through them. Only the
/// readers and the interface thread take the lock.
struct Shared {
    jobs: Mutex<VecDeque<(Job, bool)>>,
    cancel: AtomicBool,
    active: AtomicUsize,
    limit: usize,
    /// Readers wait here, before their next file, while the app sleeps.
    hold: crate::idle_sleep::Hold,
    /// One file at a time while sound plays (shared with the other queues).
    pace: crate::background_pace::Pace,
}

impl Shared {
    fn new(limit: usize) -> Self {
        Self {
            jobs: Mutex::default(),
            cancel: AtomicBool::new(false),
            active: AtomicUsize::new(0),
            limit: limit.max(1),
            hold: crate::idle_sleep::Hold::default(),
            pace: crate::background_pace::Pace::default(),
        }
    }

    fn next(&self) -> Option<(Job, bool)> {
        if self.cancel.load(Ordering::SeqCst) {
            return None;
        }
        self.jobs.lock().ok()?.pop_front()
    }

    fn waiting(&self) -> bool {
        !self.cancel.load(Ordering::SeqCst) && self.jobs.lock().is_ok_and(|q| !q.is_empty())
    }

    /// Takes up to `want` free reader places and says how many it got.
    fn claim(&self, want: usize) -> usize {
        let mut current = self.active.load(Ordering::SeqCst);
        loop {
            let take = want.min(self.limit.saturating_sub(current));
            if take == 0 {
                return 0;
            }
            match self.active.compare_exchange(
                current,
                current + take,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return take,
                Err(now) => current = now,
            }
        }
    }

    fn release(&self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One reader: takes files until none wait. Leaving, it looks once more,
/// so files added while it was leaving are never left behind.
fn read_files(shared: &Shared, tx: &Sender<Finished>, wake: &eframe::egui::Context) {
    crate::background_pace::lowest_priority();
    loop {
        // Waiting before taking a file: a file taken is read.
        while let Some((job, quick)) = {
            shared.hold.wait();
            shared.next()
        } {
            let turn = shared.pace.turn();
            let outcome =
                crate::support::crash::job(|| Ok(process(&job, quick))).unwrap_or(Outcome::Failed);
            drop(turn);
            if tx.send((job.track, outcome)).is_err() {
                shared.release();
                return;
            }
            wake.request_repaint();
        }
        shared.release();
        if !(shared.waiting() && shared.claim(1) == 1) {
            break;
        }
    }
    wake.request_repaint();
}

pub struct RescanQueue {
    shared: Arc<Shared>,
    channel: Option<(Sender<Finished>, Receiver<Finished>)>,
    pub total: usize,
    pub finished: usize,
    pub tally: Tally,
    /// When the run began (the queue was idle before).
    started: Instant,
}

impl Default for RescanQueue {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Self::with_readers(readers(cores))
    }
}

impl RescanQueue {
    pub fn with_readers(limit: usize) -> Self {
        Self {
            shared: Arc::new(Shared::new(limit)),
            channel: None,
            total: 0,
            finished: 0,
            tally: Tally::default(),
            started: Instant::now(),
        }
    }

    pub fn add(&mut self, jobs: Vec<Job>, quick: bool, wake: &eframe::egui::Context) {
        if crate::memory::flags().no_rescan {
            log::info!("memory: no_rescan, {} files not read", jobs.len());
            return;
        }
        if self.is_idle() {
            self.started = Instant::now();
        }
        self.total += jobs.len();
        let count = jobs.len();
        if let Ok(mut queued) = self.shared.jobs.lock() {
            queued.extend(jobs.into_iter().map(|j| (j, quick)));
        }
        self.shared.cancel.store(false, Ordering::SeqCst);
        let tx = self.channel.get_or_insert_with(mpsc::channel).0.clone();
        for _ in 0..self.shared.claim(count) {
            let (shared, tx, wake) = (Arc::clone(&self.shared), tx.clone(), wake.clone());
            let started = std::thread::Builder::new()
                .name("rescan".into())
                .spawn(move || read_files(&shared, &tx, &wake));
            if started.is_err() {
                self.shared.release();
            }
        }
    }

    /// The pace its readers keep; the other background queues share it.
    pub(crate) fn pace(&self) -> crate::background_pace::Pace {
        self.shared.pace.clone()
    }

    /// Readers wait before their next file while `held`.
    pub(crate) fn hold(&self, held: bool) {
        self.shared.hold.set(held);
    }

    pub fn poll(&mut self) -> Vec<(i64, Outcome)> {
        let done: Vec<_> = self
            .channel
            .as_ref()
            .map_or_default(|(_, rx)| rx.try_iter().collect());
        for (_, outcome) in &done {
            self.finished += 1;
            match outcome {
                Outcome::Read(_) => self.tally.read += 1,
                Outcome::Unchanged => self.tally.unchanged += 1,
                Outcome::Failed => self.tally.failed += 1,
            }
        }
        done
    }

    pub fn cancel(&mut self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
        if let Ok(mut jobs) = self.shared.jobs.lock() {
            self.total -= jobs.len();
            jobs.clear();
        }
    }

    pub fn is_idle(&self) -> bool {
        self.finished >= self.total && self.shared.active.load(Ordering::SeqCst) == 0
    }

    /// The run as the status row shows it; `None` while idle or once no
    /// file is left (readers held asleep after a cancel).
    pub fn job(&self) -> Option<BackgroundJob> {
        (self.finished < self.total).then(|| {
            BackgroundJob::new(JobKind::Rescan, "Scanning")
                .counted(self.finished, self.total)
                .since(self.started)
                .paced(self.shared.pace.is_paced())
                .stoppable()
        })
    }

    /// Hands a file's outcome to the next `poll`, as a reader does (tests).
    #[cfg(test)]
    pub fn deliver(&mut self, finished: Finished) {
        self.total += 1;
        let tx = &self.channel.get_or_insert_with(mpsc::channel).0;
        drop(tx.send(finished));
    }

    pub fn take_summary(&mut self) -> Option<Tally> {
        if self.total == 0 || !self.is_idle() {
            return None;
        }
        self.total = 0;
        self.finished = 0;
        Some(std::mem::take(&mut self.tally))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_scan_skips_files_read_since_their_last_change() {
        let file = std::env::temp_dir().join(format!("fades-rescan-{}.txt", std::process::id()));
        std::fs::write(&file, b"not audio").unwrap();
        let stamp = scan::file_mtime(&file);
        let job = Job {
            track: 1,
            file: file.clone(),
            stamp,
        };
        assert_eq!(process(&job, true), Outcome::Unchanged);
        assert_eq!(process(&job, false), Outcome::Failed);
        let never = Job { stamp: None, ..job };
        assert_eq!(process(&never, true), Outcome::Failed);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn the_queue_counts_and_sums_up_once() {
        let ctx = eframe::egui::Context::default();
        let mut q = RescanQueue::default();
        let jobs = (0..3)
            .map(|i| Job {
                track: i,
                file: PathBuf::from(format!("/no/such/file-{i}.mp3")),
                stamp: None,
            })
            .collect();
        q.add(jobs, false, &ctx);
        let start = std::time::Instant::now();
        while !q.is_idle() {
            q.poll();
            assert!(start.elapsed().as_secs() < 10, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(q.take_summary().map(|t| t.failed), Some(3));
        assert_eq!(q.take_summary(), None);
    }

    fn wavs(name: &str, count: usize) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("fades-rescan-{name}-{}", std::process::id()));
        let files = (1..=count)
            .map(|i| {
                let track = fades_decode::Track::from_stereo(44_100, vec![0.0; 2 * 4_410 * i]);
                crate::sample_capture::write_wav(&dir, &format!("t{i}"), &track).unwrap()
            })
            .collect();
        (dir, files)
    }

    fn finish(q: &mut RescanQueue) -> Vec<(i64, Outcome)> {
        let start = std::time::Instant::now();
        let mut done = Vec::new();
        while !q.is_idle() {
            done.extend(q.poll());
            assert!(start.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        done.extend(q.poll());
        done
    }

    #[test]
    fn readers_take_half_the_cores_within_bounds() {
        assert_eq!([0, 1, 2, 3, 6, 16, 64].map(readers), [1, 1, 1, 1, 3, 8, 8]);
    }

    #[test]
    fn several_readers_give_what_one_reader_gives() {
        let ctx = eframe::egui::Context::default();
        let (dir, files) = wavs("same", 12);
        let jobs: Vec<Job> = (0i64..)
            .zip(files.iter().chain(&[dir.join("missing.wav")]))
            .map(|(track, file)| Job {
                track,
                file: file.clone(),
                stamp: None,
            })
            .collect();
        let outcomes = |readers: usize| {
            let mut q = RescanQueue::with_readers(readers);
            let (first, second) = jobs.split_at(5);
            q.add(first.to_vec(), false, &ctx);
            q.add(second.to_vec(), false, &ctx);
            let mut done = finish(&mut q);
            assert_eq!((q.finished, q.total), (jobs.len(), jobs.len()));
            let tally = q.take_summary().unwrap();
            assert_eq!(tally.read + tally.unchanged + tally.failed, jobs.len());
            done.sort_by_key(|(track, _)| *track);
            (done, tally)
        };
        let (one, tally) = outcomes(1);
        assert_eq!((tally.read, tally.failed), (12, 1));
        assert!(matches!(&one[3].1, Outcome::Read(s) if s.tags.duration_s.is_some()));
        assert_eq!(outcomes(4), (one, tally));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cancel_drops_the_waiting_files_and_a_new_scan_still_runs() {
        let ctx = eframe::egui::Context::default();
        let (dir, files) = wavs("cancel", 1);
        let jobs = |n: i64| -> Vec<Job> {
            (0..n)
                .map(|track| Job {
                    track,
                    file: files[0].clone(),
                    stamp: None,
                })
                .collect()
        };
        let mut q = RescanQueue::with_readers(2);
        q.add(jobs(2_000), false, &ctx);
        q.cancel();
        let done = finish(&mut q);
        assert!(q.total < 2_000, "the waiting files were dropped");
        assert_eq!((done.len(), q.finished), (q.total, q.total));
        let any_started = q.total > 0;
        assert_eq!(q.take_summary().is_some(), any_started);
        q.add(jobs(3), false, &ctx);
        finish(&mut q);
        assert_eq!(q.take_summary().map(|t| t.read), Some(3));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

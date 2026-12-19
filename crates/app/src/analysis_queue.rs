use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use fades_analysis::{Analysis, BpmRange, Options};

use crate::background_jobs::{Job as BackgroundJob, JobKind};

#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Parts {
    pub bpm: bool,
    pub grid: bool,
    pub key: bool,
    pub gain: bool,
    pub replace_locked: bool,
    pub range: BpmRange,
    /// Several tracks at once (see [`workers`]); one at a time when off.
    pub parallel: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            bpm: true,
            grid: true,
            key: true,
            gain: true,
            replace_locked: false,
            range: BpmRange::AUTOMATIC,
            parallel: true,
        }
    }
}

impl Parts {
    /// As the library keeps it for a track that waits.
    pub fn to_text(self) -> String {
        let flags = [
            self.bpm,
            self.grid,
            self.key,
            self.gain,
            self.replace_locked,
            self.parallel,
        ];
        let flags: String = flags.map(|on| if on { '1' } else { '0' }).iter().collect();
        format!("{flags} {} {}", self.range.min, self.range.max)
    }

    /// What [`Parts::to_text`] wrote; `None` for anything else.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let flags: Vec<bool> = words.next()?.chars().map(|c| c == '1').collect();
        let [bpm, grid, key, gain, replace_locked, parallel] = flags[..] else {
            return None;
        };
        let (min, max) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
        Some(Self {
            bpm,
            grid,
            key,
            gain,
            replace_locked,
            range: BpmRange { min, max },
            parallel,
        })
    }
}

pub struct Done {
    pub track: i64,
    pub parts: Parts,
    pub result: Result<Analysis, String>,
    pub overview: Vec<u8>,
    /// The track's sound vector, when the similarity model is there.
    pub sound: Option<Result<Vec<f32>, String>>,
    /// The numbers matching compares tracks by, measured from the signal.
    pub measures: Vec<(&'static str, f64)>,
    /// The automatic cues (drops, breaks) on the grid the analysis found.
    pub automatic: Option<fades_library::automatic_cues::AutomaticCues>,
}

/// A track, its file, what to analyse, and the tempo to count bars at when
/// the analysis does not set the tempo.
type Job = (i64, PathBuf, Parts, Option<f64>);

pub struct AnalysisQueue {
    jobs: Arc<Mutex<Vec<Job>>>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    cancel: Arc<AtomicBool>,
    running: Arc<Mutex<usize>>,
    /// Workers wait here, before their next track, while the app sleeps.
    pub(crate) hold: crate::idle_sleep::Hold,
    /// One track at a time while sound plays (shared with the other queues).
    pub(crate) pace: crate::background_pace::Pace,
    pub sound: crate::sound_model::Shared,
    pub total: usize,
    pub finished: usize,
    /// When the run began (the queue was idle before).
    started: std::time::Instant,
    /// The track a worker took last.
    current: Arc<Mutex<Option<i64>>>,
}

impl std::fmt::Debug for AnalysisQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnalysisQueue")
            .field("total", &self.total)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl Default for AnalysisQueue {
    fn default() -> Self {
        let (done_tx, done) = mpsc::channel();
        Self {
            jobs: Arc::default(),
            done_tx,
            done,
            cancel: Arc::default(),
            running: Arc::default(),
            hold: crate::idle_sleep::Hold::default(),
            pace: crate::background_pace::Pace::default(),
            sound: Arc::default(),
            total: 0,
            finished: 0,
            started: std::time::Instant::now(),
            current: Arc::default(),
        }
    }
}

/// How many tracks are analysed at once: half the processor's threads, so
/// playback and the interface keep the other half; at least two.
fn workers(threads: usize) -> usize {
    (threads / 2).max(2)
}

impl AnalysisQueue {
    /// Queues `tracks`, each with the tempo its bars are counted at when
    /// the analysis does not set one.
    pub fn add(
        &mut self,
        tracks: Vec<(i64, PathBuf, Option<f64>)>,
        parts: Parts,
        wake: &eframe::egui::Context,
    ) {
        if crate::memory::flags().no_analysis {
            log::info!("memory: no_analysis, {} tracks not queued", tracks.len());
            return;
        }
        if self.is_idle() {
            self.total = 0;
            self.finished = 0;
            self.started = std::time::Instant::now();
            if let Ok(mut current) = self.current.lock() {
                *current = None;
            }
        }
        self.cancel.store(false, Ordering::Relaxed);
        self.total += tracks.len();
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.splice(
                0..0,
                tracks
                    .into_iter()
                    .map(|(id, path, tempo)| (id, path, parts, tempo)),
            );
        }
        let threads = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
        let workers = if parts.parallel {
            Self::worker_count(threads)
        } else {
            1
        };
        let running = self.running.lock().map_or(0, |r| *r);
        for _ in running..workers {
            self.spawn(wake.clone());
        }
    }

    /// How many workers: see `memory::analysis_workers`; the switch
    /// `old_workers` brings back half the threads for a measurement.
    fn worker_count(threads: usize) -> usize {
        if crate::memory::flags().old_workers {
            workers(threads)
        } else {
            crate::memory::analysis_workers(threads, crate::memory::physical())
        }
    }

    /// The workers running and the tracks waiting (for the memory log).
    pub fn load(&self) -> (usize, usize) {
        let running = self.running.lock().map_or(0, |r| *r);
        let waiting = self.jobs.lock().map_or(0, |j| j.len());
        (running, waiting)
    }

    fn spawn(&self, wake: eframe::egui::Context) {
        let (jobs, done, cancel, running, model, hold, pace) = (
            Arc::clone(&self.jobs),
            self.done_tx.clone(),
            Arc::clone(&self.cancel),
            Arc::clone(&self.running),
            Arc::clone(&self.sound),
            self.hold.clone(),
            self.pace.clone(),
        );
        let current = Arc::clone(&self.current);
        if let Ok(mut r) = running.lock() {
            *r += 1;
        }
        let spawned = std::thread::Builder::new()
            .name("analysis".into())
            .spawn(move || {
                crate::background_pace::lowest_priority();
                loop {
                    hold.wait();
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if !crate::memory::wait_for_room(|| cancel.load(Ordering::Relaxed)) {
                        break;
                    }
                    let _turn = pace.turn();
                    let job = jobs.lock().ok().and_then(|mut j| j.pop());
                    let Some((track, path, parts, tempo)) = job else {
                        break;
                    };
                    if let Ok(mut current) = current.lock() {
                        *current = Some(track);
                    }
                    let _span = crate::spikes::span("analysis job");
                    let mut overview = Vec::new();
                    let mut sound = None;
                    let mut measures = Vec::new();
                    let mut automatic = None;
                    let result = if let Some(why) = crate::memory::skip_reason(&path) {
                        Err(why)
                    } else {
                        crate::support::crash::job(|| {
                            fades_decode::decode_file(&path)
                                .map(|t| {
                                    let options = Options {
                                        bpm_range: parts.range,
                                        ..Options::default()
                                    };
                                    overview = crate::waveform::Peaks::compute(&t)
                                        .overview(crate::waveform::OVERVIEW_COLUMNS);
                                    sound = crate::sound_model::vector(&model, &t);
                                    let (analysis, measured) =
                                        fades_analysis::analyze_and_measure(&t, &options, tempo);
                                    measures = measured;
                                    automatic = crate::automatic_cues::find(
                                        &t,
                                        analysis.beatgrid,
                                        analysis.tempo_map.as_ref(),
                                    );
                                    analysis
                                })
                                .map_err(|e| e.to_string())
                        })
                    };
                    if done
                        .send(Done {
                            track,
                            parts,
                            result,
                            overview,
                            sound,
                            measures,
                            automatic,
                        })
                        .is_err()
                    {
                        break;
                    }
                    wake.request_repaint();
                }
                if let Ok(mut r) = running.lock() {
                    *r -= 1;
                }
                wake.request_repaint();
            });
        if let Err(e) = spawned {
            log::warn!("analysis: cannot start a worker: {e}");
            // Not running: else the queue never looks idle again.
            if let Ok(mut r) = self.running.lock() {
                *r -= 1;
            }
        }
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.done.try_iter().collect();
        self.finished += done.len();
        done
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Ok(mut jobs) = self.jobs.lock() {
            self.total -= jobs.len();
            jobs.clear();
        }
    }

    pub fn is_idle(&self) -> bool {
        self.jobs.lock().is_ok_and(|j| j.is_empty()) && self.running.lock().is_ok_and(|r| *r == 0)
    }

    /// The run as the status row shows it, `name` naming its tracks;
    /// `None` while idle or once nothing it was asked for is left (workers
    /// held asleep after a cancel).
    pub fn job(&self, name: &dyn Fn(i64) -> String) -> Option<BackgroundJob> {
        if self.is_idle() || self.finished >= self.total {
            return None;
        }
        let current = self.current.lock().ok().and_then(|c| *c);
        Some(
            BackgroundJob::new(JobKind::Analysis, "Analysing")
                .counted(self.finished, self.total)
                .since(self.started)
                .on(current.map(name))
                .paced(self.pace.is_paced())
                .stoppable(),
        )
    }

    /// Hands `done` to the next `poll`, as a worker does (tests).
    #[cfg(test)]
    pub fn deliver(&self, done: Done) {
        drop(self.done_tx.send(done));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_wav(name: &str) -> PathBuf {
        let rate = 44_100u32;
        let mut samples = vec![0i16; rate as usize * 4];
        for beat in 0..8 {
            let at = beat * rate as usize / 2;
            for (i, s) in samples[at..at + 400].iter_mut().enumerate() {
                *s = if i % 2 == 0 { 20_000 } else { -20_000 };
            }
        }
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        let path =
            std::env::temp_dir().join(format!("fades-queue-{name}-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        path
    }

    fn wait(queue: &mut AnalysisQueue, n: usize) -> Vec<Done> {
        let mut done = Vec::new();
        let start = std::time::Instant::now();
        while done.len() < n && start.elapsed().as_secs() < 60 {
            done.extend(queue.poll());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        done
    }

    #[test]
    fn half_the_threads_analyse_and_never_fewer_than_two() {
        assert_eq!(
            [1, 2, 4, 8, 10, 16, 24].map(workers),
            [2, 2, 2, 4, 5, 8, 12]
        );
    }

    #[test]
    fn parts_come_back_from_their_text() {
        let some = Parts {
            key: false,
            replace_locked: true,
            range: BpmRange::from_mode(3),
            ..Parts::default()
        };
        for parts in [Parts::default(), some] {
            assert_eq!(Parts::from_text(&parts.to_text()), Some(parts));
        }
        for text in ["", "1101", "110101 78", "110101 a b"] {
            assert_eq!(Parts::from_text(text), None, "{text:?}");
        }
    }

    #[test]
    fn queued_tracks_come_back_analysed_or_failed() {
        let ctx = eframe::egui::Context::default();
        let wav = click_wav("ok");
        let mut queue = AnalysisQueue::default();
        queue.add(
            vec![
                (1, wav.clone(), None),
                (2, PathBuf::from("/nonexistent.wav"), None),
            ],
            Parts::default(),
            &ctx,
        );
        let done = wait(&mut queue, 2);
        assert_eq!(done.len(), 2);
        assert_eq!((queue.finished, queue.total), (2, 2));
        let ok = done.iter().find(|d| d.track == 1).unwrap();
        assert!(ok.result.as_ref().is_ok_and(|a| a.loudness.is_some()));
        assert!(done.iter().find(|d| d.track == 2).unwrap().result.is_err());
        for _ in 0..100 {
            if queue.is_idle() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(queue.is_idle());
        std::fs::remove_file(wav).unwrap();
    }

    #[test]
    fn a_held_queue_takes_no_track_until_it_is_released() {
        let ctx = eframe::egui::Context::default();
        let wav = click_wav("held");
        let mut queue = AnalysisQueue::default();
        queue.hold.set(true);
        queue.add(vec![(1, wav.clone(), None)], Parts::default(), &ctx);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(queue.poll().is_empty(), "asleep: nothing started");
        assert_eq!(queue.load().1, 1, "the track waits in the queue");
        queue.hold.set(false);
        let done = wait(&mut queue, 1);
        assert_eq!(done.len(), 1, "awake: it goes on");
        std::fs::remove_file(wav).unwrap();
    }

    #[test]
    fn cancel_drops_what_has_not_started() {
        let ctx = eframe::egui::Context::default();
        let mut queue = AnalysisQueue::default();
        let jobs = (0..50)
            .map(|i| (i, PathBuf::from("/nonexistent.wav"), None))
            .collect();
        queue.add(jobs, Parts::default(), &ctx);
        queue.cancel();
        let left = queue.total;
        wait(&mut queue, left);
        assert!(left <= 50);
        assert_eq!(
            queue.finished, queue.total,
            "what was dropped is not counted"
        );
        for _ in 0..100 {
            if queue.is_idle() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(queue.is_idle());
    }
}

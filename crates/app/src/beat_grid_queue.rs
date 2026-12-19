//! Beat grids from the beat model for the tracks the user asks for
//! ([`BeatGridQueue::now`]), and bar one alone for the tracks just analysed
//! or loaded ([`BeatGridQueue::later`]), one track at a time on one thread
//! at the lowest priority, paced with the other background work: while a
//! deck plays it waits for its turn ([`crate::background_pace`]). The model
//! finds the beats and downbeats, and the rule
//! ([`fades_analysis::flexgrid::choose`]) gives a steady grid, or one with
//! tempo changes where it clearly sits better. The onsets come from the
//! track's drum stem when it has one. Nothing is taken unless the model is
//! there.
//! [`What::BarOne`] keeps the track's grid unless its tempo is a simple ratio
//! off or its beats half a beat ([`flexgrid::put_right`]), and numbers its
//! bars where the model's downbeats and the low end agree
//! ([`flexgrid::settled`]).
//! "Analyse harder" ([`What::Harder`]) runs the model on the track's stems
//! instead and keeps a grid from them only when it is clearly tighter
//! ([`flexgrid::harder`]).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fades_analysis::flexgrid;
use fades_analysis::signal::mono_at_analysis_rate;
use fades_analysis::tempo::BpmRange;
use fades_formats::tempo::TempoMap;
use fades_separate::beats::BeatModel;

use crate::background_jobs::{Job as BackgroundJob, JobKind};

/// The model's threads: a background pass, never in the way of the decks.
const THREADS: usize = 1;

/// What a track is taken for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// "Analyse beat grid": a grid from the model.
    Grid,
    /// "Analyse harder": the model runs on the stems (needs them).
    Harder,
    /// The grid it has, only its bar one looked for.
    BarOne,
}

/// A track to give a grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub track: i64,
    pub file: PathBuf,
    /// Its stem file, when it has stems.
    pub stems: Option<PathBuf>,
    /// The grid it has.
    pub today: Option<TempoMap>,
    pub what: What,
    /// The grid whose bar lines stand where the model and the low end do not
    /// agree on them: the track's own, or the one it had before an analysis
    /// that took the model's word alone.
    pub before: Option<TempoMap>,
    /// An analysis of Fades stored its grid. One brought over from another
    /// program keeps its tempo and its beats.
    pub own: bool,
}

/// A track's new grid; `Ok(None)` when it keeps the one it has.
#[derive(Debug)]
pub struct Done {
    pub track: i64,
    pub what: What,
    /// The grid the track had when it was asked ([`Job::today`]).
    pub today: Option<TempoMap>,
    pub result: Result<Option<TempoMap>, String>,
}

/// What gives a job its grid, with the model at the path given (loaded
/// into the slot on first use).
pub type Run = fn(&Job, &Path, &mut Option<BeatModel>) -> Result<Option<TempoMap>, String>;

#[derive(Debug, Default)]
struct Shared {
    jobs: VecDeque<Job>,
    running: bool,
    /// The track the worker took last, and what for.
    current: Option<(i64, What)>,
}

#[derive(Debug)]
pub struct BeatGridQueue {
    shared: Arc<Mutex<Shared>>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    /// The model file, when it is there.
    pub model: Option<PathBuf>,
    run: Run,
    /// The worker waits here, before its next track, while the app sleeps.
    pub(crate) hold: crate::idle_sleep::Hold,
    /// Shared with the other background work: one track at a time while a
    /// deck plays.
    pub(crate) pace: crate::background_pace::Pace,
    /// The tracks of this run (since the queue was idle), and those done.
    total: usize,
    finished: usize,
    started: Instant,
}

impl Default for BeatGridQueue {
    fn default() -> Self {
        Self::with_run(grid_of)
    }
}

impl BeatGridQueue {
    /// A queue whose jobs `run` does (tests give one without a model).
    pub fn with_run(run: Run) -> Self {
        let (done_tx, done) = mpsc::channel();
        Self {
            shared: Arc::default(),
            done_tx,
            done,
            model: None,
            run,
            hold: crate::idle_sleep::Hold::default(),
            pace: crate::background_pace::Pace::default(),
            total: 0,
            finished: 0,
            started: Instant::now(),
        }
    }

    /// Whether it takes jobs: the model is there.
    pub fn ready(&self) -> bool {
        self.model.is_some()
    }

    /// Queues `jobs` the user asked for before those waiting (a track
    /// already waiting moves up). Returns whether they were taken: not
    /// while the feature is off or the model is not there.
    pub fn now(&mut self, jobs: Vec<Job>, wake: &eframe::egui::Context) -> bool {
        if !self.ready() {
            return false;
        }
        self.queue(jobs, true, wake);
        true
    }

    /// Queues `job`, which nobody asked for, after those waiting; left out
    /// when its track already waits or is being looked at. Returns whether it
    /// was taken: not while the model is not there.
    pub fn later(&mut self, job: Job, wake: &eframe::egui::Context) -> bool {
        let waits = self.shared.lock().is_ok_and(|s| {
            let working = s.current.is_some_and(|(track, _)| track == job.track);
            working || s.jobs.iter().any(|j| j.track == job.track)
        });
        if !self.ready() || waits {
            return false;
        }
        self.queue(vec![job], false, wake);
        true
    }

    fn queue(&mut self, jobs: Vec<Job>, first: bool, wake: &eframe::egui::Context) {
        if jobs.is_empty() {
            return;
        }
        if self.job_count().is_none() {
            self.total = 0;
            self.finished = 0;
            self.started = Instant::now();
        }
        let start = match self.shared.lock() {
            Ok(mut shared) => {
                let before = shared.jobs.len();
                shared
                    .jobs
                    .retain(|j| !jobs.iter().any(|n| n.track == j.track));
                // A track already waiting only moves up: it counts once.
                self.total += jobs.len() - (before - shared.jobs.len());
                if !shared.running {
                    shared.current = None;
                }
                if first {
                    for job in jobs.into_iter().rev() {
                        shared.jobs.push_front(job);
                    }
                } else {
                    shared.jobs.extend(jobs);
                }
                !std::mem::replace(&mut shared.running, true)
            }
            Err(_) => false,
        };
        if start && let Some(model) = self.model.clone() {
            self.spawn(model, wake.clone());
        }
    }

    #[cfg(test)]
    fn waiting_count(&self) -> usize {
        self.shared.lock().map_or(0, |s| s.jobs.len())
    }

    /// The tracks done and asked for in this run; `None` while the queue
    /// is idle or everything asked for is done.
    fn job_count(&self) -> Option<(usize, usize)> {
        let busy = self
            .shared
            .lock()
            .is_ok_and(|s| s.running || !s.jobs.is_empty());
        (busy && self.finished < self.total).then_some((self.finished, self.total))
    }

    /// The run as the status row shows it, `name` naming its tracks, and
    /// what runs.
    pub fn job(&self, name: &dyn Fn(i64) -> String) -> Option<BackgroundJob> {
        let (done, total) = self.job_count()?;
        let (current, what) = self.shared.lock().ok().map_or((None, What::Grid), |s| {
            let what = s
                .current
                .map(|(_, what)| what)
                .or_else(|| s.jobs.front().map(|j| j.what))
                .unwrap_or(What::Grid);
            (s.current.map(|(track, _)| track), what)
        });
        let label = match what {
            What::Grid => "Beat grids",
            What::Harder => "Analysing harder",
            What::BarOne => "Bar lines",
        };
        Some(
            BackgroundJob::new(JobKind::BeatGrids, label)
                .counted(done, total)
                .since(self.started)
                .on(current.map(name))
                .paced(self.pace.is_paced())
                .stoppable(),
        )
    }

    /// Drops the tracks not started yet; the one being worked on finishes.
    pub fn cancel(&mut self) {
        if let Ok(mut shared) = self.shared.lock() {
            self.total = self.total.saturating_sub(shared.jobs.len());
            shared.jobs.clear();
        }
    }

    fn spawn(&self, model_path: PathBuf, wake: eframe::egui::Context) {
        let (shared, done, run, hold, pace) = (
            Arc::clone(&self.shared),
            self.done_tx.clone(),
            self.run,
            self.hold.clone(),
            self.pace.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("beat grids".into())
            .spawn(move || {
                crate::background_pace::lowest_priority();
                let mut model = None;
                loop {
                    hold.wait();
                    crate::memory::wait_for_quiet(|| false);
                    let _turn = pace.turn();
                    let job = shared.lock().ok().and_then(|mut s| {
                        let job = s.jobs.pop_front();
                        s.running = job.is_some();
                        s.current = job.as_ref().map(|j| (j.track, j.what));
                        job
                    });
                    let Some(job) = job else { break };
                    let result = match crate::memory::skip_reason(&job.file) {
                        Some(why) => Err(why),
                        None => crate::support::crash::job(|| run(&job, &model_path, &mut model)),
                    };
                    if done
                        .send(Done {
                            track: job.track,
                            what: job.what,
                            today: job.today,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("beat grids: cannot start the worker: {e}");
            if let Ok(mut s) = self.shared.lock() {
                s.running = false;
            }
        }
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.done.try_iter().collect();
        self.finished += done.len();
        done
    }
}

/// The grid of `job`'s track from the beat model at `model_path`.
fn grid_of(
    job: &Job,
    model_path: &Path,
    model: &mut Option<BeatModel>,
) -> Result<Option<TempoMap>, String> {
    match job.what {
        What::Grid => {}
        What::Harder => return harder_grid_of(job, model_path, model),
        What::BarOne => return bar_one_of(job, model_path, model),
    }
    let track = fades_decode::decode_file(&job.file).map_err(|e| e.to_string())?;
    let mono = mono_at_analysis_rate(&track);
    drop(track);
    let drums = job
        .stems
        .as_ref()
        .and_then(|f| fades_decode::decode_stems(f).ok())
        .and_then(|stems| stems.first().map(mono_at_analysis_rate));
    let found = beats_in(&mono, model_path, model)?;
    let (onsets, _) = flexgrid::onset_audio(&mono, drums.as_deref());
    Ok(flexgrid::analyse(
        &found,
        onsets,
        job.today.as_ref(),
        BpmRange::AUTOMATIC_SHOWN,
    )
    .ok()
    .map(|c| flexgrid::settled(&c.map, &found.downbeats, &mono, job.before.as_ref())))
}

/// The beats and downbeats the model at `model_path` finds in `mono`.
fn beats_in(
    mono: &[f32],
    model_path: &Path,
    model: &mut Option<BeatModel>,
) -> Result<fades_analysis::beats::Detected, String> {
    if model.is_none() {
        *model = Some(BeatModel::load(model_path, THREADS).map_err(|e| e.to_string())?);
    }
    let Some(loaded) = model.as_mut() else {
        return Err("no beat model".into());
    };
    let act = loaded.activations(mono).map_err(|e| e.to_string())?;
    Ok(fades_analysis::beats::detect(&act))
}

/// `today`, the grid of `job`'s track, on the model's `beats` when it came
/// straight from the tempo analysis and counts a rhythm across the beat, or
/// is half a beat off; its bar lines then say nothing.
fn beats_put_right(job: &Job, today: &TempoMap, beats: &[f64], mono: &[f32]) -> Option<TempoMap> {
    (job.own && job.before == job.today)
        .then(|| flexgrid::put_right(today, beats, mono))
        .flatten()
}

/// The grid `job`'s track has, its bar one where it should be
/// ([`flexgrid::settled`]).
fn bar_one_of(
    job: &Job,
    model_path: &Path,
    model: &mut Option<BeatModel>,
) -> Result<Option<TempoMap>, String> {
    let Some(today) = &job.today else {
        return Ok(None);
    };
    let track = fades_decode::decode_file(&job.file).map_err(|e| e.to_string())?;
    let mono = mono_at_analysis_rate(&track);
    drop(track);
    let found = beats_in(&mono, model_path, model)?;
    let moved = beats_put_right(job, today, &found.beats, &mono);
    let (grid, before) = match &moved {
        Some(moved) => (moved, None),
        None => (today, job.before.as_ref()),
    };
    Ok(Some(flexgrid::settled(
        grid,
        &found.downbeats,
        &mono,
        before,
    )))
}

/// "Analyse harder" on `job`'s track: the model on its drums and bass
/// together and on its drums alone, judged on the mix's onsets.
fn harder_grid_of(
    job: &Job,
    model_path: &Path,
    model: &mut Option<BeatModel>,
) -> Result<Option<TempoMap>, String> {
    let (Some(stems), Some(today)) = (&job.stems, &job.today) else {
        return Ok(None);
    };
    let track = fades_decode::decode_file(&job.file).map_err(|e| e.to_string())?;
    let mix = mono_at_analysis_rate(&track);
    drop(track);
    let stems = fades_decode::decode_stems(stems).map_err(|e| e.to_string())?;
    let (Some(drums), Some(bass)) = (stems.first(), stems.get(1)) else {
        return Err("the stem file has no drums and bass".into());
    };
    let drums = mono_at_analysis_rate(drums);
    let bass = mono_at_analysis_rate(bass);
    drop(stems);
    let low: Vec<f32> = drums.iter().zip(&bass).map(|(d, b)| d + b).collect();
    drop(bass);
    let found = [
        beats_in(&low, model_path, model)?,
        beats_in(&drums, model_path, model)?,
    ];
    let before = job.before.as_ref();
    Ok(flexgrid::harder(&mix, &found, today)
        .map(|map| flexgrid::settled(&map, &found[0].downbeats, &mix, before)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn job(track: i64) -> Job {
        Job {
            track,
            file: PathBuf::from(format!("/m/{track}.mp3")),
            stems: None,
            today: None,
            before: None,
            what: What::Grid,
            own: true,
        }
    }

    #[test]
    fn only_a_grid_of_fades_own_analysis_gets_other_beats() {
        let rate = 22_050.0; // the analysis rate
        let beats: Vec<f64> = (0..120).map(|k| 0.1 + f64::from(k) * 0.5).collect();
        let mut mono = vec![0.0f32; (61.0 * rate) as usize];
        for &beat in &beats {
            let from = (beat * rate) as usize;
            for (i, out) in mono[from..][..(0.15 * rate) as usize]
                .iter_mut()
                .enumerate()
            {
                let t = i as f64 / rate;
                *out += ((-t * 25.0).exp() * (std::f64::consts::TAU * 57.0 * t).sin()) as f32;
            }
        }
        let off = TempoMap::constant(120.0, 0.35).unwrap();
        let own = Job {
            today: Some(off.clone()),
            before: Some(off.clone()),
            ..job(1)
        };
        let moved = beats_put_right(&own, &off, &beats, &mono).expect("half a beat off");
        assert!(((moved.first_bar_s() - 0.1).rem_euclid(0.5) - 0.25).abs() > 0.2);
        let brought = Job { own: false, ..own };
        assert_eq!(beats_put_right(&brought, &off, &beats, &mono), None);
    }

    /// What the queue gives back within a few seconds, at least `n`.
    fn done(q: &mut BeatGridQueue, n: usize) -> Vec<Done> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut done = Vec::new();
        while done.len() < n && Instant::now() < deadline {
            done.extend(q.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        done
    }

    #[test]
    fn nothing_is_taken_until_the_model_is_there() {
        let ctx = eframe::egui::Context::default();
        let mut q = BeatGridQueue::with_run(|_, _, _| Ok(None));
        q.model = None;
        assert!(!q.now(vec![job(1)], &ctx), "no model");
        assert_eq!(q.waiting_count(), 0);
        q.model = Some(PathBuf::from("/models/beats.onnx"));
        assert!(q.now(vec![job(1), job(2)], &ctx));
        let tracks: Vec<i64> = done(&mut q, 2).iter().map(|d| d.track).collect();
        assert_eq!(tracks, [1, 2]);
        assert!(q.now(vec![job(1)], &ctx), "asked again");
        assert_eq!(done(&mut q, 1)[0].track, 1);
    }

    #[test]
    fn the_run_counts_its_tracks_and_names_harder_work() {
        let ctx = eframe::egui::Context::default();
        let mut q = BeatGridQueue::with_run(|_, _, _| Ok(None));
        q.model = Some(PathBuf::from("/models/beats.onnx"));
        assert!(q.job(&|t| t.to_string()).is_none(), "idle");
        q.hold.set(true);
        assert!(q.now(vec![job(1), job(2)], &ctx));
        assert!(q.now(vec![job(2)], &ctx), "a waiting track moves up");
        let bar = q.job(&|t| format!("#{t}")).expect("held: it shows");
        assert_eq!(
            (bar.label.as_str(), bar.done, bar.total),
            ("Beat grids", 0, Some(2))
        );
        assert!(bar.stoppable);
        let harder = Job {
            what: What::Harder,
            ..job(3)
        };
        assert!(q.now(vec![harder], &ctx));
        let bar = q.job(&|t| t.to_string()).unwrap();
        assert_eq!(
            (bar.label.as_str(), bar.total),
            ("Analysing harder", Some(3))
        );
        q.cancel();
        assert!(q.job(&|t| t.to_string()).is_none(), "stopped: nothing left");
        assert_eq!(q.waiting_count(), 0);
        q.hold.set(false);
        assert!(q.now(vec![job(4)], &ctx));
        assert_eq!(
            q.job(&|t| t.to_string()).map(|b| b.total),
            Some(Some(1)),
            "a new run"
        );
        assert_eq!(done(&mut q, 1)[0].track, 4);
        assert!(q.job(&|t| t.to_string()).is_none(), "finished");
    }

    #[test]
    fn a_track_nobody_asked_for_goes_last_and_only_once() {
        let ctx = eframe::egui::Context::default();
        let mut q = BeatGridQueue::with_run(|_, _, _| Ok(None));
        let bars = |track| Job {
            what: What::BarOne,
            ..job(track)
        };
        assert!(!q.later(bars(1), &ctx), "no model");
        q.model = Some(PathBuf::from("/models/beats.onnx"));
        q.hold.set(true);
        assert!(q.later(bars(1), &ctx));
        assert!(!q.later(bars(1), &ctx), "it waits already");
        assert_eq!(
            q.job(&|t| t.to_string()).map(|b| b.label),
            Some("Bar lines".into())
        );
        assert!(q.now(vec![job(2)], &ctx), "asked for: before it");
        q.hold.set(false);
        let got: Vec<(i64, What)> = done(&mut q, 2).iter().map(|d| (d.track, d.what)).collect();
        assert_eq!(got, [(2, What::Grid), (1, What::BarOne)]);
    }

    #[test]
    fn while_a_deck_plays_it_waits_for_its_turn_with_the_other_background_work() {
        let ctx = eframe::egui::Context::default();
        let mut q = BeatGridQueue::with_run(|_, _, _| Ok(None));
        q.model = Some(PathBuf::from("/models/beats.onnx"));
        q.pace.set(true);
        let other = q.pace.turn();
        assert!(q.now(vec![job(3)], &ctx));
        std::thread::sleep(Duration::from_millis(50));
        assert!(q.poll().is_empty(), "another track holds the one turn");
        drop(other);
        assert_eq!(done(&mut q, 1)[0].track, 3, "its turn came");
    }
}

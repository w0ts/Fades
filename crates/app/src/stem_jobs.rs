mod governor;
pub(crate) mod live;

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};

use fades_engine::{GrowingStems, Track};
use fades_separate::{Progressive, Quality, Separator};

pub use governor::{Audio, LoadWatch};
pub use live::LiveRequest;
use live::{LiveShared, LiveWorker, Step};

#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Download(PathBuf),
    Separate {
        track: i64,
        file: PathBuf,
        /// Where to save the stems, tried in order: the first that can be
        /// written wins.
        targets: Vec<PathBuf>,
        /// The stale stem file the new stems replace (`stems::stale`): it
        /// stays until they are saved, and goes then if they were saved
        /// elsewhere (under the current extension).
        replaces: Option<PathBuf>,
    },
}

#[derive(Debug)]
pub enum Finished {
    Downloaded(Result<(), String>),
    Separated {
        track: i64,
        result: Result<PathBuf, String>,
        /// Stale stems separated again, unasked: said without a toast.
        refresh: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub label: String,
    pub done: f32,
    pub track: Option<i64>,
    /// When this job (its label and track) began.
    pub started: std::time::Instant,
}

/// How a queued job separates a track file and saves its stems: [`separate`],
/// or a stand-in in the tests.
pub type Separate = fn(
    &Path,
    &mut Option<Separator>,
    &Path,
    &[PathBuf],
    &mut dyn FnMut(f32),
    &AtomicBool,
    &mut dyn FnMut(&mut Separator),
) -> Result<PathBuf, String>;

pub struct StemJobs {
    /// The model file of the quality chosen now; the worker reads it for
    /// every job, so a change of quality reaches the next one.
    model: Arc<Mutex<PathBuf>>,
    quality: Quality,
    separate: Separate,
    jobs: Arc<Mutex<VecDeque<Job>>>,
    live: Arc<Mutex<LiveShared>>,
    progress: Arc<Mutex<Option<Progress>>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    /// The worker waits here, before its next job, while the app sleeps.
    pub(crate) hold: crate::idle_sleep::Hold,
    done_tx: Sender<Finished>,
    done: Receiver<Finished>,
    /// The mix each deck last started realtime stems for (once per load).
    tried: HashMap<usize, Weak<Track>>,
    /// The last start decision logged for each deck.
    noted: HashMap<usize, Note>,
}

/// A start decision said in the log for one load of a deck.
struct Note {
    track: Option<i64>,
    load: Weak<Track>,
    reason: String,
}

impl std::fmt::Debug for StemJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StemJobs")
            .field("model", &self.model())
            .finish_non_exhaustive()
    }
}

impl StemJobs {
    pub fn new(model: PathBuf) -> Self {
        let (done_tx, done) = mpsc::channel();
        Self {
            model: Arc::new(Mutex::new(model)),
            quality: fades_separate::quality(),
            separate,
            jobs: Arc::default(),
            live: Arc::default(),
            progress: Arc::default(),
            cancel: Arc::default(),
            running: Arc::default(),
            hold: crate::idle_sleep::Hold::default(),
            done_tx,
            done,
            tried: HashMap::new(),
            noted: HashMap::new(),
        }
    }

    /// The model file of the quality chosen now.
    pub fn model(&self) -> PathBuf {
        current_model(&self.model)
    }

    /// The setting changed what model separations use: the next job loads
    /// the file of `quality` (next to the old one), downloaded first when
    /// it is not there.
    pub fn follow_quality(&mut self, quality: Quality) {
        if quality == self.quality {
            return;
        }
        self.quality = quality;
        if let Ok(mut model) = self.model.lock() {
            *model = model.with_file_name(quality.model_file());
        }
    }

    /// Queued jobs separate with `separate` instead of the model.
    #[cfg(test)]
    pub fn stand_in(&mut self, separate: Separate) {
        self.separate = separate;
    }

    /// The jobs waiting (for the memory log).
    pub fn waiting(&self) -> usize {
        self.jobs.lock().map_or(0, |q| q.len())
    }

    pub fn has_model(&self) -> bool {
        self.model().is_file()
    }

    pub fn add(&mut self, jobs: impl IntoIterator<Item = Job>, wake: &eframe::egui::Context) {
        if crate::memory::flags().no_stems {
            return;
        }
        if let Ok(mut queue) = self.jobs.lock() {
            queue.extend(jobs);
        }
        self.wake_worker(wake);
    }

    fn wake_worker(&self, wake: &eframe::egui::Context) {
        if !self.running.swap(true, Ordering::AcqRel) {
            self.cancel.store(false, Ordering::Relaxed);
            self.spawn(wake.clone());
        }
    }

    /// Starts separating the track a deck plays, ahead of its playhead.
    pub fn start_live(
        &mut self,
        request: LiveRequest,
        wake: &eframe::egui::Context,
    ) -> Option<Arc<GrowingStems>> {
        if crate::memory::flags().no_stems {
            return None;
        }
        let growing = self.live.lock().ok()?.start(request);
        self.wake_worker(wake);
        Some(growing)
    }

    /// Realtime stems were started (or tried) for this load of the deck.
    pub fn mark_tried(&mut self, deck: usize, mix: &Arc<Track>) {
        self.tried.insert(deck, Arc::downgrade(mix));
    }

    /// Whether `reason` for this load of `deck` (its library track and
    /// plain audio) is new: false when the same reason was said for the same
    /// load already. A new load says its reason again.
    pub fn note_start(
        &mut self,
        deck: usize,
        track: Option<i64>,
        mix: Option<&Arc<Track>>,
        reason: &str,
    ) -> bool {
        let load = mix.map_or_else(Weak::new, Arc::downgrade);
        let same = self
            .noted
            .get(&deck)
            .is_some_and(|n| n.track == track && n.load.ptr_eq(&load) && n.reason == reason);
        if !same {
            let note = Note {
                track,
                load,
                reason: reason.to_owned(),
            };
            self.noted.insert(deck, note);
        }
        !same
    }

    pub fn tried(&self, deck: usize, mix: &Arc<Track>) -> bool {
        self.tried
            .get(&deck)
            .is_some_and(|t| std::ptr::eq(t.as_ptr(), Arc::as_ptr(mix)))
    }

    /// The deck left the track: its realtime separation stops.
    pub fn stop_live(&self, deck: usize) {
        if let Ok(mut live) = self.live.lock() {
            live.stop(deck);
        }
    }

    /// Where a deck's playhead is (seconds) and how fast it moves (0 when
    /// paused), so the stems it needs come first.
    pub fn set_playhead(&self, deck: usize, playhead_s: f64, speed: f64) {
        if let Ok(mut live) = self.live.lock() {
            live.set_playhead(deck, playhead_s, speed);
        }
    }

    /// The stems separating for a deck.
    /// What the engine says: the worker gives way to the audio on a dropout
    /// and uses fewer threads while a deck plays.
    pub fn set_audio(&self, audio: Audio) {
        if let Ok(mut live) = self.live.lock() {
            live.set_audio(audio);
        }
    }

    pub fn live_growing(&self, deck: usize) -> Option<Arc<GrowingStems>> {
        self.live.lock().ok()?.growing(deck)
    }

    /// Asks the worker to move the live stems of `deck` from memory to a
    /// raw file at `path` (`left`: the memory left now, for the log).
    pub fn ask_live_move(&self, deck: usize, path: PathBuf, left: Option<u64>) -> bool {
        self.live
            .lock()
            .is_ok_and(|mut l| l.ask_move(deck, path, left))
    }

    /// Whether some deck's live stems are on their way to flash.
    pub fn live_moving(&self) -> bool {
        self.live.lock().is_ok_and(|l| l.moving())
    }

    /// The live stems of `deck` written to flash, for the deck to switch to.
    pub fn live_written(&self, deck: usize) -> Option<live::Written> {
        self.live.lock().ok()?.written(deck)
    }

    /// Why the live stems of `deck` could not move to flash.
    pub fn live_move_failed(&self, deck: usize) -> Option<String> {
        self.live.lock().ok()?.move_failed(deck)
    }

    /// The deck plays its live stems from flash now.
    pub fn settle_live_move(&self, deck: usize) {
        if let Ok(mut live) = self.live.lock() {
            live.settle_move(deck);
        }
    }

    /// Realtime stems for a deck without waking the worker (tests: the
    /// separator is not there, the test publishes the blocks).
    #[cfg(test)]
    pub fn start_live_unattended(&self, request: LiveRequest) -> Option<Arc<GrowingStems>> {
        Some(self.live.lock().ok()?.start(request))
    }

    /// Writes the live stems asked to move to flash now, as the worker
    /// does between two windows (tests).
    #[cfg(test)]
    pub fn move_live_now(&self) {
        live::move_asked(&self.live);
    }

    /// Decks other than `deck` with realtime stems separating.
    pub fn live_others(&self, deck: usize) -> bool {
        self.live.lock().is_ok_and(|l| l.others(deck))
    }

    /// How many decks other than `deck` have realtime stems separating.
    pub fn live_others_count(&self, deck: usize) -> usize {
        self.live.lock().map_or(0, |l| l.others_count(deck))
    }

    /// Whether a realtime separation runs (a deck's stems are being made).
    pub fn live_running(&self) -> bool {
        self.live.lock().is_ok_and(|l| l.has_work())
    }

    pub fn has_track(&self, track: i64) -> bool {
        let queued = self.jobs.lock().is_ok_and(|q| {
            q.iter()
                .any(|j| matches!(j, Job::Separate { track: t, .. } if *t == track))
        });
        let live = self.live.lock().is_ok_and(|l| l.has_track(track));
        queued || live || self.progress().is_some_and(|p| p.track == Some(track))
    }

    pub fn is_idle(&self) -> bool {
        !self.running.load(Ordering::Acquire)
    }

    pub fn progress(&self) -> Option<Progress> {
        self.progress.lock().ok().and_then(|p| p.clone())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Ok(mut queue) = self.jobs.lock() {
            queue.clear();
        }
    }

    pub fn poll(&self) -> Vec<Finished> {
        self.done.try_iter().collect()
    }

    /// Hands `finished` to the next `poll`, as the worker does (tests).
    #[cfg(test)]
    pub fn finished(&self, finished: Finished) {
        drop(self.done_tx.send(finished));
    }

    fn spawn(&self, wake: eframe::egui::Context) {
        let worker = Worker {
            model: Arc::clone(&self.model),
            serial: cfg!(target_os = "ios"),
            separate: self.separate,
            jobs: Arc::clone(&self.jobs),
            live: Arc::clone(&self.live),
            progress: Arc::clone(&self.progress),
            cancel: Arc::clone(&self.cancel),
            running: Arc::clone(&self.running),
            hold: self.hold.clone(),
            done: self.done_tx.clone(),
            wake,
        };
        let spawned = std::thread::Builder::new()
            .name("stems".into())
            .spawn(move || worker.run());
        if let Err(e) = spawned {
            self.running.store(false, Ordering::Release);
            log::warn!("stems: cannot start the worker: {e}");
        }
    }
}

/// The stems thread: realtime jobs first, a window at a time, then the
/// queued jobs (which give way to realtime work between their windows).
struct Worker {
    model: Arc<Mutex<PathBuf>>,
    /// Offline and realtime separation never run in the same stretch of
    /// time (iOS): the memory of two separations at once is more than a
    /// small device gives. See `yields_to_live`.
    serial: bool,
    separate: Separate,
    jobs: Arc<Mutex<VecDeque<Job>>>,
    live: Arc<Mutex<LiveShared>>,
    progress: Arc<Mutex<Option<Progress>>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    hold: crate::idle_sleep::Hold,
    done: Sender<Finished>,
    wake: eframe::egui::Context,
}

/// Lets a new worker start when this one dies of a panic: without it the
/// queue would wait forever for a worker that is gone.
struct ClearOnPanic(Arc<AtomicBool>);

impl Drop for ClearOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            log::error!("stems: the worker failed; the next job starts a new one");
            self.0.store(false, Ordering::Release);
        }
    }
}

impl Worker {
    fn run(self) {
        let _running = ClearOnPanic(Arc::clone(&self.running));
        // The separation yields to the audio and the screen (iOS); this
        // thread runs the model, which keeps its class.
        let qos = fades_separate::lower_for_model();
        log::info!("stems: the thread runs at quality of service {qos}");
        let mut separator = None;
        let mut live = LiveWorker::default();
        loop {
            self.hold.wait();
            if self.live_step(&mut live, &mut separator) {
                continue;
            }
            let job = self.jobs.lock().ok().and_then(|mut q| q.pop_front());
            let Some(job) = job else {
                // Look again after saying so: work added meanwhile would
                // otherwise wait for the next job.
                self.running.store(false, Ordering::Release);
                if self.has_work() && !self.running.swap(true, Ordering::AcqRel) {
                    continue;
                }
                break;
            };
            self.cancel.store(false, Ordering::Relaxed);
            let finished = self.batch(job, &mut separator, &mut live);
            if let Ok(mut p) = self.progress.lock() {
                *p = None;
            }
            if self.done.send(finished).is_err() {
                self.running.store(false, Ordering::Release);
                break;
            }
            self.wake.request_repaint();
        }
        self.wake.request_repaint();
    }

    fn has_work(&self) -> bool {
        self.jobs.lock().is_ok_and(|q| !q.is_empty())
            || self.live.lock().is_ok_and(|l| l.has_work())
    }

    /// One realtime window, if a deck waits for one. False when there is
    /// none (or the model cannot be loaded).
    fn live_step(&self, live: &mut LiveWorker, separator: &mut Option<Separator>) -> bool {
        if !self.live.lock().is_ok_and(|l| l.has_work()) {
            return false;
        }
        match loaded(&current_model(&self.model), separator) {
            Ok(sep) => self.serve(live, sep),
            Err(e) => {
                log::warn!("realtime stems: {e}");
                self.give_up_live(&e);
                false
            }
        }
    }

    fn serve(&self, live: &mut LiveWorker, separator: &mut Separator) -> bool {
        let worked = match live.step(&self.live, separator) {
            Step::Idle => false,
            Step::Worked => true,
            Step::Paused => return true,
            Step::Done(finished) => {
                drop(self.done.send(finished));
                true
            }
        };
        if worked {
            self.wake.request_repaint();
        }
        worked
    }

    /// Without a model no realtime job can run: they all end.
    fn give_up_live(&self, error: &str) {
        let Ok(mut live) = self.live.lock() else {
            return;
        };
        for track in live.clear() {
            drop(self.done.send(Finished::Separated {
                track,
                result: Err(error.to_string()),
                refresh: false,
            }));
        }
    }

    /// The offline job's threads follow the device's plan: fewer while a
    /// deck plays (iOS, where the job runs whole).
    fn fit_threads(&self, separator: &mut Separator) {
        let playing = self.live.lock().is_ok_and(|l| l.playing());
        let threads = fades_separate::threads_for_device(playing);
        if let Err(e) = separator.set_threads(threads) {
            log::warn!("stems: cannot change to {threads} threads: {e}");
        }
    }

    fn set(&self, label: &str, done: f32, track: Option<i64>) {
        if let Ok(mut p) = self.progress.lock() {
            let started = p
                .as_ref()
                .filter(|was| was.label == label && was.track == track)
                .map_or_else(std::time::Instant::now, |was| was.started);
            *p = Some(Progress {
                label: label.to_string(),
                done,
                track,
                started,
            });
        }
        self.wake.request_repaint();
    }

    fn batch(
        &self,
        job: Job,
        separator: &mut Option<Separator>,
        live: &mut LiveWorker,
    ) -> Finished {
        match job {
            Job::Download(path) => {
                // Every model that is not there yet comes with the stem
                // model: one download, one progress.
                const LABEL: &str = "Downloading the models";
                self.set(LABEL, 0.0, None);
                let items =
                    crate::model_bundle::missing(crate::model_bundle::all(quality_of(&path), path));
                let result = crate::model_bundle::fetch_all(
                    &items,
                    &mut |got, total| self.set(LABEL, got as f32 / total.max(1) as f32, None),
                    &self.cancel,
                );
                Finished::Downloaded(result.map_err(|e| e.to_string()))
            }
            Job::Separate {
                track,
                file,
                targets,
                replaces,
            } => {
                self.set("Generating stems", 0.0, Some(track));
                let result = (self.separate)(
                    &current_model(&self.model),
                    separator,
                    &file,
                    &targets,
                    &mut |f| self.set("Generating stems", f, Some(track)),
                    &self.cancel,
                    &mut |sep| {
                        if yields_to_live(self.serial) {
                            while self.serve(live, sep) {}
                        } else {
                            self.fit_threads(sep);
                        }
                    },
                );
                if let (Ok(saved), Some(old)) = (&result, &replaces) {
                    remove_replaced(old, saved);
                }
                Finished::Separated {
                    track,
                    result,
                    refresh: replaces.is_some(),
                }
            }
        }
    }
}

/// Where the separation model of `quality` is published.
pub fn model_url(quality: Quality) -> String {
    crate::support::model_download(quality.model_file())
}

fn current_model(model: &Mutex<PathBuf>) -> PathBuf {
    model
        .lock()
        .map_or_else(|e| e.into_inner().clone(), |m| m.clone())
}

/// The quality of the model file at `model`, by its name; the quality
/// chosen now for a file of another name.
fn quality_of(model: &Path) -> Quality {
    Quality::of_file(model).unwrap_or_else(fades_separate::quality)
}

/// Whether realtime separation goes on between the windows of an offline
/// job. Not where memory is short (`serial`, iOS): the offline job runs
/// whole, and the realtime ones go on after it.
fn yields_to_live(serial: bool) -> bool {
    !serial
}

/// The Performance test's thread that runs the model takes the stems
/// worker's policy, as in play; the class read back is said once.
pub(crate) fn lower_test_thread() {
    static SAID: std::sync::Once = std::sync::Once::new();
    let qos = fades_separate::lower_for_model();
    SAID.call_once(|| {
        log::info!("performance test: the stems thread runs at quality of service {qos}");
    });
}

/// Whether the separator is loaded (it then stays for the app's life): a
/// deck that may get live stems no longer keeps room for it
/// (`streaming::reserve`).
static SEPARATOR_LOADED: AtomicBool = AtomicBool::new(false);

/// Whether the separator is loaded.
pub fn separator_loaded() -> bool {
    SEPARATOR_LOADED.load(Ordering::Relaxed)
}

/// The separator, loaded on first use, and again when the model file is
/// one of another quality than the loaded one.
fn loaded<'a>(
    model: &Path,
    separator: &'a mut Option<Separator>,
) -> Result<&'a mut Separator, String> {
    let quality = quality_of(model);
    if separator.as_ref().is_some_and(|s| s.quality() != quality) {
        *separator = None;
    }
    if separator.is_none() {
        if !fades_separate::verify(quality, model) {
            return Err("the stem model is missing or damaged".into());
        }
        let options = fades_separate::Options {
            quality,
            ..fades_separate::Options::default()
        };
        let phase = crate::memory::phase();
        *separator = Some(Separator::load_with(model, options).map_err(|e| e.to_string())?);
        SEPARATOR_LOADED.store(true, Ordering::Relaxed);
        phase.end("stems: load the model");
    }
    Ok(separator.as_mut().expect("loaded above"))
}

/// Separates a track file and saves its stems. `between` runs before each
/// window, so realtime work can go first.
pub fn separate(
    model: &Path,
    separator: &mut Option<Separator>,
    file: &Path,
    targets: &[PathBuf],
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
    between: &mut dyn FnMut(&mut Separator),
) -> Result<PathBuf, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let sep = loaded(model, separator)?;
    log::info!(
        "stems: separating {} on the {}",
        file.display(),
        sep.device()
    );
    let track = Arc::new(fades_decode::decode_file(file).map_err(|e| text(&e))?);
    let mut job = Progressive::new(Arc::clone(&track), sep.quality());
    let windows = job.windows();
    let order: Vec<usize> = (0..windows).collect();
    sep.run_windows(&mut job, &order, cancel, between, &mut |n| {
        progress(0.9 * n as f32 / windows as f32);
    })
    .map_err(|e| text(&e))?;
    let stems = job.into_stems();
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let made = fades_separate::separation_for(sep.quality());
    save(
        file,
        track.sample_rate(),
        &stems,
        &made,
        targets,
        &mut |f| {
            progress(0.9 + 0.1 * f);
        },
    )
}

/// A stand-in for [`separate`] in the tests, without the model: a quarter
/// of the mix in each stem, saved the same way.
#[cfg(test)]
pub(crate) fn stand_in(
    _model: &Path,
    _separator: &mut Option<Separator>,
    file: &Path,
    targets: &[PathBuf],
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
    _between: &mut dyn FnMut(&mut Separator),
) -> Result<PathBuf, String> {
    let track = fades_decode::decode_file(file).map_err(|e| e.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let quarter: Vec<f32> = track.samples().iter().map(|s| 0.25 * s).collect();
    let stems = std::array::from_fn(|_| quarter.clone());
    save(
        file,
        track.sample_rate(),
        &stems,
        &fades_separate::separation(),
        targets,
        progress,
    )
}

/// The stale stem file `old` once its new stems are saved at `saved`:
/// removed when they went elsewhere (under the current extension).
fn remove_replaced(old: &Path, saved: &Path) {
    if old != saved
        && let Err(e) = std::fs::remove_file(old)
    {
        log::warn!("stems: cannot remove the replaced {}: {e}", old.display());
    }
}

/// Writes stems as a stem file named after `file`, in the first of
/// `targets` that can be written, recording the separation `made` them.
fn save(
    file: &Path,
    rate: u32,
    stems: &[Vec<f32>; fades_engine::STEMS],
    made: &fades_formats::bstem::Separation,
    targets: &[PathBuf],
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, String> {
    let work = work_file(file);
    save_with(&work, rate, made, targets, progress, |k| {
        Ok(Cow::Borrowed(stems[k].as_slice()))
    })
}

/// Where the stem file of `file` is written before it moves in place.
fn work_file(file: &Path) -> PathBuf {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    std::env::temp_dir()
        .join(format!("fades-stems-{}", std::process::id()))
        .join(format!("{name}.{}", fades_formats::bstem::EXTENSION))
}

/// [`work_file`] beside `target`, for a track outside the library: what a
/// run that did not end well leaves of it is in its scratch folder too.
fn scratch_work_file(target: &Path) -> PathBuf {
    target.with_extension("saving")
}

/// [`save`] for stems handed over one at a time: only the one being encoded
/// is held whole. Written at `temp`, then moved in place.
fn save_with<'a>(
    temp: &Path,
    rate: u32,
    made: &fades_formats::bstem::Separation,
    targets: &[PathBuf],
    progress: &mut dyn FnMut(f32),
    stem: impl FnMut(usize) -> Result<Cow<'a, [f32]>, fades_encode::Error>,
) -> Result<PathBuf, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    std::fs::create_dir_all(temp.parent().expect("has a folder")).map_err(|e| text(&e))?;
    let span = crate::spikes::span("stems encode");
    fades_encode::write_with(temp, rate, made, progress, stem).map_err(|e| text(&e))?;
    drop(span);
    store_first(temp, targets).map_err(|e| text(&e))
}

fn store_first(from: &Path, targets: &[PathBuf]) -> std::io::Result<PathBuf> {
    let mut failed = std::io::Error::other("no folder to save the stems in");
    for to in targets {
        match store(from, to) {
            Ok(()) => return Ok(to.clone()),
            Err(e) => {
                log::warn!("stems: cannot save {}: {e}", to.display());
                failed = e;
            }
        }
    }
    Err(failed)
}

/// Moves a finished stem file to `to` in one step, replacing what is
/// there only once the whole file is: across volumes it is copied next to
/// `to` first.
fn store(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::rename(from, to).is_err() {
        let mut part = to.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let copied = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to));
        if let Err(e) = copied {
            drop(std::fs::remove_file(&part));
            return Err(e);
        }
        std::fs::remove_file(from)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-stemjobs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn a_start_reason_is_said_once_per_load_and_again_for_the_next() {
        let mut jobs = StemJobs::new(scratch("missing.onnx"));
        let load = |n: f32| Arc::new(Track::from_stereo(44_100, vec![n, n]));
        let first = load(0.0);
        assert!(jobs.note_start(0, Some(1), Some(&first), "why"), "new");
        assert!(
            !jobs.note_start(0, Some(1), Some(&first), "why"),
            "same load"
        );
        assert!(
            jobs.note_start(0, Some(1), Some(&first), "else"),
            "reason changed"
        );
        assert!(
            jobs.note_start(1, Some(1), Some(&first), "else"),
            "another deck"
        );
        let next = load(1.0);
        assert!(
            jobs.note_start(0, Some(1), Some(&next), "else"),
            "next load"
        );
        assert!(!jobs.note_start(0, Some(1), Some(&next), "else"));
        assert!(
            jobs.note_start(0, Some(2), Some(&next), "else"),
            "another track"
        );
        assert!(jobs.note_start(0, Some(2), None, "else"), "unloaded");
        assert!(!jobs.note_start(0, Some(2), None, "else"));
    }

    #[test]
    fn stems_go_to_the_next_folder_when_the_first_cannot_be_written() {
        let made = scratch("fallback/made.fstem");
        std::fs::create_dir_all(made.parent().unwrap()).unwrap();
        std::fs::write(&made, b"x").unwrap();
        let blocker = scratch("fallback/a-file");
        std::fs::write(&blocker, b"x").unwrap();
        let unwritable = blocker.join("song.fstem");
        let fallback = scratch("fallback/own/001/ABC.fstem");
        let used = store_first(&made, &[unwritable.clone(), fallback.clone()]).unwrap();
        assert_eq!(used, fallback);
        assert!(fallback.is_file() && !unwritable.exists());
    }

    #[test]
    fn a_finished_stem_file_replaces_the_one_in_place() {
        let old = scratch("replace/own/001/ABC.fstem");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, b"old stems").unwrap();
        let made = scratch("replace/made.fstem");
        std::fs::write(&made, b"new stems").unwrap();
        store(&made, &old).unwrap();
        assert_eq!(std::fs::read(&old).unwrap(), b"new stems");
        assert!(!made.exists());
        let earlier = old.with_extension(fades_formats::bstem::EARLIER_EXTENSION);
        std::fs::write(&earlier, b"older stems").unwrap();
        remove_replaced(&earlier, &old);
        assert!(!earlier.exists() && old.is_file(), "the earlier name goes");
        remove_replaced(&old, &old);
        assert!(old.is_file(), "saved in its place: kept");
    }

    #[test]
    fn without_the_model_a_separation_fails_cleanly() {
        let target = scratch("none/ABC.fstem");
        let result = separate(
            &scratch("missing.onnx"),
            &mut None,
            &scratch("x.wav"),
            std::slice::from_ref(&target),
            &mut |_| {},
            &AtomicBool::new(false),
            &mut |_| {},
        );
        assert!(result.is_err());
        assert!(!target.exists());
    }

    #[test]
    fn offline_and_realtime_separation_are_serial_only_where_memory_is_short() {
        assert!(!yields_to_live(true), "iOS: the offline job runs whole");
        assert!(yields_to_live(false), "computers: realtime goes first");
    }

    #[test]
    fn a_change_of_quality_moves_the_model_to_the_other_file() {
        let long = scratch("models/").join(Quality::Long.model_file());
        let mut jobs = StemJobs::new(long.clone());
        jobs.quality = Quality::Long;
        jobs.follow_quality(Quality::Long);
        assert_eq!(jobs.model(), long, "no change, no move");
        jobs.follow_quality(Quality::Short);
        assert_eq!(
            jobs.model(),
            long.with_file_name(Quality::Short.model_file())
        );
        assert_eq!(quality_of(&jobs.model()), Quality::Short);
        jobs.follow_quality(Quality::Long);
        assert_eq!(jobs.model(), long);
    }

    #[test]
    fn the_loaded_model_follows_the_file_it_is_given() {
        let short = scratch("models-short").join(Quality::Short.model_file());
        let error = loaded(&short, &mut None).err().unwrap();
        assert!(error.contains("missing"), "{error}");
        assert_eq!(quality_of(&short), Quality::Short);
    }

    #[test]
    fn the_queue_reports_each_job() {
        let ctx = eframe::egui::Context::default();
        let mut jobs = StemJobs::new(scratch("missing.onnx"));
        assert!(!jobs.has_model());
        jobs.add(
            [Job::Separate {
                track: 7,
                file: scratch("x.wav"),
                targets: vec![scratch("t/ABC.fstem")],
                replaces: None,
            }],
            &ctx,
        );
        let start = std::time::Instant::now();
        let mut done = Vec::new();
        while done.is_empty() && start.elapsed().as_secs() < 10 {
            done.extend(jobs.poll());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(
            done.as_slice(),
            [Finished::Separated {
                track: 7,
                result: Err(_),
                refresh: false,
            }]
        ));
        assert!(!jobs.has_track(7));
    }

    #[allow(clippy::unnecessary_wraps, reason = "the signature of `Separate`")]
    fn panicking(
        _model: &Path,
        _separator: &mut Option<Separator>,
        _file: &Path,
        _targets: &[PathBuf],
        _progress: &mut dyn FnMut(f32),
        _cancel: &AtomicBool,
        _between: &mut dyn FnMut(&mut Separator),
    ) -> Result<PathBuf, String> {
        panic!("separation bug")
    }

    #[test]
    fn a_worker_that_panics_lets_the_next_job_start_a_new_one() {
        let ctx = eframe::egui::Context::default();
        let mut jobs = StemJobs::new(scratch("missing.onnx"));
        jobs.stand_in(panicking);
        let job = |track| Job::Separate {
            track,
            file: scratch("x.wav"),
            targets: vec![scratch("p/ABC.fstem")],
            replaces: None,
        };
        jobs.add([job(1)], &ctx);
        let start = std::time::Instant::now();
        while !jobs.is_idle() && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(jobs.is_idle(), "the dead worker does not hold the queue");
        jobs.stand_in(stand_in);
        jobs.add([job(2)], &ctx);
        let mut done = Vec::new();
        while done.is_empty() && start.elapsed().as_secs() < 20 {
            done.extend(jobs.poll());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(
            done.as_slice(),
            [Finished::Separated { track: 2, .. }]
        ));
    }

    #[test]
    fn a_track_becomes_a_stem_file() {
        let Some(model) = fades_formats::env::var_os("FADES_STEM_MODEL") else {
            return;
        };
        let rate = 44_100;
        let samples: Vec<f32> = (0..rate * 3)
            .flat_map(|i| {
                let x = 0.3 * (std::f32::consts::TAU * 110.0 * i as f32 / rate as f32).sin();
                [x, x]
            })
            .collect();
        let wav = scratch("tone.wav");
        write_wav(&wav, rate, &samples);
        let target = scratch("store/001/ABC.fstem");
        let mut steps = Vec::new();
        let made = separate(
            Path::new(&model),
            &mut None,
            &wav,
            std::slice::from_ref(&target),
            &mut |f| steps.push(f),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(made, target);
        assert!(steps.windows(2).all(|w| w[0] <= w[1]));
        assert!((steps.last().unwrap() - 1.0).abs() < 1e-6);
        let header = fades_formats::bstem::header(&std::fs::read(&target).unwrap()).unwrap();
        assert_eq!(header.stems, fades_encode::generated_stems());
        assert_eq!(fades_decode::decode_stems(&target).unwrap().len(), 4);
    }

    fn write_wav(path: &Path, rate: u32, stereo: &[f32]) {
        let data: Vec<u8> = stereo
            .iter()
            .flat_map(|s| ((s * 32_767.0) as i16).to_le_bytes())
            .collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        std::fs::write(path, wav).unwrap();
    }
}

mod live;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};

use fades_engine::{GrowingStems, Track};
use fades_separate::{Progressive, Separator};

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
    model: PathBuf,
    separate: Separate,
    jobs: Arc<Mutex<VecDeque<Job>>>,
    live: Arc<Mutex<LiveShared>>,
    progress: Arc<Mutex<Option<Progress>>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    done_tx: Sender<Finished>,
    done: Receiver<Finished>,
    /// The mix each deck last started realtime stems for (once per load).
    tried: HashMap<usize, Weak<Track>>,
}

impl std::fmt::Debug for StemJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StemJobs")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl StemJobs {
    pub fn new(model: PathBuf) -> Self {
        let (done_tx, done) = mpsc::channel();
        Self {
            model,
            separate,
            jobs: Arc::default(),
            live: Arc::default(),
            progress: Arc::default(),
            cancel: Arc::default(),
            running: Arc::default(),
            done_tx,
            done,
            tried: HashMap::new(),
        }
    }

    pub fn model(&self) -> &Path {
        &self.model
    }

    /// Queued jobs separate with `separate` instead of the model.
    #[cfg(test)]
    pub fn stand_in(&mut self, separate: Separate) {
        self.separate = separate;
    }

    pub fn has_model(&self) -> bool {
        self.model.is_file()
    }

    pub fn add(&mut self, jobs: impl IntoIterator<Item = Job>, wake: &eframe::egui::Context) {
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
        let growing = self.live.lock().ok()?.start(request);
        self.wake_worker(wake);
        Some(growing)
    }

    /// Realtime stems were started (or tried) for this load of the deck.
    pub fn mark_tried(&mut self, deck: usize, mix: &Arc<Track>) {
        self.tried.insert(deck, Arc::downgrade(mix));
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
    pub fn live_growing(&self, deck: usize) -> Option<Arc<GrowingStems>> {
        self.live.lock().ok()?.growing(deck)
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
            model: self.model.clone(),
            separate: self.separate,
            jobs: Arc::clone(&self.jobs),
            live: Arc::clone(&self.live),
            progress: Arc::clone(&self.progress),
            cancel: Arc::clone(&self.cancel),
            running: Arc::clone(&self.running),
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
    model: PathBuf,
    separate: Separate,
    jobs: Arc<Mutex<VecDeque<Job>>>,
    live: Arc<Mutex<LiveShared>>,
    progress: Arc<Mutex<Option<Progress>>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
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
        let mut separator = None;
        let mut live = LiveWorker::default();
        loop {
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
        match loaded(&self.model, separator) {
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

    fn set(&self, label: &str, done: f32, track: Option<i64>) {
        if let Ok(mut p) = self.progress.lock() {
            *p = Some(Progress {
                label: label.to_string(),
                done,
                track,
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
                self.set("Downloading the stem model", 0.0, None);
                let result = fades_separate::download(
                    &model_url(),
                    &path,
                    &mut |got, total| {
                        self.set(
                            "Downloading the stem model",
                            got as f32 / total.max(1) as f32,
                            None,
                        );
                    },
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
                    &self.model,
                    separator,
                    &file,
                    &targets,
                    &mut |f| self.set("Generating stems", f, Some(track)),
                    &self.cancel,
                    &mut |sep| while self.serve(live, sep) {},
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

/// Where the separation model is published.
pub fn model_url() -> String {
    crate::support::model_download(fades_separate::MODEL_FILE)
}

/// The separator, loaded on first use.
fn loaded<'a>(
    model: &Path,
    separator: &'a mut Option<Separator>,
) -> Result<&'a mut Separator, String> {
    if separator.is_none() {
        if !fades_separate::verify(model) {
            return Err("the stem model is missing or damaged".into());
        }
        *separator = Some(Separator::load(model).map_err(|e| e.to_string())?);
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
    let mut job = Progressive::new(Arc::clone(&track));
    let windows = job.windows();
    for k in 0..windows {
        between(sep);
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        sep.run(&mut job, k).map_err(|e| text(&e))?;
        progress(0.9 * (k + 1) as f32 / windows as f32);
    }
    let stems = job.stems(0..track.frames());
    drop(job);
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    save(file, track.sample_rate(), &stems, targets, &mut |f| {
        progress(0.9 + 0.1 * f);
    })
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
    save(file, track.sample_rate(), &stems, targets, progress)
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
/// `targets` that can be written, recording this build's separation.
fn save(
    file: &Path,
    rate: u32,
    stems: &[Vec<f32>; fades_engine::STEMS],
    targets: &[PathBuf],
    progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let temp = std::env::temp_dir()
        .join(format!("fades-stems-{}", std::process::id()))
        .join(format!("{name}.{}", fades_formats::bstem::EXTENSION));
    std::fs::create_dir_all(temp.parent().expect("has a folder")).map_err(|e| text(&e))?;
    fades_encode::write(
        &temp,
        rate,
        std::array::from_fn(|k| stems[k].as_slice()),
        &fades_separate::separation(),
        progress,
    )
    .map_err(|e| text(&e))?;
    store_first(&temp, targets).map_err(|e| text(&e))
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

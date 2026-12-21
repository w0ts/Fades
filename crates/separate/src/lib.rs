pub mod beats;
mod busy;
mod chunks;
pub mod coreml;
pub mod device;
pub mod embed;
mod host;
mod model;
mod pipeline;
mod plan;
mod prep;
pub mod probe;
mod progressive;
mod qos_ffi;
mod quality;
mod runtime;
mod spectral;
mod threads;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fades_decode::Track;
use ort::environment::Environment;
use ort::ep::{self, ExecutionProviderDispatch};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

pub use busy::{busy_ns, note_window, on_gpu as busy_on_gpu, stem_speed};
pub use chunks::{OVERLAP, OverlapAdd, SEGMENT, segments, weight};
pub use device::{Device, Gpu};
pub use host::{Window, finish, prepare};
pub use model::{Download, download, fetch, matches, model_file, model_size, stem_model, verify};
pub use pipeline::{Failure, Raw};
pub use plan::Overlap;
pub use prep::set_phase_hook;
pub use progressive::Progressive;
pub use quality::{
    BEST_MIN_MEMORY, Preference, Quality, choose, preference, quality, resolve, set_preference,
};
pub use runtime::{MIN_MACOS, supported};
use spectral::BINS;
pub use spectral::Spectral;
pub use threads::{
    Cores, Qos, cores, for_device as threads_for_device, for_device_audio as threads_for_audio,
    lower_current_priority, lower_for_helper, lower_for_model, lower_for_stems,
    plan as thread_plan, plan_for_audio as thread_plan_for_audio,
};

pub const STEMS: usize = 4;
pub const MODEL_RATE: u32 = 44_100;

/// The version of the separation, recorded in every stem file it makes so
/// that stems made by an earlier one are separated again. Raise it whenever
/// what comes out changes: the model or its export, the spectra around it
/// (`spectral`), the windows and their overlap (`chunks`, `progressive`),
/// or anything done to the stems after. The model file itself is recorded
/// too (its SHA-256), so a new model alone needs no raise.
///
/// 1: the network without its spectral parts (`model_file`), the spectra
/// in `spectral`. Stem files from before carry no version: they read as
/// version 0.
pub const SEPARATION: u32 = 1;

/// What a separation on the model of `quality` records in the stem files it
/// makes. The two models record different hashes, so stems made by one are
/// separated again when the other is chosen.
pub fn separation_for(quality: Quality) -> fades_formats::bstem::Separation {
    fades_formats::bstem::Separation {
        version: SEPARATION,
        model: quality.model_sha256().to_owned(),
    }
}

/// What the separation the app would start now records in the stem files.
pub fn separation() -> fades_formats::bstem::Separation {
    separation_for(quality())
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("separation model: {0}")]
    Model(#[from] ort::Error),
    #[error("model download failed: {0}")]
    Download(String),
    #[error("the downloaded model does not match its checksum")]
    Checksum,
    #[error("cancelled")]
    Cancelled,
    #[error("generating stems needs macOS {}.{} or later", MIN_MACOS.0, MIN_MACOS.1)]
    Unsupported,
    #[error("the windows of the job are not the model's")]
    Mismatch,
    #[error("separation runtime: {0}")]
    Runtime(String),
    /// Not a failure: the system allows too little more memory for the
    /// next window now. The job waits and asks again.
    #[error("the system allows only {} MiB more memory", .0 >> 20)]
    MemoryLow(u64),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn environment() -> Result<Environment, Error> {
    static ENV: Mutex<Option<Environment>> = Mutex::new(None);
    let mut env = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if env.is_none() {
        *env = Some(runtime::builder()?.with_name("fades").build()?);
    }
    Ok(env.clone().expect("set above"))
}

#[derive(Debug)]
pub struct Separator {
    /// None only while a session is being replaced (`set_threads`): two
    /// sessions never live at once, they would double the memory.
    session: Option<Session>,
    path: PathBuf,
    options: Options,
    quality: Quality,
    gpu: Gpu,
    /// The provider name of the graphics processor this system would use.
    gpu_name: &'static str,
    spectral: Spectral,
    /// The short model on Core ML directly, when it was asked for and
    /// everything allowed it (`coreml::choose`); the processor's session
    /// is then built only if it fails.
    coreml: Option<coreml::Backend>,
    /// The windows wait for memory (`coreml::hold`).
    waiting: bool,
}

/// How a separator is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Processor threads: for the model on the processor, and for the
    /// spectra around it on any device.
    pub threads: usize,
    /// Whether to try the graphics processor first.
    pub gpu: bool,
    /// The model the file holds, and so the windows it is run on.
    pub quality: Quality,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            threads: threads::for_device(false),
            gpu: true,
            quality: quality(),
        }
    }
}

/// Threads for separating on the processor: half the cores, at least one,
/// so the rest of the machine (and the audio) keeps its share.
pub fn cpu_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1))
}

/// The processor, with its memory arena off: as fast, and about half the
/// resident memory.
fn cpu_provider() -> ExecutionProviderDispatch {
    ep::CPU::default().with_arena_allocator(false).build()
}

/// Core ML on the graphics processor, as an ML program; it compiles the
/// model once (about 25 s) and keeps the result next to the model file.
#[cfg(target_os = "macos")]
fn gpu_provider(model: &Path) -> Option<(&'static str, ExecutionProviderDispatch)> {
    use ort::ep::ExecutionProvider;
    use ort::ep::coreml::{ComputeUnits, ModelFormat};
    if !ep::CoreML::is_available().unwrap_or(false) {
        return None;
    }
    let mut coreml = ep::CoreML::default()
        .with_model_format(ModelFormat::MLProgram)
        .with_compute_units(ComputeUnits::CPUAndGPU)
        .with_static_input_shapes(true);
    let cache = model.with_file_name("coreml-cache");
    if std::fs::create_dir_all(&cache).is_ok() {
        coreml = coreml.with_model_cache_dir(cache.display());
    }
    Some(("CoreML", coreml.build().error_on_failure()))
}

/// `DirectML`, when the runtime library shipped has it.
#[cfg(windows)]
fn gpu_provider(_model: &Path) -> Option<(&'static str, ExecutionProviderDispatch)> {
    use ort::ep::ExecutionProvider;
    ep::DirectML::is_available().unwrap_or(false).then(|| {
        (
            "DirectML",
            ep::DirectML::default().build().error_on_failure(),
        )
    })
}

/// CUDA, when the runtime library shipped has it.
#[cfg(all(unix, not(target_os = "macos")))]
fn gpu_provider(_model: &Path) -> Option<(&'static str, ExecutionProviderDispatch)> {
    use ort::ep::ExecutionProvider;
    ep::CUDA::is_available()
        .unwrap_or(false)
        .then(|| ("CUDA", ep::CUDA::default().build().error_on_failure()))
}

/// The processor's sessions run the graph as it is: the optimiser's copies of
/// the weights took the peak from 1.7 to 2.7 GB with no gain in speed
/// (measured on the Mac, 2026-12-07).
const CPU_LEVEL: GraphOptimizationLevel = GraphOptimizationLevel::Disable;

fn session(
    path: &Path,
    threads: usize,
    (provider, level): (ExecutionProviderDispatch, GraphOptimizationLevel),
) -> Result<Session, Error> {
    let env = environment()?;
    let mut builder = Session::builder(&env)?
        .with_optimization_level(level)
        .map_err(ort::Error::from)?
        .with_intra_threads(threads)
        .map_err(ort::Error::from)?
        .with_inter_threads(1)
        .map_err(ort::Error::from)?
        .with_intra_op_spinning(false)
        .map_err(ort::Error::from)?
        .with_memory_pattern(false)
        .map_err(ort::Error::from)?
        .with_execution_providers([provider])
        .map_err(ort::Error::from)?;
    // DirectML's own graph fusion gets the stem model wrong (its stems matched
    // the processor's at -84 dB; without it at 77 dB, still 11 times faster
    // than the processor: RTX 3080, runtime 1.23.0, 2026-12-21). Only
    // DirectML reads the entry.
    #[cfg(windows)]
    {
        builder = builder
            .with_config_entry("ep.dml.disable_graph_fusion", "1")
            .map_err(ort::Error::from)?;
    }
    // The runtime's threads run below the audio's and the screen's on iOS
    // (the processor's windows took the audio's cores). Elsewhere the runtime
    // starts its own.
    #[cfg(target_os = "ios")]
    {
        builder = builder
            .with_thread_manager(threads::LowPriorityThreads)
            .map_err(ort::Error::from)?;
    }
    Ok(builder.commit_from_file(path)?)
}

/// The processor's session in `slot`, built when it is not there (after a
/// change of threads that failed half way, or a fallback from the graphics
/// processor).
fn ensure<'a>(
    slot: &'a mut Option<Session>,
    path: &Path,
    threads: usize,
) -> Result<&'a mut Session, Error> {
    if slot.is_none() {
        *slot = Some(session(path, threads, (cpu_provider(), CPU_LEVEL))?);
    }
    Ok(slot.as_mut().expect("built above"))
}

/// What the check of the graphics processor left.
enum Checked {
    Gpu(Session),
    /// The processor's session, and why the graphics processor is not used.
    Cpu(Session, String),
}

/// The model's output for one planar window (`[stem][channel][segment]`).
fn run_model(
    session: &mut Session,
    spectral: &Spectral,
    planar: Vec<f32>,
) -> Result<Vec<f32>, Error> {
    let spec = spectral.spectrum(&planar);
    let geometry = spectral.geometry();
    let mix = Tensor::from_array(([1usize, 2, geometry.segment], planar))?;
    let spec = Tensor::from_array(([1usize, 4, BINS, geometry.frames()], spec))?;
    let phase = prep::Phase::begin("stems model");
    let outputs = session.run(ort::inputs!["mix" => mix, "spec" => spec])?;
    drop(phase);
    let (_, spectra) = outputs["spec_stems"].try_extract_tensor::<f32>()?;
    let (_, wave) = outputs["wave_stems"].try_extract_tensor::<f32>()?;
    let mut stems = wave.to_vec();
    spectral.add_inverse(spectra, &mut stems);
    Ok(stems)
}

impl Separator {
    /// The graphics processor when it is there and gives the processor's
    /// result on a check window, else the processor (half the cores).
    pub fn load(path: &Path) -> Result<Self, Error> {
        Self::load_with(path, Options::default())
    }

    pub fn load_with(path: &Path, options: Options) -> Result<Self, Error> {
        // The runtime must be told where its library is before anything asks
        // it a question (such as which graphics processor it has): asked
        // first, it looks for the library by name only and fails in an
        // installed app.
        environment()?;
        let spectral = Spectral::with_geometry(options.threads, options.quality.geometry());
        if let Some(backend) = coreml::Backend::open(path, options.quality) {
            return Ok(Self {
                session: None,
                path: path.to_path_buf(),
                options,
                quality: options.quality,
                gpu: Gpu::Missing,
                gpu_name: "",
                spectral,
                coreml: Some(backend),
                waiting: false,
            });
        }
        let provider = if options.gpu {
            gpu_provider(path)
        } else {
            None
        };
        let Some((name, provider)) = provider else {
            return Ok(Self {
                session: Some(session(path, options.threads, (cpu_provider(), CPU_LEVEL))?),
                path: path.to_path_buf(),
                options,
                quality: options.quality,
                gpu: Gpu::Missing,
                gpu_name: "",
                spectral,
                coreml: None,
                waiting: false,
            });
        };
        let (session, gpu) = match Self::checked_gpu(path, options.threads, provider, &spectral)? {
            Checked::Gpu(session) => (session, Gpu::Verified),
            Checked::Cpu(session, why) => {
                log::warn!("stems: not using the graphics processor ({name}): {why}");
                (session, Gpu::Failed)
            }
        };
        Ok(Self {
            session: Some(session),
            path: path.to_path_buf(),
            options,
            quality: options.quality,
            gpu,
            gpu_name: name,
            spectral,
            coreml: None,
            waiting: false,
        })
    }

    /// Loads the model on the graphics processor and checks it against the
    /// processor on a check window.
    fn checked_gpu(
        path: &Path,
        threads: usize,
        provider: ExecutionProviderDispatch,
        spectral: &Spectral,
    ) -> Result<Checked, Error> {
        let mut gpu = match session(path, threads, (provider, GraphOptimizationLevel::All)) {
            Ok(s) => s,
            Err(e) => {
                let cpu = session(path, threads, (cpu_provider(), CPU_LEVEL))?;
                return Ok(Checked::Cpu(cpu, e.to_string()));
            }
        };
        let mut cpu = session(path, threads, (cpu_provider(), CPU_LEVEL))?;
        let window = device::check_window(spectral.geometry().segment);
        let on_cpu = run_model(&mut cpu, spectral, window.clone())?;
        let on_gpu = match run_model(&mut gpu, spectral, window) {
            Ok(out) => out,
            Err(e) => return Ok(Checked::Cpu(cpu, e.to_string())),
        };
        let db = device::match_db(&on_cpu, &on_gpu);
        Ok(match device::verdict(&on_cpu, &on_gpu) {
            Gpu::Verified => {
                log::info!("stems: the graphics processor matches the processor ({db:.0} dB)");
                Checked::Gpu(gpu)
            }
            Gpu::Missing | Gpu::Failed => Checked::Cpu(
                cpu,
                format!("its result differs from the processor's ({db:.1} dB)"),
            ),
        })
    }

    /// The model this separator runs, and so the windows its jobs need.
    pub fn quality(&self) -> Quality {
        self.quality
    }

    /// Where the next window runs.
    pub fn device(&self) -> Device {
        if self.coreml.is_some() {
            return Device::Gpu("Core ML");
        }
        device::choose(self.gpu, self.gpu_name, self.options.threads)
    }

    /// The stems of one planar window; a failed or unusable run on the
    /// graphics processor is run again on the processor, which then does
    /// the rest.
    fn model(&mut self, planar: Vec<f32>) -> Result<Vec<f32>, Error> {
        let _busy = busy::Span::start(matches!(self.device(), Device::Gpu(_)));
        self.model_run(planar)
    }

    fn model_run(&mut self, planar: Vec<f32>) -> Result<Vec<f32>, Error> {
        if self.coreml.is_some()
            && let Some(stems) = self.coreml_window(&planar)?
        {
            return Ok(stems);
        }
        if !matches!(self.device(), Device::Gpu(_)) {
            self.room_for_session()?;
            let session = ensure(&mut self.session, &self.path, self.options.threads)?;
            return run_model(session, &self.spectral, planar);
        }
        self.room_for_session()?;
        let session = ensure(&mut self.session, &self.path, self.options.threads)?;
        let why = match run_model(session, &self.spectral, planar.clone()) {
            Ok(stems) if device::is_finite(&stems) => return Ok(stems),
            Ok(_) => "it returned values that are not numbers".to_string(),
            Err(e) => e.to_string(),
        };
        log::warn!(
            "stems: the graphics processor ({}) failed, using the processor from now on: {why}",
            self.gpu_name
        );
        self.session = None;
        self.gpu = Gpu::Failed;
        self.room_for_session()?;
        let session = ensure(&mut self.session, &self.path, self.options.threads)?;
        run_model(session, &self.spectral, planar)
    }

    /// Fails with `Error::MemoryLow` when the processor's session has to be
    /// built (it is not there) and the system allows too little more for it.
    fn room_for_session(&self) -> Result<(), Error> {
        if self.session.is_some() {
            return Ok(());
        }
        match coreml::lacks_for_processor(coreml::LIMITED, probe::available()) {
            Some(left) => Err(Error::MemoryLow(left)),
            None => Ok(()),
        }
    }

    /// The window on Core ML. `None`: Core ML failed and is given up, the
    /// processor's session takes this window and the rest (when memory
    /// allows it, `room_for_session`). When the memory is tight the window
    /// waits (`Error::MemoryLow`) with the model kept: memory that goes
    /// back to normal (a burst of another part of the app) must not cost
    /// the job.
    fn coreml_window(&mut self, planar: &[f32]) -> Result<Option<Vec<f32>>, Error> {
        self.coreml_gate()?;
        let backend = self.coreml.as_mut().expect("checked by the caller");
        match backend.run(&self.spectral, planar) {
            Ok(stems) => Ok(Some(stems)),
            Err(why) => {
                self.give_up_core_ml(&why);
                Ok(None)
            }
        }
    }

    /// Whether the windows run on Core ML directly, so the processor's
    /// steps of one window can run beside the model's run of the next
    /// (`predict`, `host`).
    pub fn overlaps(&self) -> bool {
        self.coreml.is_some()
    }

    /// The spectra of this separator's windows, on its threads.
    pub fn spectral(&self) -> &Spectral {
        &self.spectral
    }

    /// The model's raw output for a prepared window, into `raw` (its memory
    /// kept). On Core ML only: a failure of the backend is told as
    /// `Failure::Backend` and the caller gives Core ML up
    /// (`give_up_core_ml`), the window is then run on the processor.
    pub fn predict(&mut self, window: &Window, raw: &mut Raw) -> Result<(), Failure> {
        self.predict_slices(&window.planar, &window.spec, raw)
    }

    fn predict_slices(
        &mut self,
        planar: &[f32],
        spec: &[f32],
        raw: &mut Raw,
    ) -> Result<(), Failure> {
        self.coreml_gate().map_err(Failure::Fatal)?;
        let geometry = self.spectral.geometry();
        let Some(backend) = self.coreml.as_mut() else {
            return Err(Failure::Backend("Core ML is not there any more".into()));
        };
        let _busy = busy::Span::start(true);
        backend
            .predict_into(geometry, planar, spec, raw)
            .map_err(Failure::Backend)
    }

    /// Core ML failed (`why`): the processor runs the windows from now on.
    pub fn give_up_core_ml(&mut self, why: &str) {
        log::warn!("realtime stems: Core ML given up, using the processor from now on: {why}");
        self.coreml = None;
    }

    /// `Error::MemoryLow` when the windows have to wait (`coreml::hold`).
    fn coreml_gate(&mut self) -> Result<(), Error> {
        let available = probe::available();
        if coreml::hold(coreml::LIMITED, available, self.waiting) {
            let left = available.unwrap_or_default();
            if !self.waiting {
                log::warn!(
                    "realtime stems: waiting, memory is tight ({} MiB left), Core ML is kept",
                    left >> 20
                );
            }
            self.waiting = true;
            return Err(Error::MemoryLow(left));
        }
        if std::mem::take(&mut self.waiting) {
            log::info!(
                "realtime stems: memory is back ({} MiB left), going on with Core ML",
                available.unwrap_or_default() >> 20
            );
        }
        Ok(())
    }

    /// Changes the threads the next windows run on. The processor's session
    /// is built again (the runtime's pool has a fixed size), after the old
    /// one is freed, so the memory never doubles; the graphics processor's
    /// only changes the spectra. Nothing happens when the count is the same.
    pub fn set_threads(&mut self, threads: usize) -> Result<(), Error> {
        let threads = threads.max(1);
        if threads == self.options.threads {
            return Ok(());
        }
        let on_gpu = matches!(self.device(), Device::Gpu(_));
        self.options.threads = threads;
        self.spectral = Spectral::with_geometry(threads, self.spectral.geometry());
        if !on_gpu {
            self.session = None;
            ensure(&mut self.session, &self.path, threads)?;
        }
        Ok(())
    }

    /// The threads the processor's windows run on.
    pub fn threads(&self) -> usize {
        self.options.threads
    }

    /// Separates window `k` of `job`.
    pub fn run(&mut self, job: &mut Progressive, k: usize) -> Result<(), Error> {
        if job.quality() != self.quality {
            return Err(Error::Mismatch);
        }
        let stems = self.model(job.input(k))?;
        job.add(k, &stems);
        Ok(())
    }

    /// Windows `windows` of `job`, in that order, as `run` does one by one
    /// (`before` runs ahead of each, `progress` gets how many are in the
    /// job). On Core ML the host work (spectrum of the next window, sound of
    /// the one before) runs on a helper thread behind the model's call, with
    /// the same stems as one by one; the rest runs one by one.
    pub fn run_windows(
        &mut self,
        job: &mut Progressive,
        windows: &[usize],
        cancel: &AtomicBool,
        before: &mut dyn FnMut(&mut Separator),
        progress: &mut dyn FnMut(usize),
    ) -> Result<(), Error> {
        if job.quality() != self.quality {
            return Err(Error::Mismatch);
        }
        let mut done = 0;
        if self.coreml.is_some() {
            done = self.pipelined(job, windows, cancel, before, progress)?;
        }
        for (i, &k) in windows.iter().enumerate().skip(done) {
            before(self);
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            self.run(job, k)?;
            progress(i + 1);
        }
        Ok(())
    }

    /// The windows on Core ML with the host work behind it: how many got in
    /// (all, or those before Core ML was given up).
    fn pipelined(
        &mut self,
        job: &mut Progressive,
        windows: &[usize],
        cancel: &AtomicBool,
        before: &mut dyn FnMut(&mut Separator),
        progress: &mut dyn FnMut(usize),
    ) -> Result<usize, Error> {
        use pipeline::Hooks;
        // Its own spectra, on one thread: the helper is the only extra thread.
        let spectral = Spectral::with_geometry(1, self.quality.geometry());
        let mut predict =
            |sep: &mut Separator, planar: &[f32], spec: &[f32]| -> Result<Raw, Failure> {
                let mut raw = Raw::default();
                sep.predict_slices(planar, spec, &mut raw)?;
                Ok(raw)
            };
        let mut hooks = Hooks {
            before,
            predict: &mut predict,
            progress,
            cancel,
        };
        match pipeline::run(self, job, windows, &spectral, &mut hooks) {
            Ok(()) => Ok(windows.len()),
            Err(pipeline::Stopped {
                done,
                why: Failure::Backend(why),
            }) => {
                self.give_up_core_ml(&why);
                Ok(done)
            }
            Err(pipeline::Stopped {
                why: Failure::Fatal(e),
                ..
            }) => Err(e),
        }
    }

    pub fn separate(
        &mut self,
        mix: &[f32],
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<[Vec<f32>; STEMS], Error> {
        let frames = mix.len() / 2;
        let geometry = self.quality.geometry();
        let segment = geometry.segment;
        let parts = geometry.segments(frames);
        let mut sum = OverlapAdd::with_geometry(geometry, STEMS, 2, frames);
        for (n, seg) in parts.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let mut planar = vec![0.0f32; 2 * segment];
            for i in 0..seg.len() {
                planar[i] = mix[(seg.start + i) * 2];
                planar[segment + i] = mix[(seg.start + i) * 2 + 1];
            }
            let stems = self.model(planar)?;
            sum.add(seg, |t, c, i| stems[(t * 2 + c) * segment + i]);
            progress((n + 1) as f32 / parts.len() as f32);
        }
        let tracks = sum.finish();
        Ok(tracks.try_into().expect("STEMS tracks"))
    }

    /// The four stems of a whole track, at its rate.
    pub fn separate_track(
        &mut self,
        track: &Track,
        progress: &mut dyn FnMut(f32),
        cancel: &AtomicBool,
    ) -> Result<[Vec<f32>; STEMS], Error> {
        let mut job = Progressive::new(Arc::new(track.clone()), self.quality);
        let windows = job.windows();
        let order: Vec<usize> = (0..windows).collect();
        self.run_windows(&mut job, &order, cancel, &mut |_| {}, &mut |n| {
            progress(n as f32 / windows as f32);
        })?;
        Ok(job.into_stems())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_memory_wait_says_how_much_is_left() {
        assert_eq!(
            Error::MemoryLow(314 << 20).to_string(),
            "the system allows only 314 MiB more memory"
        );
    }

    #[test]
    fn separates_with_the_real_model() {
        let Some(path) = fades_formats::env::var_os("FADES_STEM_MODEL") else {
            return;
        };
        let mut sep = Separator::load(Path::new(&path)).unwrap();
        let frames = 3 * MODEL_RATE as usize;
        let mix: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let x = 0.4 * (std::f32::consts::TAU * 55.0 * i as f32 / 44_100.0).sin();
                [x, x]
            })
            .collect();
        let stems = sep
            .separate(&mix, &mut |_| {}, &AtomicBool::new(false))
            .unwrap();
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        assert!(stems.iter().all(|s| s.len() == mix.len()));
        assert!(
            rms(&stems[1]) > rms(&stems[3]),
            "bass {} vocals {}",
            rms(&stems[1]),
            rms(&stems[3])
        );
    }

    /// Opt-in (`FADES_STEM_MODEL`): the threads change between windows, the
    /// same count asks for nothing, and the stems stay the same ones.
    #[test]
    fn the_threads_change_between_windows() {
        let Some(path) = fades_formats::env::var_os("FADES_STEM_MODEL") else {
            return;
        };
        let path = Path::new(&path);
        let quality = Quality::of_file(path).unwrap_or(Quality::Long);
        let options = Options {
            threads: 1,
            gpu: false,
            quality,
        };
        let mut sep = Separator::load_with(path, options).unwrap();
        let frames = 2 * MODEL_RATE as usize;
        let mix: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let x = 0.4 * (std::f32::consts::TAU * 220.0 * i as f32 / 44_100.0).sin();
                [x, 0.5 * x]
            })
            .collect();
        let track = Track::from_stereo(MODEL_RATE, mix);
        let run = |sep: &mut Separator| {
            sep.separate_track(&track, &mut |_| {}, &AtomicBool::new(false))
                .unwrap()
        };
        let one = run(&mut sep);
        sep.set_threads(2).unwrap();
        assert_eq!(sep.threads(), 2);
        let two = run(&mut sep);
        sep.set_threads(2).unwrap();
        sep.set_threads(0).unwrap();
        assert_eq!(sep.threads(), 1, "never fewer than one");
        for (a, b) in one.iter().zip(&two) {
            let worst = a
                .iter()
                .zip(b)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0, f32::max);
            assert!(worst < 1e-3, "the stems moved by {worst}");
        }
    }

    /// Opt-in (`FADES_STEM_MODEL=<…/htdemucs_core_171990.onnx>`, the compiled
    /// package beside it; Mac, best with an optimised test build): the same
    /// windows on Core ML one by one and with the host work behind the
    /// model: the stems must be the same bits, and the milliseconds a window
    /// are printed.
    #[test]
    #[ignore = "needs the short model and its Core ML package (FADES_STEM_MODEL)"]
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn core_ml_windows_one_by_one_and_pipelined_are_the_same_bits() {
        let model = fades_formats::env::var_os("FADES_STEM_MODEL").expect("FADES_STEM_MODEL");
        coreml::request(true);
        let options = Options {
            threads: 2,
            gpu: false,
            quality: Quality::Short,
        };
        let mut sep = Separator::load_with(Path::new(&model), options).unwrap();
        assert_eq!(sep.device(), Device::Gpu("Core ML"), "Core ML not in use");
        let frames = 40 * MODEL_RATE as usize;
        let mix: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let t = i as f32 / MODEL_RATE as f32;
                let x = 0.3 * (std::f32::consts::TAU * 110.0 * t).sin()
                    + 0.1 * (std::f32::consts::TAU * 1500.0 * t * (1.0 + t / 80.0)).sin();
                [x, 0.8 * x + 0.05 * (t * 900.0).cos()]
            })
            .collect();
        let track = Arc::new(Track::from_stereo(MODEL_RATE, mix));
        let mut one_by_one = Progressive::new(Arc::clone(&track), Quality::Short);
        let n = one_by_one.windows();
        sep.run(&mut one_by_one, 0).unwrap(); // the model's first call is slow
        let started = std::time::Instant::now();
        for k in 1..n {
            sep.run(&mut one_by_one, k).unwrap();
        }
        let serial = started.elapsed();
        let mut piped = Progressive::new(Arc::clone(&track), Quality::Short);
        sep.run(&mut piped, 0).unwrap();
        let order: Vec<usize> = (1..n).collect();
        let started = std::time::Instant::now();
        sep.run_windows(
            &mut piped,
            &order,
            &AtomicBool::new(false),
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
        let pipelined = started.elapsed();
        let per = |d: std::time::Duration| d.as_secs_f64() * 1e3 / (n - 1) as f64;
        eprintln!(
            "core ml, {} windows: one by one {:.1} ms a window, pipelined {:.1} ms a window",
            n - 1,
            per(serial),
            per(pipelined)
        );
        let bits = |j: Progressive| -> Vec<u32> {
            j.into_stems()
                .iter()
                .flatten()
                .map(|v| v.to_bits())
                .collect()
        };
        assert!(bits(one_by_one) == bits(piped), "the stems differ");
    }

    /// Opt-in, on a system with a graphics processor:
    /// `FADES_STEM_MODEL=…/htdemucs_core.onnx [FADES_STEM_AUDIO=<a copy of
    /// a track>] cargo test -p fades-separate --lib -- --ignored graphics`
    #[test]
    #[ignore = "needs the model (FADES_STEM_MODEL) and a graphics processor"]
    fn the_graphics_processor_gives_the_processors_stems() {
        let model = fades_formats::env::var_os("FADES_STEM_MODEL").expect("FADES_STEM_MODEL");
        let model = Path::new(&model);
        let track = if let Some(file) = fades_formats::env::var_os("FADES_STEM_AUDIO") {
            let t = fades_decode::decode_file(Path::new(&file)).unwrap();
            let len = (20 * t.sample_rate() as usize * 2).min(t.samples().len());
            Track::from_stereo(t.sample_rate(), t.samples()[..len].to_vec())
        } else {
            let planar = device::check_window(SEGMENT);
            let (l, r) = planar.split_at(SEGMENT);
            let mix = l.iter().zip(r).flat_map(|(&a, &b)| [a, b]).collect();
            Track::from_stereo(MODEL_RATE, mix)
        };
        let separate = |gpu: bool| {
            let mut sep = Separator::load_with(
                model,
                Options {
                    threads: 4,
                    gpu,
                    quality: Quality::Long,
                },
            )
            .unwrap();
            let device = sep.device();
            let stems = sep
                .separate_track(&track, &mut |_| {}, &AtomicBool::new(false))
                .unwrap();
            (device, stems)
        };
        let (device, on_gpu) = separate(true);
        assert!(
            matches!(device, Device::Gpu(_)),
            "separated on the {device}"
        );
        let (_, on_cpu) = separate(false);
        for (t, (c, g)) in on_cpu.iter().zip(&on_gpu).enumerate() {
            eprintln!("stem {t}: {:.1} dB", device::match_db(c, g));
        }
        let all = device::match_db(&on_cpu.concat(), &on_gpu.concat());
        assert!(all > 60.0, "the stems differ: {all:.1} dB");
    }

    #[test]
    fn separated_stems_match_a_factory_stem_file() {
        let Some(model) = fades_formats::env::var_os("FADES_STEM_MODEL") else {
            return;
        };
        let Some(dir) = fades_formats::env::var_os("FADES_STEM_FILES") else {
            return;
        };
        let dir = std::path::Path::new(&dir);
        let Some(file) = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.to_string_lossy().ends_with(".stem.mp4"))
        }) else {
            return;
        };
        let mix = fades_decode::decode_file(&file).unwrap();
        let theirs = fades_decode::decode_stems(&file).unwrap();
        let len = (20 * mix.sample_rate() as usize * 2).min(mix.samples().len());
        let part = Track::from_stereo(mix.sample_rate(), mix.samples()[..len].to_vec());
        let ours = Separator::load(Path::new(&model))
            .unwrap()
            .separate_track(&part, &mut |_| {}, &AtomicBool::new(false))
            .unwrap();
        let corr = |a: &[f32], b: &[f32]| {
            let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            let n = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>().sqrt();
            dot / (n(a) * n(&b[..a.len()]) + 1e-9)
        };
        let drums = corr(&ours[0], &theirs[0].samples()[..len]);
        assert!(drums > 0.7, "drums {drums}");
        let sum: Vec<f32> = (0..len).map(|i| ours.iter().map(|s| s[i]).sum()).collect();
        let whole = corr(&sum, &mix.samples()[..len]);
        assert!(whole > 0.95, "sum {whole}");
    }
}

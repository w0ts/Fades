//! A diagnostic that measures what a Core ML separation costs in memory and
//! time on a real device (iOS stops an app by its footprint, and nothing of
//! this was ever measured there). It changes nothing of the product: it
//! builds its own session, runs synthetic windows, and writes its numbers to
//! the log with a `probe:` prefix. The app starts it only when the marker
//! file is there (`fades-app`'s `coreml_probe`).

mod footprint;
mod options;

use std::path::Path;
use std::time::{Duration, Instant};

use ort::ep;
use ort::ep::ExecutionProvider;
use ort::ep::coreml::{ComputeUnits, ModelFormat};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;

pub use footprint::{Footprint, available, cpu_time_ns, read as footprint};
pub use options::{Options, Units};

use crate::quality::Quality;
use crate::spectral::Spectral;
use crate::{Error, device, environment, run_model};

/// Physical memory under which the probe refuses (a 4 GB iPad froze when a
/// separation overshot), unless the marker says `force=1`.
const MIN_MEMORY: u64 = 6 << 30;
/// The probe stops when the system says it has less than this left.
const STOP_BELOW: u64 = 300 << 20;

const MIB: f64 = (1 << 20) as f64;

fn say(text: &str) {
    log::info!("probe: {text}");
    log::logger().flush();
}

fn mib(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / MIB)
}

fn memory() -> String {
    let mut text = footprint().map_or_else(
        || "footprint unreadable".to_owned(),
        |f| {
            format!(
                "footprint {} (peak {}, resident {})",
                mib(f.current),
                mib(f.peak),
                mib(f.resident)
            )
        },
    );
    if let Some(left) = available() {
        text = format!("{text}, system allows {} more", mib(left));
    }
    text
}

/// The device's physical memory; 0 where it cannot be asked.
pub fn physical_memory() -> u64 {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        objc2_foundation::NSProcessInfo::processInfo().physicalMemory()
    }
    #[cfg(not(any(target_os = "ios", target_os = "macos")))]
    {
        0
    }
}

/// Runs the probe described by the marker file's `text`, with the models in
/// `model_dir` and Core ML's compiled-model cache in `cache_dir`. Blocks
/// until done; the app calls it on a thread of its own. Never panics on bad
/// input: every refusal is a `probe:` line.
pub fn run(text: &str, model_dir: &Path, cache_dir: &Path) {
    match Options::parse(text) {
        Err(why) => say(&format!("refused, the marker is not understood: {why}")),
        Ok(options) => {
            say(&format!("starting {options:?}"));
            say(&format!("before: {}", memory()));
            match execute(&options, model_dir, cache_dir) {
                Ok(()) => say("done"),
                Err(why) => say(&format!("failed: {why}")),
            }
        }
    }
}

fn execute(options: &Options, model_dir: &Path, cache_dir: &Path) -> Result<(), String> {
    let physical = physical_memory();
    say(&format!("physical memory {}", mib(physical)));
    if !options.force && physical < MIN_MEMORY {
        return Err(
            "the device has under 6 GiB (or it is unknown); add force=1 to run anyway".into(),
        );
    }
    let path = model_dir.join(&options.model);
    if !path.is_file() {
        return Err(format!("the model is not downloaded: {}", path.display()));
    }
    let quality = Quality::of_file(&path)
        .ok_or_else(|| format!("not one of the app's models: {}", options.model))?;
    let spectral = Spectral::with_geometry(options.threads, quality.geometry());
    say("loading: the runtime, then the model (the app may be stopped here)");
    let started = Instant::now();
    let mut session = load(options, &path, cache_dir).map_err(|e| e.to_string())?;
    let loaded = started.elapsed();
    say(&format!(
        "loaded in {:.1} s: {}",
        loaded.as_secs_f64(),
        memory()
    ));
    let times = windows(options, &mut session, &spectral, quality.geometry().segment)?;
    summary(options, loaded, &times);
    Ok(())
}

fn load(options: &Options, path: &Path, cache_dir: &Path) -> Result<Session, Error> {
    let env = environment()?;
    let (provider, level) = match options.units {
        Units::OrtCpu => (
            ep::CPU::default().with_arena_allocator(false).build(),
            GraphOptimizationLevel::Disable,
        ),
        units => {
            if !ep::CoreML::is_available().unwrap_or(false) {
                return Err(Error::Runtime(
                    "this runtime has no Core ML provider".into(),
                ));
            }
            let compute = match units {
                Units::CpuOnly => ComputeUnits::CPUOnly,
                Units::All => ComputeUnits::All,
                _ => ComputeUnits::CPUAndGPU,
            };
            let mut coreml = ep::CoreML::default()
                .with_model_format(ModelFormat::MLProgram)
                .with_compute_units(compute)
                .with_static_input_shapes(true);
            std::fs::create_dir_all(cache_dir)?;
            coreml = coreml.with_model_cache_dir(cache_dir.display());
            (
                coreml.build().error_on_failure(),
                GraphOptimizationLevel::All,
            )
        }
    };
    let mut builder = Session::builder(&env)?
        .with_optimization_level(level)
        .map_err(ort::Error::from)?
        .with_intra_threads(options.threads)
        .map_err(ort::Error::from)?
        .with_inter_threads(1)
        .map_err(ort::Error::from)?
        .with_intra_op_spinning(false)
        .map_err(ort::Error::from)?
        .with_memory_pattern(false)
        .map_err(ort::Error::from)?
        .with_execution_providers([provider])
        .map_err(ort::Error::from)?;
    #[cfg(target_os = "ios")]
    {
        builder = builder
            .with_thread_manager(crate::threads::LowPriorityThreads)
            .map_err(ort::Error::from)?;
    }
    if options.from_memory {
        let bytes = std::fs::read(path)?;
        say(&format!(
            "model bytes read ({}): {}",
            mib(bytes.len() as u64),
            memory()
        ));
        Ok(builder.commit_from_memory(&bytes)?)
    } else {
        Ok(builder.commit_from_file(path)?)
    }
}

fn windows(
    options: &Options,
    session: &mut Session,
    spectral: &Spectral,
    segment: usize,
) -> Result<Vec<Duration>, String> {
    let mut times = Vec::new();
    for n in 1..=options.windows {
        if let Some(left) = available().filter(|left| *left < STOP_BELOW) {
            return Err(format!(
                "stopped before window {n}: the system allows only {} more",
                mib(left)
            ));
        }
        say(&format!("window {n} of {} starting", options.windows));
        let started = Instant::now();
        let stems = run_model(session, spectral, device::check_window(segment))
            .map_err(|e| format!("window {n}: {e}"))?;
        let took = started.elapsed();
        times.push(took);
        let finite = device::is_finite(&stems);
        say(&format!(
            "window {n}: {:.3} s, output {}: {}",
            took.as_secs_f64(),
            if finite { "numbers" } else { "NOT numbers" },
            memory()
        ));
    }
    Ok(times)
}

fn summary(options: &Options, loaded: Duration, times: &[Duration]) {
    let first = times.first().map_or(0.0, Duration::as_secs_f64);
    let rest = times.get(1..).unwrap_or_default();
    let mean = if rest.is_empty() {
        first
    } else {
        rest.iter().map(Duration::as_secs_f64).sum::<f64>() / rest.len() as f64
    };
    let peak = footprint().map_or_else(|| "unreadable".to_owned(), |f| mib(f.peak));
    say(&format!(
        "summary: model {}, units {}, from_memory {}, threads {}, load {:.1} s, first window {first:.3} s, later windows {mean:.3} s on average, footprint peak of the whole run {peak}, now {}",
        options.model,
        options.units.name(),
        options.from_memory,
        options.threads,
        loaded.as_secs_f64(),
        memory()
    ));
}

//! The short model run on Core ML directly (not through the ONNX runtime's
//! provider, which needs 3.5 GB and more): a compiled fp16 package
//! (`htdemucs_core_171990.mlmodelc`, made by `scripts/export_stem_model_coreml.py`)
//! in the models folder. Measured on the Mac: 0.04 s a window, under 1 GiB
//! footprint, 45 to 66 dB against the fp32 model.
//!
//! Nothing here is on by default. The app asks for it (`request`, when the
//! marker file `Documents/coreml-stems.txt` is there), the compiled model has
//! to exist, and on iOS the system has to allow at least `MIN_TO_LOAD` more
//! memory; any error gives the work back to the processor session.

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod ffi;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod layout;
pub mod settings;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::quality::Quality;

/// The marker's name in the app's `Documents` folder.
pub const MARKER: &str = "coreml-stems.txt";

/// The compiled model's folder name, next to the ONNX model.
pub const MODEL_DIR: &str = "htdemucs_core_171990.mlmodelc";

/// Memory the system must still allow (bytes) before the model is loaded
/// (iOS). The model and its windows measured 0.6 to 0.9 GiB on the Mac.
pub const MIN_TO_LOAD: u64 = 1536 << 20;

/// Under this much memory left the windows wait (the model stays loaded:
/// its own memory is already in the footprint, and a window adds only
/// about 20 MiB), the same line as `realtime_stems::MIN_AVAILABLE`. Measured
/// on the iPhone: another part of the app (Fades Sync taking in a list of
/// changes) took 1.4 GB for two seconds, 314 MiB were left, and the model
/// was given up for good.
pub const MIN_TO_KEEP: u64 = 700 << 20;

/// A waiting job goes on when the system allows this much again: above
/// `MIN_TO_KEEP`, so a figure that moves around the line does not make the
/// job start and stop again every window.
pub const MIN_TO_RESUME: u64 = 900 << 20;

static REQUESTED: AtomicBool = AtomicBool::new(false);

/// The app asks for Core ML (its marker file is there) or stops asking.
pub fn request(on: bool) {
    REQUESTED.store(on, Ordering::Relaxed);
}

/// Whether the app asked for Core ML.
pub fn requested() -> bool {
    REQUESTED.load(Ordering::Relaxed)
}

/// Whether the marker is in the app's `Documents` folder.
pub fn marker_present(documents: &Path) -> bool {
    documents.join(MARKER).is_file()
}

/// The compiled model that goes with the ONNX model at `onnx`.
pub fn compiled_path(onnx: &Path) -> PathBuf {
    onnx.with_file_name(MODEL_DIR)
}

/// What decides whether Core ML takes the windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inputs {
    pub requested: bool,
    pub quality: Quality,
    pub model_present: bool,
    /// A device that stops the app by its memory (iOS): it must say how
    /// much is left.
    pub limited: bool,
    pub available: Option<u64>,
}

/// Why Core ML is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    NotRequested,
    WrongModel,
    NoCompiledModel,
    MemoryUnknown,
    LowMemory(u64),
}

impl std::fmt::Display for Skip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRequested => f.write_str("not asked for"),
            Self::WrongModel => f.write_str("only the short model has a Core ML package"),
            Self::NoCompiledModel => write!(f, "{MODEL_DIR} is not in the models folder"),
            Self::MemoryUnknown => f.write_str("the system does not say how much memory is left"),
            Self::LowMemory(left) => write!(
                f,
                "the system allows only {} MiB more, {} MiB are needed",
                left >> 20,
                MIN_TO_LOAD >> 20
            ),
        }
    }
}

/// Whether Core ML takes the windows, or why not.
pub fn choose(i: Inputs) -> Result<(), Skip> {
    if !i.requested {
        return Err(Skip::NotRequested);
    }
    if i.quality != Quality::Short {
        return Err(Skip::WrongModel);
    }
    if !i.model_present {
        return Err(Skip::NoCompiledModel);
    }
    match (i.limited, i.available) {
        (true, None) => Err(Skip::MemoryUnknown),
        (true, Some(left)) if left < MIN_TO_LOAD => Err(Skip::LowMemory(left)),
        _ => Ok(()),
    }
}

/// Whether the windows wait for memory (a device that stops the app by its
/// memory only): under `MIN_TO_KEEP` left, and once waiting, until
/// `MIN_TO_RESUME` is left.
pub fn hold(limited: bool, available: Option<u64>, waiting: bool) -> bool {
    let line = if waiting { MIN_TO_RESUME } else { MIN_TO_KEEP };
    limited && available.is_some_and(|a| a < line)
}

/// The memory left (bytes) when it is too little to build the processor's
/// session (about 1.2 GB, so `MIN_TO_LOAD`, the line the model itself needs
/// to load): the work waits instead of building it.
pub fn lacks_for_processor(limited: bool, available: Option<u64>) -> Option<u64> {
    if !limited {
        return None;
    }
    available.filter(|a| *a < MIN_TO_LOAD)
}

/// Whether this system stops an app by its memory.
pub const LIMITED: bool = cfg!(target_os = "ios");

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use backend::Backend;

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub use none::Backend;

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
mod none {
    use std::path::Path;

    use crate::chunks::Geometry;
    use crate::pipeline::Raw;
    use crate::quality::Quality;
    use crate::spectral::Spectral;

    /// No Core ML here: never built.
    #[derive(Debug)]
    pub enum Backend {}

    impl Backend {
        pub fn open(_onnx: &Path, _quality: Quality) -> Option<Self> {
            None
        }

        pub fn run(&mut self, _spectral: &Spectral, _planar: &[f32]) -> Result<Vec<f32>, String> {
            match *self {}
        }

        pub fn predict(
            &mut self,
            _geometry: Geometry,
            _planar: &[f32],
            _spec: &[f32],
        ) -> Result<Raw, String> {
            match *self {}
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod backend {
    use std::path::Path;
    use std::time::Instant;

    use super::settings::{self, Units};
    use super::{Inputs, LIMITED, choose, compiled_path, ffi, requested};
    use crate::chunks::Geometry;
    use crate::device::is_finite;
    use crate::pipeline::Raw;
    use crate::probe::{available, footprint};
    use crate::quality::Quality;
    use crate::spectral::{BINS, Spectral};

    /// The windows after which every one is logged; later ones every
    /// `LOG_EVERY`th.
    const LOG_FIRST: u64 = 5;
    const LOG_EVERY: u64 = 20;

    /// The loaded model and its count of windows.
    #[derive(Debug)]
    pub struct Backend {
        model: ffi::Model,
        units: Units,
        windows: u64,
    }

    fn memory() -> String {
        let mut text = footprint().map_or_else(
            || "footprint unreadable".to_owned(),
            |f| {
                format!(
                    "footprint {} MiB (peak {} MiB)",
                    f.current >> 20,
                    f.peak >> 20
                )
            },
        );
        if let Some(left) = available() {
            text = format!("{text}, system allows {} MiB more", left >> 20);
        }
        text
    }

    impl Backend {
        /// Loads the compiled model next to `onnx` when everything allows
        /// it (`choose`); logs why when it does not or cannot.
        pub fn open(onnx: &Path, quality: Quality) -> Option<Self> {
            let compiled = compiled_path(onnx);
            let inputs = Inputs {
                requested: requested(),
                quality,
                model_present: compiled.is_dir(),
                limited: LIMITED,
                available: available(),
            };
            if let Err(why) = choose(inputs) {
                if inputs.requested {
                    log::info!("realtime stems: Core ML not used: {why}");
                }
                return None;
            }
            let started = Instant::now();
            match Self::load(&compiled) {
                Ok(backend) => {
                    log::info!(
                        "realtime stems: Core ML model loaded in {:.2} s on {}: {}",
                        started.elapsed().as_secs_f64(),
                        backend.units.name(),
                        memory()
                    );
                    Some(backend)
                }
                Err(why) => {
                    log::warn!(
                        "realtime stems: Core ML model not loaded, using the processor: {why}"
                    );
                    None
                }
            }
        }

        /// Loads the compiled model folder at `compiled`, with no checks.
        pub fn load(compiled: &Path) -> Result<Self, String> {
            let units = settings::units();
            Ok(Self {
                model: ffi::Model::load(compiled, units)?,
                units,
                windows: 0,
            })
        }

        /// The model's output for one planar window, as `run_model` gives it.
        pub fn run(&mut self, spectral: &Spectral, planar: &[f32]) -> Result<Vec<f32>, String> {
            let spec = spectral.spectrum(planar);
            let out = self.predict(spectral.geometry(), planar, &spec)?;
            let mut stems = out.wave_stems;
            spectral.add_inverse(&out.spec_stems, &mut stems);
            if !is_finite(&stems) {
                return Err("it returned values that are not numbers".into());
            }
            Ok(stems)
        }

        /// The model's raw output for a planar window and its spectrum
        /// (what `run` makes sound of).
        pub fn predict(
            &mut self,
            geometry: Geometry,
            planar: &[f32],
            spec: &[f32],
        ) -> Result<Raw, String> {
            let started = Instant::now();
            let phase = crate::prep::Phase::begin("stems model");
            let out = self.model.predict(
                (planar, &[1, 2, geometry.segment]),
                (spec, &[1, 4, BINS, geometry.frames()]),
            )?;
            drop(phase);
            let took = started.elapsed();
            self.windows += 1;
            if self.windows <= LOG_FIRST || self.windows.is_multiple_of(LOG_EVERY) {
                let (spectrum, inverse) = crate::prep::latest();
                log::info!(
                    "realtime stems: Core ML window {} on {}: model {:.3} s, latest prep {}, {}",
                    self.windows,
                    self.units.name(),
                    took.as_secs_f64(),
                    crate::prep::describe(spectrum, inverse),
                    memory()
                );
            }
            Ok(Raw {
                spec_stems: out.spec_stems,
                wave_stems: out.wave_stems,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    use crate::probe::footprint;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    use std::time::Instant;

    fn ok() -> Inputs {
        Inputs {
            requested: true,
            quality: Quality::Short,
            model_present: true,
            limited: true,
            available: Some(2 << 30),
        }
    }

    #[test]
    fn everything_in_place_uses_core_ml() {
        assert_eq!(choose(ok()), Ok(()));
    }

    #[test]
    fn nothing_runs_without_the_marker() {
        let i = Inputs {
            requested: false,
            ..ok()
        };
        assert_eq!(choose(i), Err(Skip::NotRequested));
    }

    #[test]
    fn only_the_short_model_with_its_package() {
        let long = Inputs {
            quality: Quality::Long,
            ..ok()
        };
        assert_eq!(choose(long), Err(Skip::WrongModel));
        let none = Inputs {
            model_present: false,
            ..ok()
        };
        assert_eq!(choose(none), Err(Skip::NoCompiledModel));
    }

    #[test]
    fn a_limited_device_needs_the_memory_left() {
        let low = Inputs {
            available: Some(MIN_TO_LOAD - 1),
            ..ok()
        };
        assert_eq!(choose(low), Err(Skip::LowMemory(MIN_TO_LOAD - 1)));
        let edge = Inputs {
            available: Some(MIN_TO_LOAD),
            ..ok()
        };
        assert_eq!(choose(edge), Ok(()));
        let unknown = Inputs {
            available: None,
            ..ok()
        };
        assert_eq!(choose(unknown), Err(Skip::MemoryUnknown));
    }

    #[test]
    fn an_unlimited_system_needs_no_memory_figure() {
        let mac = Inputs {
            limited: false,
            available: None,
            ..ok()
        };
        assert_eq!(choose(mac), Ok(()));
    }

    #[test]
    fn the_windows_wait_when_memory_is_tight() {
        assert!(hold(true, Some(MIN_TO_KEEP - 1), false));
        assert!(!hold(true, Some(MIN_TO_KEEP), false));
        assert!(!hold(true, None, false));
        assert!(!hold(false, Some(0), false));
        assert!(!hold(false, Some(0), true));
    }

    #[test]
    fn a_waiting_job_goes_on_only_with_room_above_the_line() {
        assert!(
            hold(true, Some(MIN_TO_KEEP), true),
            "not yet at the line itself"
        );
        assert!(hold(true, Some(MIN_TO_RESUME - 1), true));
        assert!(!hold(true, Some(MIN_TO_RESUME), true));
        const { assert!(MIN_TO_KEEP < MIN_TO_RESUME && MIN_TO_RESUME < MIN_TO_LOAD) };
    }

    #[test]
    fn the_processor_is_built_only_with_the_room_it_needs() {
        assert_eq!(lacks_for_processor(true, Some(665 << 20)), Some(665 << 20));
        assert_eq!(lacks_for_processor(true, Some(MIN_TO_LOAD)), None);
        assert_eq!(lacks_for_processor(true, None), None);
        assert_eq!(lacks_for_processor(false, Some(0)), None);
    }

    #[test]
    fn the_package_sits_next_to_the_onnx_model() {
        assert_eq!(
            compiled_path(Path::new("/m/models/htdemucs_core_171990.onnx")),
            Path::new("/m/models/htdemucs_core_171990.mlmodelc")
        );
    }

    #[test]
    fn the_marker_is_found_by_name() {
        let dir = std::env::temp_dir().join(format!("fades-coreml-marker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!marker_present(&dir));
        std::fs::write(dir.join(MARKER), "").unwrap();
        assert!(marker_present(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Opt-in: `FADES_COREML_MODEL=<…/htdemucs_core_171990.mlmodelc>
    /// FADES_STEM_MODEL=<…/htdemucs_core_171990.onnx> cargo test -p
    /// fades-separate --lib -- --ignored --nocapture coreml`. One window on
    /// both: the stems must match to 40 dB, and the seconds a window are
    /// printed.
    #[test]
    #[ignore = "needs the compiled model (FADES_COREML_MODEL) and the ONNX model (FADES_STEM_MODEL)"]
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn coreml_gives_the_onnx_models_stems() {
        use crate::spectral::Spectral;
        let compiled =
            fades_formats::env::var_os("FADES_COREML_MODEL").expect("FADES_COREML_MODEL");
        let onnx = fades_formats::env::var_os("FADES_STEM_MODEL").expect("FADES_STEM_MODEL");
        let geometry = Quality::Short.geometry();
        let spectral = Spectral::with_geometry(2, geometry);
        let window = crate::device::check_window(geometry.segment);
        let mut session = crate::session(
            Path::new(&onnx),
            2,
            (crate::cpu_provider(), crate::CPU_LEVEL),
        )
        .unwrap();
        let reference = crate::run_model(&mut session, &spectral, window.clone()).unwrap();
        drop(session);
        let mut backend = Backend::load(Path::new(&compiled)).unwrap();
        let first = Instant::now();
        let got = backend.run(&spectral, &window).unwrap();
        eprintln!(
            "coreml: first window {:.3} s",
            first.elapsed().as_secs_f64()
        );
        let started = Instant::now();
        let again = backend.run(&spectral, &window).unwrap();
        eprintln!(
            "coreml: second window {:.3} s",
            started.elapsed().as_secs_f64()
        );
        assert_eq!(got.len(), reference.len());
        let per = reference.len() / crate::STEMS;
        for (t, (r, g)) in reference.chunks(per).zip(got.chunks(per)).enumerate() {
            eprintln!("coreml: stem {t}: {:.1} dB", crate::device::match_db(r, g));
        }
        let all = crate::device::match_db(&reference, &got);
        eprintln!("coreml: all stems {all:.1} dB, footprint {:?}", footprint());
        assert!(all >= crate::device::MIN_MATCH_DB, "only {all:.1} dB");
        assert!(
            crate::device::match_db(&got, &again) > 60.0,
            "not repeatable"
        );
    }
}

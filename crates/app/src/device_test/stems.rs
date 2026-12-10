//! The model's windows, for the stem bench (`matrix::bench`) and for the
//! realtime scenarios, which borrow the loaded separator ([`Real::separator`]).
//! [`Windows`] is what the bench runs, so it is tested with made-up timings;
//! [`Real`] runs the model. The test never downloads the model.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fades_capability::{Backend, Skipped};
use fades_separate::{Device, MODEL_RATE, Options, Progressive, Quality, Separator};

use super::audio::music_like;

/// The first window of every run is not scored: on a graphics processor it
/// holds the model's first compile (several seconds), which no later window
/// pays.
pub const WARM_WINDOWS: usize = 1;
/// The seconds of each synthetic clip a job separates.
pub const CLIP_SECONDS: u32 = 24;

/// What a loaded model says.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub backend: Backend,
    pub load_s: f32,
}

/// The windows the bench runs.
pub trait Windows {
    /// Loads the model, or says why not.
    fn load(&mut self) -> Result<Loaded, Skipped>;
    /// Starts `n` fresh jobs (the old ones are dropped first).
    fn new_jobs(&mut self, n: usize);
    /// Separates window `k` of job `job` and says how long it took.
    fn run(&mut self, job: usize, k: usize) -> Result<Duration, String>;
}

/// The middle time of `t` (the upper middle of an even count); 0 for none.
pub fn median(mut t: Vec<f32>) -> f32 {
    t.sort_by(f32::total_cmp);
    t.get(t.len() / 2).copied().unwrap_or(0.0)
}

/// The model's windows.
pub struct Real {
    pub path: PathBuf,
    pub quality: Quality,
    separator: Option<Separator>,
    jobs: Vec<Progressive>,
    seconds: u32,
}

impl Real {
    pub fn new(path: PathBuf, quality: Quality, seconds: u32) -> Self {
        Self {
            path,
            quality,
            separator: None,
            jobs: Vec::new(),
            seconds,
        }
    }

    /// The loaded separator, which the realtime scenarios hand to the live
    /// worker for their run; `None` before [`Windows::load`].
    pub fn separator(&mut self) -> Option<&mut Separator> {
        self.separator.as_mut()
    }
}

impl std::fmt::Debug for Real {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Real")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Windows for Real {
    fn load(&mut self) -> Result<Loaded, Skipped> {
        if !fades_separate::supported() {
            return Err(Skipped::Unsupported);
        }
        // The model is never downloaded by the test.
        if !self.path.is_file() {
            return Err(Skipped::NoModel);
        }
        let started = Instant::now();
        // What a deck that plays would use: the fast cores on iOS, half the
        // cores on a computer. The graphics processor is checked against the
        // processor on load: it is the device only when it matched.
        let options = Options {
            threads: fades_separate::threads_for_device(true),
            gpu: true,
            quality: self.quality,
        };
        let separator = Separator::load_with(&self.path, options)
            .map_err(|e| Skipped::Failed(e.to_string()))?;
        let backend = match separator.device() {
            Device::Gpu(name) => Backend::gpu(name),
            Device::Cpu(threads) => Backend::Cpu {
                threads: u8::try_from(threads).unwrap_or(u8::MAX),
            },
        };
        let load_s = started.elapsed().as_secs_f32();
        self.separator = Some(separator);
        Ok(Loaded { backend, load_s })
    }

    fn new_jobs(&mut self, n: usize) {
        self.jobs.clear();
        for i in 0..n {
            let clip = music_like(MODEL_RATE, self.seconds, 11 + 13 * i as u64);
            self.jobs
                .push(Progressive::new(Arc::new(clip), self.quality));
        }
    }

    fn run(&mut self, job: usize, k: usize) -> Result<Duration, String> {
        let separator = self.separator.as_mut().ok_or("the model is not loaded")?;
        let job = self.jobs.get_mut(job).ok_or("no such job")?;
        let k = k % job.windows().max(1);
        let started = Instant::now();
        separator.run(job, k).map_err(|e| e.to_string())?;
        Ok(started.elapsed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_is_the_middle_window_and_none_is_zero() {
        assert!((median(vec![3.0, 1.0, 2.0]) - 2.0).abs() < f32::EPSILON);
        assert!(median(Vec::new()).abs() < f32::EPSILON);
    }

    #[test]
    fn a_model_that_is_not_there_is_a_result_not_an_error() {
        let mut real = Real::new(PathBuf::from("/nowhere/model.onnx"), Quality::Long, 4);
        let why = real.load().unwrap_err();
        assert!(matches!(why, Skipped::NoModel | Skipped::Unsupported));
        assert!(real.separator().is_none());
    }
}

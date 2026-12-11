//! The steps of one window around the model on Core ML, for the realtime
//! jobs: the input and its spectrum before the model ([`prepare`]), the way
//! back after it ([`finish`]), then `Progressive::add`. Run one after the
//! other or with the processor's steps of one window beside the model's run
//! of the next (the app's choice), they are the same steps on the same data,
//! so the stems are the same bit for bit.

use std::time::{Duration, Instant};

use crate::Progressive;
use crate::device::is_finite;
use crate::pipeline::Raw;
use crate::spectral::Spectral;

/// One window ready for the model: the planar stereo input and its spectrum.
#[derive(Debug)]
pub struct Window {
    k: usize,
    start: usize,
    pub(crate) planar: Vec<f32>,
    pub(crate) spec: Vec<f32>,
    input: Duration,
    spectrum: Duration,
}

impl Window {
    /// The window's number in its job.
    pub fn k(&self) -> usize {
        self.k
    }

    /// Where the window starts in its job (`Progressive::window_start`):
    /// a change of spacing can give the number `k` another start.
    pub fn start(&self) -> usize {
        self.start
    }

    /// The model's first input: planar stereo, `[channel][segment]`.
    pub fn planar(&self) -> &[f32] {
        &self.planar
    }

    /// Its spectrum, the model's second input.
    pub fn spec(&self) -> &[f32] {
        &self.spec
    }

    /// How long the input and its spectrum took to make.
    pub fn took(&self) -> (Duration, Duration) {
        (self.input, self.spectrum)
    }
}

/// Window `k` of `job` made ready for the model.
pub fn prepare(spectral: &Spectral, job: &Progressive, k: usize) -> Window {
    let began = Instant::now();
    let planar = job.input(k);
    let input = began.elapsed();
    let began = Instant::now();
    let spec = spectral.spectrum(&planar);
    Window {
        k,
        start: job.window_start(k),
        planar,
        spec,
        input,
        spectrum: began.elapsed(),
    }
}

/// The way back of a window: the sound of the stems' spectra is added to
/// `raw.wave_stems`, which then holds the stems (`[stem][channel][segment]`)
/// for `Progressive::add`. An error when the numbers are not usable.
pub fn finish(spectral: &Spectral, raw: &mut Raw) -> Result<(), String> {
    spectral.add_inverse(&raw.spec_stems, &mut raw.wave_stems);
    if is_finite(&raw.wave_stems) {
        Ok(())
    } else {
        Err("it returned values that are not numbers".into())
    }
}

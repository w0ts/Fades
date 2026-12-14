//! The beat-tracking model (MIT code and weights): beat and downbeat
//! activations of a track, 50 a second, read by
//! [`fades_analysis::beats`] and fitted into a grid by
//! [`fades_analysis::flexgrid`]. The model reads 30-second windows of a
//! log-mel spectrogram; the spectrogram, the windows and the picking of
//! beats are in `fades-analysis`.
//!
//! The app downloads it with the other models, from the models release.

use std::path::Path;

use fades_analysis::beats::{self, Activations, BANDS, WINDOW};
use fades_analysis::signal::mono_at_analysis_rate;
use fades_decode::Track;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use crate::{Download, Error, environment};

/// The model file (about 20 million weights), exported by
/// `scripts/export_beat_model.py`.
pub const MODEL_FILE: &str = "beat_this_final0.onnx";
pub const MODEL_SHA256: &str = "dd3821fdc2c606c666c7698df57e280e042a9b4fbae26e5e9745e4a642e6818c";
pub const MODEL_SIZE: u64 = 84_888_055;

/// The model file published at `url`.
pub fn download(url: &str) -> Download<'_> {
    Download {
        url,
        sha256: MODEL_SHA256,
        size: MODEL_SIZE,
    }
}

/// Whether the file at `path` is the model.
pub fn verify(path: &Path) -> bool {
    crate::matches(&download(""), path)
}

/// A loaded beat model.
#[derive(Debug)]
pub struct BeatModel {
    session: Session,
}

impl BeatModel {
    /// The model at `path`, run on the processor with `threads` threads.
    pub fn load(path: &Path, threads: usize) -> Result<Self, Error> {
        let env = environment()?;
        let session = Session::builder(&env)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(ort::Error::from)?
            .with_intra_threads(threads.max(1))
            .map_err(ort::Error::from)?
            .with_inter_threads(1)
            .map_err(ort::Error::from)?
            .with_intra_op_spinning(false)
            .map_err(ort::Error::from)?
            .commit_from_file(path)?;
        Ok(Self { session })
    }

    /// The activations of a decoded track.
    pub fn track(&mut self, track: &Track) -> Result<Activations, Error> {
        self.activations(&mono_at_analysis_rate(track))
    }

    /// The activations of `mono` at the analysis rate.
    pub fn activations(&mut self, mono: &[f32]) -> Result<Activations, Error> {
        let spect = beats::features(mono);
        let starts = beats::starts(spect.len());
        let outputs = starts
            .iter()
            .map(|&start| self.window(beats::input(&spect, start)))
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(beats::assemble(spect.len(), &starts, &outputs))
    }

    /// The beat and downbeat logits of one window.
    fn window(&mut self, input: Vec<f32>) -> Result<(Vec<f32>, Vec<f32>), Error> {
        let input = Tensor::from_array(([1usize, WINDOW, BANDS], input))?;
        let outputs = self.session.run(ort::inputs!["spect" => input])?;
        let (_, beat) = outputs["beat"].try_extract_tensor::<f32>()?;
        let (_, downbeat) = outputs["downbeat"].try_extract_tensor::<f32>()?;
        Ok((beat.to_vec(), downbeat.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_is_known_by_its_hash() {
        assert!(MODEL_SHA256.len() == 64 && MODEL_SHA256.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!verify(Path::new("/nonexistent/beat.onnx")));
        assert_eq!(download("u").size, MODEL_SIZE);
    }
}

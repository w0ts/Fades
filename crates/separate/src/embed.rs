//! The audio-similarity model: one vector per track, of unit length, so the
//! similarity of two tracks is the dot product of their vectors
//! (`fades_library::suggest::similarity`).

use std::path::Path;

use fades_analysis::embedding::{self, BANDS, FRAMES, RATE, VIEWS};
use fades_analysis::signal::mono_resampled;
use fades_decode::Track;
use ort::session::Session;
use ort::session::builder::AutoDevicePolicy;
use ort::value::Tensor;

use crate::{Error, environment};

/// Values in one track's vector.
pub const DIMENSIONS: usize = 512;
/// The name stored with each vector: vectors of other models are not
/// compared with these.
pub const MODEL: &str = "clap-htsat-fused";
/// The audio half of the model (Apache-2.0), exported to one file.
pub const MODEL_FILE: &str = "clap_audio.onnx";
pub const MODEL_SHA256: &str = "68f21e9edf67198e156a03201049fa24a3fc04bdab4a56f0e22b25c16a41dd68";
pub const MODEL_SIZE: u64 = 117_363_794;

/// The model file published at `url`.
pub fn download(url: &str) -> crate::Download<'_> {
    crate::Download {
        url,
        sha256: MODEL_SHA256,
        size: MODEL_SIZE,
    }
}

#[derive(Debug)]
pub struct Embedder {
    session: Session,
}

impl Embedder {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let env = environment()?;
        let session = Session::builder(&env)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)
            .map_err(ort::Error::from)?
            .commit_from_file(path)?;
        Ok(Self { session })
    }

    /// The vector of `mono`, sampled at [`RATE`].
    pub fn embed(&mut self, mono: &[f32]) -> Result<Vec<f32>, Error> {
        self.embed_input(embedding::features(mono))
    }

    /// The vector of what [`input`] prepared.
    pub fn embed_input(&mut self, features: Vec<f32>) -> Result<Vec<f32>, Error> {
        let input = Tensor::from_array(([1usize, VIEWS, FRAMES, BANDS], features))?;
        let longer = Tensor::from_array(([1usize, 1], vec![true]))?;
        let outputs = self
            .session
            .run(ort::inputs!["input_features" => input, "is_longer" => longer])?;
        let (_, vector) = outputs["audio_embedding"].try_extract_tensor::<f32>()?;
        Ok(vector.to_vec())
    }

    /// The vector of a decoded track.
    pub fn embed_track(&mut self, track: &Track) -> Result<Vec<f32>, Error> {
        self.embed_input(input(track))
    }
}

/// What the model reads from a decoded track. Most of a vector's time goes
/// here, and it needs no model, so it can be prepared without holding one.
pub fn input(track: &Track) -> Vec<f32> {
    embedding::features(&mono_resampled(track.samples(), track.sample_rate(), RATE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library and the sync know the model by its name.
    #[test]
    fn the_library_keeps_the_vectors_of_this_model() {
        assert_eq!(MODEL, fades_library::sound::MODEL);
    }

    /// Opt-in measure behind the library's "same recording" threshold
    /// (`fades_library::duplicates::SAME_SOUND`):
    /// `FADES_SOUND_MODEL=<…/clap_audio.onnx> FADES_SOUND_FILES="a.flac;a.mp3;b.wav"`
    /// prints the similarity of every pair of files.
    #[test]
    #[ignore = "needs the similarity model (FADES_SOUND_MODEL) and audio files (FADES_SOUND_FILES)"]
    fn similarity_of_files() {
        let model = fades_formats::env::var_os("FADES_SOUND_MODEL").expect("FADES_SOUND_MODEL");
        let files = fades_formats::env::var_os("FADES_SOUND_FILES").expect("FADES_SOUND_FILES");
        let files: Vec<String> = files
            .to_string_lossy()
            .split(';')
            .map(str::to_owned)
            .collect();
        let mut embedder = Embedder::load(Path::new(&model)).expect("the model loads");
        let vectors: Vec<Vec<f32>> = files
            .iter()
            .map(|f| {
                let track = fades_decode::decode_file(f).expect("the file decodes");
                embedder.embed_track(&track).expect("a vector")
            })
            .collect();
        for (i, a) in vectors.iter().enumerate() {
            for (j, b) in vectors.iter().enumerate().skip(i + 1) {
                let s: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
                println!("{s:.4}  {}  {}", files[i], files[j]);
            }
        }
    }
}

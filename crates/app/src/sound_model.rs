//! The audio-similarity model, shared by the analysis workers. It is used
//! only when its file is on disk, loaded on first use, and not tried again
//! after it fails to load.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, TryLockError};

use fades_decode::Track;
use fades_separate::embed::Embedder;

#[derive(Debug, Default)]
pub struct SoundModel {
    path: Option<PathBuf>,
    embedder: Option<Embedder>,
    failed: bool,
}

pub type Shared = Arc<Mutex<SoundModel>>;

/// Where the model is published.
pub fn url() -> String {
    crate::support::model_download(fades_separate::embed::MODEL_FILE)
}

/// Whether the model is on disk.
pub fn installed() -> bool {
    path().exists()
}

/// Where the model file is kept.
pub fn path() -> PathBuf {
    crate::prefs::settings_path()
        .with_file_name("models")
        .join(fades_separate::embed::MODEL_FILE)
}

impl SoundModel {
    /// Uses the model at `path` from now on, or none.
    pub fn set_path(&mut self, path: Option<PathBuf>) {
        if path != self.path {
            self.path = path;
            self.embedder = None;
            self.failed = false;
        }
    }

    /// Whether a model is there and has not failed to load.
    pub fn ready(&self) -> bool {
        !self.failed && self.path.as_ref().is_some_and(|p| p.exists())
    }

    /// The vector of `input` (from [`fades_separate::embed::input`]):
    /// `None` without a model; the error of a model that cannot load is
    /// given once.
    fn vector_of(&mut self, input: Vec<f32>) -> Option<Result<Vec<f32>, String>> {
        if self.failed {
            return None;
        }
        let path = self.path.as_ref().filter(|p| p.exists())?;
        if self.embedder.is_none() {
            if !fades_separate::supported() {
                self.failed = true;
                return None;
            }
            match Embedder::load(path) {
                Ok(e) => self.embedder = Some(e),
                Err(e) => {
                    self.failed = true;
                    return Some(Err(e.to_string()));
                }
            }
        }
        let embedder = self.embedder.as_mut()?;
        Some(embedder.embed_input(input).map_err(|e| e.to_string()))
    }
}

/// The vector of `track` from the shared model (see [`SoundModel::vector_of`]).
/// The model's input is prepared before the lock is taken, as it takes most
/// of the time: the lock is held only while the model runs.
pub fn vector(model: &Shared, track: &Track) -> Option<Result<Vec<f32>, String>> {
    if !model.lock().is_ok_and(|m| m.ready()) {
        return None;
    }
    let input = fades_separate::embed::input(track);
    model.lock().ok()?.vector_of(input)
}

/// The vector of a track already mixed to mono at the model's rate
/// ([`fades_analysis::embedding::RATE`]), as [`vector`] gives for the track.
pub fn vector_of_mono(model: &Shared, mono: &[f32]) -> Option<Result<Vec<f32>, String>> {
    if !model.lock().is_ok_and(|m| m.ready()) {
        return None;
    }
    let input = fades_analysis::embedding::features(mono);
    model.lock().ok()?.vector_of(input)
}

/// Whether the model is there and has not failed, without waiting for a
/// worker that is using it (the interface thread asks): a model busy on a
/// track is there.
pub fn ready(model: &Shared) -> bool {
    match model.try_lock() {
        Ok(m) => m.ready(),
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Poisoned(_)) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn set(m: &Shared, path: Option<PathBuf>) {
        m.lock().unwrap().set_path(path);
    }

    #[test]
    fn no_model_no_vector_and_a_broken_one_reports_once() {
        let track = Track::from_stereo(48_000, vec![0.0; 96_000]);
        let m = Shared::default();
        assert!(vector(&m, &track).is_none());
        set(&m, Some(PathBuf::from("/no/such/model.onnx")));
        assert!(vector(&m, &track).is_none(), "not downloaded yet");
        let dir = std::env::temp_dir().join(format!("fades-sound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("model.onnx");
        std::fs::write(&broken, b"not a model").unwrap();
        set(&m, Some(broken));
        assert!(ready(&m));
        if fades_separate::supported() {
            assert!(matches!(vector(&m, &track), Some(Err(_))));
        }
        assert!(vector(&m, &track).is_none(), "not tried again");
        assert!(!ready(&m));
        set(&m, None);
        assert!(vector(&m, &track).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn asking_whether_it_is_ready_never_waits_for_a_busy_model() {
        let m = Shared::default();
        let (held, release) = (mpsc::channel(), mpsc::channel::<()>());
        let busy = Arc::clone(&m);
        let worker = std::thread::spawn(move || {
            let _guard = busy.lock().unwrap();
            held.0.send(()).unwrap();
            // As long as a track's vector can take: until the test is done,
            // or on its own when the question waits for it.
            release
                .1
                .recv_timeout(std::time::Duration::from_secs(30))
                .is_ok()
        });
        held.1.recv().unwrap();
        assert!(ready(&m), "a model in use is there");
        let _ = release.0.send(());
        assert!(worker.join().unwrap(), "it waited for the busy model");
        assert!(!ready(&m), "no model file");
    }
}

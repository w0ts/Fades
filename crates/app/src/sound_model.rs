//! The audio-similarity model, shared by the analysis workers. It is used
//! only when its file is on disk, loaded on first use, and not tried again
//! after it fails to load.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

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

    /// The vector of `track`: `None` without a model; the error of a model
    /// that cannot load is given once.
    pub fn vector(&mut self, track: &Track) -> Option<Result<Vec<f32>, String>> {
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
        Some(embedder.embed_track(track).map_err(|e| e.to_string()))
    }
}

/// The model's download, on its own thread.
#[derive(Debug)]
pub struct ModelDownload {
    got: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    done: Receiver<Result<(), String>>,
}

impl ModelDownload {
    pub fn start(wake: &eframe::egui::Context) -> Self {
        let (got, cancel) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (tx, done) = mpsc::channel();
        let (thread_got, thread_cancel, wake) =
            (Arc::clone(&got), Arc::clone(&cancel), wake.clone());
        let spawned = std::thread::Builder::new()
            .name("similarity model".into())
            .spawn(move || {
                let url = url();
                let spec = fades_separate::embed::download(&url);
                let mut progress = |n, _| {
                    thread_got.store(n, Ordering::Relaxed);
                    wake.request_repaint();
                };
                let result = fades_separate::fetch(&spec, &path(), &mut progress, &thread_cancel)
                    .map_err(|e| e.to_string());
                let _ = tx.send(result);
                wake.request_repaint();
            });
        if let Err(e) = spawned {
            let (tx, done) = mpsc::channel();
            let _ = tx.send(Err(e.to_string()));
            return Self { got, cancel, done };
        }
        Self { got, cancel, done }
    }

    /// How much has arrived, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        let size = fades_separate::embed::MODEL_SIZE;
        (self.got.load(Ordering::Relaxed) as f64 / size as f64).min(1.0) as f32
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// The outcome, once there is one.
    pub fn poll(&self) -> Option<Result<(), String>> {
        match self.done.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the download stopped".to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_model_no_vector_and_a_broken_one_reports_once() {
        let track = Track::from_stereo(48_000, vec![0.0; 96_000]);
        let mut m = SoundModel::default();
        assert!(m.vector(&track).is_none());
        m.set_path(Some(PathBuf::from("/no/such/model.onnx")));
        assert!(m.vector(&track).is_none(), "not downloaded yet");
        let dir = std::env::temp_dir().join(format!("fades-sound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("model.onnx");
        std::fs::write(&broken, b"not a model").unwrap();
        m.set_path(Some(broken));
        if fades_separate::supported() {
            assert!(matches!(m.vector(&track), Some(Err(_))));
        }
        assert!(m.vector(&track).is_none(), "not tried again");
        m.set_path(None);
        assert!(m.vector(&track).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}

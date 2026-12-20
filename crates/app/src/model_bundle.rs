//! The downloadable models, fetched together: the first download, whichever
//! asks for it (stems, or the similarity in the preferences), takes every
//! model that is not on disk yet, with one permission and one progress.
//! The beat model is not among them: it is downloaded on its own, on its
//! first use, when the user agrees ([`crate::beat_model::item`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use fades_separate::{Download, Quality};

/// One model file: where it is published, what it hashes to, its size and
/// where it is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub path: PathBuf,
}

impl Item {
    pub(crate) fn of(spec: &Download, path: PathBuf) -> Self {
        Self {
            url: spec.url.to_owned(),
            sha256: spec.sha256.to_owned(),
            size: spec.size,
            path,
        }
    }

    fn spec(&self) -> Download<'_> {
        Download {
            url: &self.url,
            sha256: &self.sha256,
            size: self.size,
        }
    }
}

/// Every model fetched together, the separation model of `quality` kept at
/// `stem_path` first.
pub fn all(quality: Quality, stem_path: PathBuf) -> Vec<Item> {
    let stem_url = crate::stem_jobs::model_url(quality);
    vec![
        Item::of(&quality.download(&stem_url), stem_path),
        sound_item(),
    ]
}

/// The similarity model's file.
pub fn sound_item() -> Item {
    Item::of(
        &fades_separate::embed::download(&crate::sound_model::url()),
        crate::sound_model::path(),
    )
}

/// Every model the separation now uses would need, not on disk yet.
pub fn missing_now() -> Vec<Item> {
    missing(all(
        fades_separate::quality(),
        crate::prefs::stem_model_path(),
    ))
}

/// The `items` not on disk yet.
pub fn missing(items: Vec<Item>) -> Vec<Item> {
    items.into_iter().filter(|i| !i.path.is_file()).collect()
}

/// The bytes `items` take together.
pub fn total(items: &[Item]) -> u64 {
    items.iter().map(|i| i.size).sum()
}

/// Downloads `items` one after the other, each checked by its hash;
/// `progress` hears the bytes of all of them together and their total.
/// Stops at the first that fails; those already there stay.
pub fn fetch_all(
    items: &[Item],
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<(), fades_separate::Error> {
    let all = total(items);
    let mut before = 0;
    for item in items {
        fades_separate::fetch(
            &item.spec(),
            &item.path,
            &mut |got, _| progress(before + got, all),
            cancel,
        )?;
        before += item.size;
    }
    Ok(())
}

/// The download of `items`, on its own thread: the models the similarity
/// asks for in Preferences (with the others not on disk yet), or the beat
/// model on its first use.
#[derive(Debug)]
pub struct ModelDownload {
    /// The bytes of all of them together.
    size: u64,
    got: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    done: Receiver<Result<(), String>>,
}

impl ModelDownload {
    pub fn start(items: Vec<Item>, wake: &eframe::egui::Context) -> Self {
        let size = total(&items);
        let (got, cancel) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (tx, done) = mpsc::channel();
        let (thread_got, thread_cancel, wake) =
            (Arc::clone(&got), Arc::clone(&cancel), wake.clone());
        let spawned = std::thread::Builder::new()
            .name("models".into())
            .spawn(move || {
                let mut progress = |n, _| {
                    thread_got.store(n, Ordering::Relaxed);
                    wake.request_repaint();
                };
                let result =
                    fetch_all(&items, &mut progress, &thread_cancel).map_err(|e| e.to_string());
                let _ = tx.send(result);
                wake.request_repaint();
            });
        if let Err(e) = spawned {
            let (tx, done) = mpsc::channel();
            let _ = tx.send(Err(e.to_string()));
            return Self {
                size,
                got,
                cancel,
                done,
            };
        }
        Self {
            size,
            got,
            cancel,
            done,
        }
    }

    /// How much has arrived, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        (self.got.load(Ordering::Relaxed) as f64 / self.size.max(1) as f64).min(1.0) as f32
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
    fn every_model_comes_from_the_models_release_and_only_the_missing_ones_go() {
        let dir = std::env::temp_dir().join(format!("fades-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stem = dir.join(Quality::Long.model_file());
        let items = all(Quality::Long, stem.clone());
        assert_eq!(items.len(), 2, "the beat model comes on its own");
        assert!(
            items
                .iter()
                .all(|i| i.url.contains(crate::support::MODELS_RELEASE))
        );
        std::fs::write(&stem, b"here").unwrap();
        let left = missing(items.clone());
        assert!(
            !left.iter().any(|i| i.path == stem),
            "the stem model is there"
        );
        assert_eq!(total(&items), items.iter().map(|i| i.size).sum::<u64>());
        assert!(fetch_all(&[], &mut |_, _| {}, &AtomicBool::new(false)).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}

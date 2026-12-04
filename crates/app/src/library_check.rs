//! The library checker: does every track of the collection load and play?
//!
//! Each file is decoded, one after the other, on a thread of its own. A
//! track fails when its file is missing, its drive is not connected,
//! it cannot be decoded ("no load") or decodes to no audio ("no playback"). The failed tracks can be checked
//! again, and exported as a text file, one path per line.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use fades_library::drives::Availability;

/// Shortest audio that counts as playing.
const MIN_AUDIO_S: f64 = 0.5;

/// Whether one track loads and plays, from its file and its decoding.
pub fn verdict(available: Availability, decoded: Result<f64, String>) -> Result<(), String> {
    match available {
        Availability::Available => {}
        Availability::Missing => return Err("file missing".into()),
        Availability::DriveAway(name) => return Err(format!("drive not connected: {name}")),
    }
    match decoded {
        Err(e) => Err(format!("no load: {e}")),
        Ok(seconds) if seconds < MIN_AUDIO_S => Err("no playback".into()),
        Ok(_) => Ok(()),
    }
}

/// The export of the failed tracks: one path per line.
pub fn export_text(failed: &[(PathBuf, String)]) -> String {
    let mut text: String = failed
        .iter()
        .map(|(p, _)| p.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    text.push('\n');
    text
}

/// One track to check: its id, file and name.
pub type Item = (i64, PathBuf, String);

/// A check over a list of tracks.
#[derive(Default)]
pub struct Checker {
    pub total: usize,
    pub done: usize,
    pub failed: Vec<(PathBuf, String)>,
    items: Vec<Item>,
    results: Option<Receiver<(Item, Result<(), String>)>>,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
}

impl std::fmt::Debug for Checker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checker")
            .field("total", &self.total)
            .field("done", &self.done)
            .field("failed", &self.failed.len())
            .finish_non_exhaustive()
    }
}

impl Checker {
    pub fn running(&self) -> bool {
        self.results.is_some()
    }

    pub fn paused(&self) -> bool {
        self.pause.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause.store(paused, Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.pause.store(false, Ordering::Relaxed);
    }

    /// Starts checking `items`, forgetting an earlier run.
    pub fn start(&mut self, items: Vec<Item>, wake: &eframe::egui::Context) {
        self.stop();
        self.total = items.len();
        self.done = 0;
        self.failed.clear();
        self.items.clone_from(&items);
        self.stop = Arc::new(AtomicBool::new(false));
        self.pause = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (stop, pause, wake) = (
            Arc::clone(&self.stop),
            Arc::clone(&self.pause),
            wake.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("library check".into())
            .spawn(move || {
                for item in items {
                    while pause.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let result = check_file(&item.1);
                    if tx.send((item, result)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.results = Some(rx),
            Err(e) => log::warn!("library check: cannot start a worker: {e}"),
        }
    }

    /// Checks the failed tracks again.
    pub fn retest(&mut self, wake: &eframe::egui::Context) {
        let failed: Vec<PathBuf> = self.failed.iter().map(|(p, _)| p.clone()).collect();
        let items: Vec<Item> = self
            .items
            .iter()
            .filter(|(_, p, _)| failed.contains(p))
            .cloned()
            .collect();
        self.start(items, wake);
    }

    /// Takes in the tracks checked since the last call.
    pub fn poll(&mut self) {
        let Some(rx) = &self.results else { return };
        loop {
            match rx.try_recv() {
                Ok(((_, path, _), result)) => {
                    self.done += 1;
                    if let Err(why) = result {
                        self.failed.push((path, why));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.results = None;
                    break;
                }
            }
        }
    }

    pub fn status(&self) -> String {
        let pending = self.total.saturating_sub(self.done);
        format!(
            "{}/{} checked: {} failed, {pending} pending",
            self.done,
            self.total,
            self.failed.len()
        )
    }
}

fn check_file(path: &Path) -> Result<(), String> {
    let available = fades_library::drives::availability_now(&path.to_string_lossy());
    let decoded = if available == Availability::Available {
        fades_decode::decode_file(path)
            .map(|t| t.duration_s())
            .map_err(|e| e.to_string())
    } else {
        Ok(0.0)
    };
    verdict(available, decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_fails_missing_unreadable_or_silent() {
        use Availability::{Available, DriveAway, Missing};
        assert_eq!(verdict(Missing, Ok(200.0)), Err("file missing".into()));
        assert_eq!(
            verdict(DriveAway("USB".into()), Ok(0.0)),
            Err("drive not connected: USB".into()),
            "not a missing file"
        );
        assert_eq!(
            verdict(Available, Err("bad header".into())),
            Err("no load: bad header".into())
        );
        assert_eq!(verdict(Available, Ok(0.0)), Err("no playback".into()));
        assert_eq!(verdict(Available, Ok(180.0)), Ok(()));
    }

    #[test]
    fn the_export_is_one_path_per_line() {
        let failed = [
            (PathBuf::from("/m/a.mp3"), "no load".to_string()),
            (PathBuf::from("/m/b.flac"), "file missing".to_string()),
        ];
        assert_eq!(export_text(&failed), "/m/a.mp3\n/m/b.flac\n");
    }

    #[test]
    fn a_missing_file_is_reported_by_the_worker() {
        let ctx = eframe::egui::Context::default();
        let mut checker = Checker::default();
        let gone = PathBuf::from("/nonexistent/fades-check.mp3");
        checker.start(vec![(1, gone.clone(), "Gone".into())], &ctx);
        for _ in 0..200 {
            checker.poll();
            if !checker.running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(checker.done, 1);
        assert_eq!(checker.failed, [(gone, "file missing".to_string())]);
        assert!(checker.status().starts_with("1/1 checked: 1 failed"));
    }
}

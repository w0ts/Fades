//! Analysing a guest drive for Next ("Analyse" on its row): its tracks are
//! decoded one at a time on a thread of their own, at the background's
//! shared pace (`background_pace`), and what Next ranks on is written to
//! the drive's analysis file (`fades_library::drive_analysis`). Nothing of
//! it goes into the library. Tracks the file still describes truly are not
//! analysed again; a stop writes what was done so far.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use fades_analysis::measures::words;
use fades_library::drive_analysis::{self, Decoded, Entry, Sound, TrackAnalysis};

use crate::background_jobs::{Job, JobKind};

/// A guest track to analyse: its file, its name for the bar, and what its
/// tags give already (genre, label, rating).
#[derive(Debug, Clone)]
pub struct Track {
    pub path: PathBuf,
    pub name: String,
    pub tags: TrackAnalysis,
}

/// What the worker needs of the app.
#[derive(Clone, Default)]
pub struct Shared {
    pub pace: crate::background_pace::Pace,
    pub hold: crate::idle_sleep::Hold,
    pub sound: crate::sound_model::Shared,
}

#[derive(Debug, Default)]
struct Progress {
    done: usize,
    total: usize,
    current: Option<String>,
}

/// A drive being analysed.
struct Run {
    guest: u64,
    progress: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
    finished: Receiver<Result<Decoded, String>>,
    started: Instant,
}

/// One drive at a time.
#[derive(Default)]
pub struct GuestAnalysis {
    run: Option<Run>,
}

impl std::fmt::Debug for GuestAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestAnalysis")
            .field("guest", &self.run.as_ref().map(|r| r.guest))
            .finish()
    }
}

/// The tracks of `tracks` that `existing` (the drive's file, its changed
/// entries left out) does not describe yet. A file with parts of another
/// version describes none: all are done again.
pub fn to_do(root: &std::path::Path, tracks: Vec<Track>, existing: &Decoded) -> Vec<Track> {
    if !existing.skipped.is_empty() {
        return tracks;
    }
    let known: HashSet<&str> = existing.entries.iter().map(|e| e.path.as_str()).collect();
    tracks
        .into_iter()
        .filter(|t| {
            drive_analysis::relative(root, &t.path).is_some_and(|p| !known.contains(p.as_str()))
        })
        .collect()
}

/// A track's analysis from what its tags gave (`tags`) and what was found:
/// the tempo, the key, the measures from the signal, and the sound vector
/// of `model` with what the model hears in it.
pub fn analysis_of(
    tags: TrackAnalysis,
    (bpm, key): (Option<f64>, Option<u8>),
    measured: &[(&'static str, f64)],
    sound: Option<(&str, Vec<f32>)>,
) -> TrackAnalysis {
    let mut measures = tags.measures;
    measures.extend(measured.iter().map(|(n, v)| ((*n).to_owned(), *v)));
    let heard = sound.as_ref().and_then(|(_, v)| words::heard(v));
    let mut styles = tags.styles;
    if let Some(heard) = &heard {
        measures.extend(heard.answers.iter().map(|(n, v)| ((*n).to_owned(), *v)));
        styles = heard
            .styles
            .iter()
            .map(|(n, p)| (n.trim().to_lowercase(), *p))
            .collect();
    }
    TrackAnalysis {
        bpm: bpm.filter(|b| *b > 0.0).or(tags.bpm),
        key: key.or(tags.key),
        styles,
        measures,
        sound: sound.map(|(model, vector)| Sound {
            model: model.to_owned(),
            vector,
        }),
        ..tags
    }
}

/// Decodes and analyses one track; `None` when it cannot be read.
fn analyse(track: &Track, model: &crate::sound_model::Shared) -> Option<TrackAnalysis> {
    if let Some(why) = crate::memory::skip_reason(&track.path) {
        log::info!("drive analysis: {} skipped: {why}", track.path.display());
        return None;
    }
    let found = crate::support::crash::job(|| {
        let decoded = fades_decode::decode_file(&track.path).map_err(|e| e.to_string())?;
        let options = fades_analysis::Options::default();
        let (analysis, measured) = fades_analysis::analyze_and_measure(&decoded, &options, None);
        let vector = crate::sound_model::vector(model, &decoded).and_then(Result::ok);
        let bpm = analysis.beatgrid.map(|g| g.bpm);
        let key = analysis.key.map(fades_analysis::Key::nml_value);
        Ok(analysis_of(
            track.tags.clone(),
            (bpm, key),
            &measured,
            vector.map(|v| (fades_separate::embed::MODEL, v)),
        ))
    });
    found
        .map_err(|e| log::warn!("drive analysis: {} not read: {e}", track.path.display()))
        .ok()
}

/// The worker: analyses `tracks` of the drive at `root`, then writes the
/// file with them.
fn work(
    root: &std::path::Path,
    tracks: Vec<Track>,
    shared: &Shared,
    progress: &Mutex<Progress>,
    stop: &AtomicBool,
) -> Result<Decoded, String> {
    crate::background_pace::lowest_priority();
    let existing = drive_analysis::read_trusted(root)
        .ok()
        .flatten()
        .unwrap_or_default();
    let todo = to_do(root, tracks, &existing);
    if todo.is_empty() && existing.skipped.is_empty() && drive_analysis::file(root).is_file() {
        return Ok(existing);
    }
    progress
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .total = todo.len();
    let stopped = || stop.load(Ordering::Relaxed);
    let mut entries: Vec<Entry> = Vec::new();
    for track in todo {
        shared.hold.wait();
        if stopped() || !crate::memory::wait_for_room(stopped) {
            break;
        }
        let _turn = shared.pace.turn();
        progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .current = Some(track.name.clone());
        if let Some(a) = analyse(&track, &shared.sound)
            && let Some(entry) = drive_analysis::entry_for(root, &track.path, a)
        {
            entries.push(entry);
        }
        progress.lock().unwrap_or_else(PoisonError::into_inner).done += 1;
    }
    drive_analysis::write_merged(root, entries)
}

impl GuestAnalysis {
    /// Whether a drive is being analysed.
    pub fn running(&self) -> Option<u64> {
        self.run.as_ref().map(|r| r.guest)
    }

    /// Analyses the guest `guest`'s `tracks` on the drive at `root`; false
    /// when another drive is being analysed.
    pub fn start(
        &mut self,
        (guest, root): (u64, PathBuf),
        tracks: Vec<Track>,
        shared: Shared,
        wake: Option<eframe::egui::Context>,
    ) -> bool {
        if self.run.is_some() {
            return false;
        }
        let (tx, finished) = mpsc::channel();
        let progress = Arc::new(Mutex::new(Progress::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (p, s) = (Arc::clone(&progress), Arc::clone(&stop));
        let spawned = std::thread::Builder::new()
            .name("drive analysis".into())
            .spawn(move || {
                let result = work(&root, tracks, &shared, &p, &s);
                drop(tx.send(result));
                if let Some(ctx) = wake {
                    ctx.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("drive analysis: cannot start: {e}");
            return false;
        }
        self.run = Some(Run {
            guest,
            progress,
            stop,
            finished,
            started: Instant::now(),
        });
        true
    }

    /// The drive analysed and what its file holds now, once done.
    pub fn poll(&mut self) -> Option<(u64, Result<Decoded, String>)> {
        let run = self.run.as_ref()?;
        let result = match run.finished.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("the analysis stopped".into()),
        };
        let guest = run.guest;
        self.run = None;
        Some((guest, result))
    }

    /// Stops after the track being analysed; what was done is written.
    pub fn cancel(&self) {
        if let Some(run) = &self.run {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The bar in the status row, `paced` while sound plays.
    pub fn job(&self, paced: bool) -> Option<Job> {
        let run = self.run.as_ref()?;
        let p = run.progress.lock().unwrap_or_else(PoisonError::into_inner);
        Some(
            Job::new(JobKind::DriveAnalysis, "Analysing the drive")
                .counted(p.done, p.total)
                .since(run.started)
                .on(p.current.clone())
                .paced(paced)
                .stoppable(),
        )
    }

    /// Waits for the run to end (tests).
    #[cfg(test)]
    pub fn wait(&mut self) -> Option<(u64, Result<Decoded, String>)> {
        let run = self.run.take()?;
        let result = run
            .finished
            .recv_timeout(std::time::Duration::from_secs(120))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        Some((run.guest, result))
    }
}

#[cfg(test)]
#[path = "guest_analysis_tests.rs"]
mod tests;

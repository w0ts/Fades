//! The workers of a move: one gets it ready, one makes it. The app starts
//! them and takes what they found, between two frames.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use fades_library::Library;

use super::move_begin::{Order, Ready, begin, emptied};
use super::move_folders::{both, both_back};
use super::move_log::{Head, MoveLog, State};
use super::mover::{End, Shared, Way, rows, run};
use crate::collections::Collections;

/// What a worker is to say once it is done.
#[derive(Debug)]
pub(crate) struct Answer<T>(Receiver<Result<T, String>>);

impl<T: Send + 'static> Answer<T> {
    fn of(
        name: &str,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (send, receive) = channel();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || drop(send.send(work())))
            .map_err(|e| e.to_string())?;
        Ok(Self(receive))
    }

    /// One that never comes, for pictures.
    #[cfg(test)]
    pub fn never() -> (std::sync::mpsc::Sender<Result<T, String>>, Self) {
        let (send, receive) = channel();
        (send, Self(receive))
    }

    /// The answer, once it is there. A worker that broke off is a failure.
    pub fn take(&self) -> Option<Result<T, String>> {
        match self.0.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("It stopped early".to_owned())),
        }
    }
}

/// What is to be done.
#[derive(Debug, Clone)]
pub(crate) enum Start {
    /// The files Fades has now, into the music folder.
    New(Box<Order>),
    /// The rest of a move (its log).
    Rest(PathBuf),
    Undo(PathBuf),
}

impl Start {
    pub fn way(&self) -> Way {
        match self {
            Self::New(_) | Self::Rest(_) => Way::There,
            Self::Undo(_) => Way::Back,
        }
    }
}

/// Gets `start` ready: its log, and the collections while it runs.
pub(crate) fn prepare(
    start: Start,
    collections: Collections,
) -> Result<Answer<Option<Ready>>, String> {
    let again = move |log: PathBuf, way| {
        let read = MoveLog::open(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        let shifts = &read.head.folders;
        Ok(Some(Ready {
            collections: match way {
                Way::There => both(&collections, shifts),
                Way::Back => both_back(&collections, shifts),
            },
            steps: read.steps.len(),
            stay: Vec::new(),
            log,
        }))
    };
    Answer::of("move ready", move || match start {
        Start::New(order) => begin(&order),
        Start::Rest(log) => again(log, Way::There),
        Start::Undo(log) => again(log, Way::Back),
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub log: PathBuf,
    pub way: Way,
    /// The library's file; none, or none there: no track has a file.
    pub library: Option<PathBuf>,
    /// What sharing remembers of the files (`syncdata::leaving`).
    pub sharing: Option<PathBuf>,
    /// The files left out of the log (see `move_begin::Ready`).
    pub stay: Vec<PathBuf>,
}

/// What came of a run.
#[derive(Debug)]
pub(crate) struct Finished {
    pub end: End,
    pub head: Head,
    /// The folders Fades made that nothing is left in.
    pub gone: Vec<PathBuf>,
    /// The files left out of the log.
    pub stay: Vec<PathBuf>,
}

pub(crate) fn start(job: Job, shared: &Arc<Shared>) -> Result<Answer<Finished>, String> {
    let shared = Arc::clone(shared);
    Answer::of("move", move || make(&job, &shared))
}

/// Makes the steps of the log that are still to be made, then has sharing
/// follow the files. Made again after a stop at any point, it ends the same.
pub(crate) fn make(job: &Job, shared: &Shared) -> Result<Finished, String> {
    let mut log = MoveLog::open(&job.log).map_err(|e| format!("{}: {e}", job.log.display()))?;
    let mut lib = match job.library.as_deref().filter(|f| f.is_file()) {
        Some(file) => Library::open(file),
        None => Library::open_in_memory(),
    }
    .map_err(|e| e.to_string())?;
    forget_older(&job.log, &log.head);
    let end = run(&mut log, &mut lib, job.way, shared);
    if let Some(file) = job.sharing.as_deref().filter(|f| f.is_file()) {
        follow(&log, file)?;
    }
    Ok(Finished {
        end,
        gone: emptied(&log, job.way == Way::Back, &lib),
        head: log.head,
        stay: job.stay.clone(),
    })
}

/// Has what sharing remembers speak of the files where they are now: it
/// tells a track by its file, at one exact place.
fn follow(log: &MoveLog, file: &Path) -> Result<(), String> {
    let places: HashMap<String, String> = log
        .steps
        .iter()
        .zip(&log.states)
        .filter_map(|(step, state)| {
            let way = match state {
                State::Moved => Way::There,
                State::Back => Way::Back,
                State::Open | State::Failed(_) => return None,
            };
            let (from, to) = rows(&step.file, way);
            Some((from?, to?))
        })
        .collect();
    let kept = fades_syncdata::leaving::Leaving::read(file);
    let next = kept.with_files_moved(|path| {
        let file = fades_library::drives::file_part(path);
        let to = places.get(file)?;
        Some(format!("{to}{}", &path[file.len()..]))
    });
    if next == kept {
        return Ok(());
    }
    next.write(file).map_err(|e| e.to_string())
}

/// Removes the logs and copies of the moves before this one.
fn forget_older(log: &Path, head: &Head) {
    let keep: BTreeSet<&Path> = [log, &head.library_copy, &head.settings_copy].into();
    let files = log.parent().map(std::fs::read_dir);
    for entry in files.into_iter().flatten().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_file())
            && !keep.contains(path.as_path())
            && let Err(e) = std::fs::remove_file(&path)
        {
            log::warn!("move: {} is left: {e}", path.display());
        }
    }
}

#[cfg(test)]
#[path = "move_run_tests.rs"]
mod tests;

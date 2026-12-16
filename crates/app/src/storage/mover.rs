//! Moves the files of a log (see `move_log`), one step at a time, and back.
//! A step is a track and what is kept beside it: the files, and the row of
//! the library with them. Nothing is ever replaced: a taken name gets a
//! number. On one disk a file gets its new name before it loses the old
//! one; to another disk it is copied, compared, and only then removed.
//!
//! The run may end at any point, also between a file and its row. The next
//! one tells from the two places and the library how far a step came.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fades_library::Library;

use super::carry::{Trouble, carry, free};
use super::layout::{numbered, path_key};
use super::move_log::{MoveLog, Pair, State, Step};
use crate::drive_watch::Mounts;
use crate::music_folders::{FolderState, state_now};

/// The steps made between two writes of the log to the disk.
const SYNC_EVERY: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// Into the music folder.
    There,
    /// The undo.
    Back,
}

/// Why a run ended before its last step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Halt {
    Asked,
    /// This folder cannot be reached: its drive is gone.
    Away(PathBuf),
    /// The disk is full.
    Full,
    /// The log cannot be written: nothing is done without it.
    Log(String),
}

/// How far a run is, for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct At {
    pub done: usize,
    pub total: usize,
    /// The file it is on.
    pub name: String,
}

/// What the run and the screen share.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    stop: AtomicBool,
    at: Mutex<At>,
    /// What the decks have loaded now, by `path_key`.
    loaded: Mutex<BTreeSet<String>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Ends the run after the step it is on.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn at(&self) -> At {
        lock(&self.at).clone()
    }

    /// As far as `at`, for pictures.
    #[cfg(test)]
    pub fn showing(at: At) -> Self {
        Self {
            at: Mutex::new(at),
            ..Self::default()
        }
    }

    /// The decks have these files loaded: they stay for now.
    pub fn set_loaded<'a>(&self, files: impl Iterator<Item = &'a Path>) {
        *lock(&self.loaded) = files.map(path_key).collect();
    }

    fn has_loaded(&self, step: &Step) -> bool {
        let loaded = lock(&self.loaded);
        !loaded.is_empty()
            && step
                .pairs()
                .any(|p| loaded.contains(&path_key(&p.from)) || loaded.contains(&path_key(&p.to)))
    }
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct End {
    /// The steps made, those of earlier runs too.
    pub moved: usize,
    /// The files that stayed, and why.
    pub failed: Vec<(PathBuf, String)>,
    /// On a deck: they go at the next start.
    pub loaded: usize,
    pub halted: Option<Halt>,
}

/// Runs the steps of `log` that are still to be made.
pub(crate) fn run(log: &mut MoveLog, lib: &mut Library, way: Way, shared: &Shared) -> End {
    let mut run = Run {
        log,
        lib,
        way,
        shared,
        end: End::default(),
    };
    run.clear();
    let halted = run.all();
    let mut end = run.end;
    end.halted = halted;
    end.moved = match way {
        Way::There => log.count(|s| *s == State::Moved),
        Way::Back => log.count(|s| *s == State::Back),
    };
    if way == Way::There {
        end.failed = log.failed();
    }
    if let Err(e) = log.sync() {
        log::warn!("move: the log is not on the disk: {e}");
    }
    remove_empty(log, way);
    end
}

struct Run<'a> {
    log: &'a mut MoveLog,
    lib: &'a mut Library,
    way: Way,
    shared: &'a Shared,
    end: End,
}

impl Run<'_> {
    fn all(&mut self) -> Option<Halt> {
        let mut steps: Vec<usize> = (0..self.log.steps.len()).filter(|&n| self.due(n)).collect();
        if self.way == Way::Back {
            steps.reverse();
        }
        lock(&self.shared.at).total = steps.len();
        for (done, n) in steps.into_iter().enumerate() {
            if self.shared.stopping() {
                return Some(Halt::Asked);
            }
            self.show(done, n);
            if self.shared.has_loaded(&self.log.steps[n]) {
                self.end.loaded += 1;
                continue;
            }
            let state = match (self.step(n), self.way) {
                (Ok(()), Way::There) => State::Moved,
                (Ok(()), Way::Back) => State::Back,
                (Err(Trouble::Halt(halt)), _) => return Some(halt),
                (Err(Trouble::Stays(why) | Trouble::Taken(why)), way) => {
                    let pair = ends(&self.log.steps[n].file, way).0;
                    log::warn!("move: {} stays: {why}", pair.display());
                    if way == Way::Back {
                        self.end.failed.push((pair.to_path_buf(), why));
                        continue;
                    }
                    State::Failed(why)
                }
            };
            let kept = self.log.set(n, state);
            let synced = match kept {
                Ok(()) if done % SYNC_EVERY == 0 => self.log.sync(),
                other => other,
            };
            if let Err(e) = synced {
                return Some(Halt::Log(e.to_string()));
            }
        }
        let mut at = lock(&self.shared.at);
        at.done = at.total;
        None
    }

    /// Removes what a run cut short in a copy has left.
    fn clear(&self) {
        let steps = self.log.steps.iter().zip(&self.log.states);
        let folders: BTreeSet<&Path> = steps
            .filter(|(_, state)| !matches!(state, State::Failed(_)))
            .flat_map(|(step, _)| step.pairs())
            .flat_map(|p| [p.from.parent(), p.to.parent()])
            .flatten()
            .collect();
        folders.into_iter().for_each(super::carry::clear);
    }

    /// Whether step `n` is still to be made this way: also one a run the
    /// other way was cut short in.
    fn due(&self, n: usize) -> bool {
        let half = || {
            let pairs = self.log.steps[n].pairs();
            pairs.into_iter().any(|p| left_behind(p, self.way))
        };
        match (self.way, &self.log.states[n]) {
            (Way::There, State::Open | State::Back) | (Way::Back, State::Moved) => true,
            (Way::There, State::Moved) | (Way::Back, State::Open) => half(),
            _ => false,
        }
    }

    fn show(&self, done: usize, n: usize) {
        let name = self.log.steps[n].file.from.file_name();
        let mut at = lock(&self.shared.at);
        at.done = done;
        at.name = name.map_or_default(|n| n.to_string_lossy().into_owned());
    }

    /// Step `n`, whole or not at all.
    fn step(&mut self, n: usize) -> Result<(), Trouble> {
        self.choose(n)?;
        let pairs: Vec<Pair> = self.log.steps[n].pairs().cloned().collect();
        for (i, pair) in pairs.iter().enumerate() {
            let moved = self.pair(n, i, pair.clone());
            let Err(why) = moved else { continue };
            for pair in pairs[..i].iter().rev() {
                // Put back what went before it: they stay together.
                let (from, to) = ends(pair, self.way);
                let rows = rows(pair, self.way);
                if let Err(e) = carry(self.lib, (to, from), pair.bytes, (rows.1, rows.0)) {
                    log::error!("move: {} not put back: {e:?}", to.display());
                }
            }
            return Err(self.halted(n, why));
        }
        Ok(())
    }

    fn pair(&mut self, n: usize, i: usize, pair: Pair) -> Result<(), Trouble> {
        let (from, to) = ends(&pair, self.way);
        match carry(self.lib, (from, to), pair.bytes, rows(&pair, self.way)) {
            Err(Trouble::Taken(_)) => {}
            other => return other,
        }
        // Taken since the names were chosen, or before: the next free one.
        let free = numbered(to).find(|p| free(self.lib, p));
        let Some(free) = free else {
            return Err(Trouble::Stays("No free name".to_owned()));
        };
        self.rename(n, i, free)?;
        let pair = self.log.steps[n].pairs().nth(i).cloned().unwrap_or(pair);
        let (from, to) = ends(&pair, self.way);
        carry(self.lib, (from, to), pair.bytes, rows(&pair, self.way))
    }

    /// Finds names that are free for a track and all beside it: the same
    /// one for each. Not when the track is there already; what is beside it
    /// and there already keeps its name.
    fn choose(&mut self, n: usize) -> Result<(), Trouble> {
        let step = &self.log.steps[n];
        let (from, to) = ends(&step.file, self.way);
        let begun = fs::symlink_metadata(to).is_ok() && super::carry::is_ours(from, to);
        if step.beside.is_empty() || begun || fs::symlink_metadata(from).is_err() {
            return Ok(());
        }
        let wanted = to.to_path_buf();
        let waiting: Vec<(usize, &Pair)> = step
            .pairs()
            .enumerate()
            .filter(|(_, p)| fs::symlink_metadata(ends(p, self.way).0).is_ok())
            .collect();
        let at = |track: &Path, (i, pair): (usize, &Pair)| {
            let ext = ends(pair, self.way).1.extension().filter(|_| i > 0);
            ext.map_or_else(|| track.to_path_buf(), |e| track.with_extension(e))
        };
        let lib = &*self.lib;
        let all_free = |track: &PathBuf| {
            let mut each = waiting.iter();
            each.all(|&(i, p)| goes_to(lib, p, self.way, &at(track, (i, p))))
        };
        let Some(found) = numbered(&wanted).find(all_free) else {
            return Err(Trouble::Stays("No free name".to_owned()));
        };
        if found == wanted {
            return Ok(());
        }
        let names: Vec<(usize, PathBuf)> = waiting
            .iter()
            .rev()
            .map(|&(i, p)| (i, at(&found, (i, p))))
            .collect();
        for (i, name) in names {
            self.rename(n, i, name)?;
        }
        Ok(())
    }

    fn rename(&mut self, n: usize, i: usize, to: PathBuf) -> Result<(), Trouble> {
        match self.way {
            Way::There => self.log.renamed(n, i, to),
            Way::Back => self.log.renamed_back(n, i, to),
        }
        .map_err(|e| Trouble::Halt(Halt::Log(e.to_string())))
    }

    /// `why`, or that a drive is gone, which is why everything after it
    /// would fail too.
    fn halted(&self, n: usize, why: Trouble) -> Trouble {
        if matches!(why, Trouble::Halt(_)) {
            return why;
        }
        let mounts = Mounts::system();
        let step = &self.log.steps[n];
        for folder in [&step.source, &self.log.head.root] {
            if let FolderState::DriveAway(_) = state_now(folder, &mounts) {
                return Trouble::Halt(Halt::Away(folder.clone()));
            }
        }
        if fs::symlink_metadata(&self.log.head.root).is_err() && self.way == Way::There {
            return Trouble::Halt(Halt::Away(self.log.head.root.clone()));
        }
        why
    }
}

/// Whether the file of `pair` is still, or also, where it comes from.
fn left_behind(pair: &Pair, way: Way) -> bool {
    let (from, to) = ends(pair, way);
    let whole = |f: &Path| fs::metadata(f).is_ok_and(|m| m.len() == pair.bytes);
    whole(from) && super::carry::is_ours(to, from)
}

/// Whether the file of `pair` can have the name `name`: it is free, or it is
/// this file's already, or its row's, from a run that was cut short.
fn goes_to(lib: &Library, pair: &Pair, way: Way, name: &Path) -> bool {
    if free(lib, name) {
        return true;
    }
    let (from, to) = ends(pair, way);
    if name != to || (fs::symlink_metadata(to).is_ok() && !super::carry::is_ours(from, to)) {
        return false;
    }
    let has = |path: &String| !matches!(lib.row_at_path(path), Ok(None));
    match rows(pair, way) {
        (Some(before), Some(after)) => !has(&after) || !has(&before),
        _ => !has(&name.to_string_lossy().into_owned()),
    }
}

/// Where a pair comes from and goes to.
pub(crate) fn ends(pair: &Pair, way: Way) -> (&Path, &Path) {
    match way {
        Way::There => (&pair.from, &pair.to),
        Way::Back => (&pair.to, &pair.from),
    }
}

/// The path its row has before and after; `None` for what is no track.
pub(crate) fn rows(pair: &Pair, way: Way) -> (Option<String>, Option<String>) {
    let Some(row) = &pair.row else {
        return (None, None);
    };
    let to = pair.to.to_string_lossy().into_owned();
    match way {
        Way::There => (Some(row.clone()), Some(to)),
        // Under another name it is another path.
        Way::Back if path_key(Path::new(row)) == path_key(&pair.from) => {
            (Some(to), Some(row.clone()))
        }
        Way::Back => (Some(to), Some(pair.from.to_string_lossy().into_owned())),
    }
}

/// Removes the folders the moved files left empty, up to the one of Fades'
/// own they were in. A folder with anything in it stays.
fn remove_empty(log: &MoveLog, way: Way) {
    let mut folders = BTreeSet::new();
    for (step, state) in log.steps.iter().zip(&log.states) {
        let made = match way {
            Way::There => *state == State::Moved,
            Way::Back => *state == State::Back,
        };
        let top = match way {
            Way::There => &step.source,
            Way::Back => &step.base,
        };
        // The folder that tells the music folder from an empty place.
        let kept = super::layout::Layout::new(log.head.root.clone()).recordings();
        for pair in step.pairs().filter(|_| made) {
            let left = ends(pair, way).0;
            folders.extend(
                left.ancestors()
                    .skip(1)
                    .take_while(|f| f.starts_with(top) && **f != kept)
                    .map(Path::to_path_buf),
            );
        }
    }
    // The innermost first.
    for folder in folders.iter().rev() {
        // Fails while something is in it, which is what is wanted.
        let _ = fs::remove_dir(folder);
    }
}

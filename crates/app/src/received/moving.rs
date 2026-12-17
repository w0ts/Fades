//! The one-time move of music received before the collections' folders
//! for receiving: what Fades Sync kept in `<imports>/Fades Sync/<sender>/
//! <uid>/<file>` and what Fades Share kept in `<imports>/Received from
//! <name>/<file>` goes to `<destination>/<sender>/<place>`, the library
//! following. Started only by the person, after a dry run that changes
//! nothing. Each move is written to a log before it is made, so a stop
//! halfway is resumed and the whole move can be undone. A file a deck has
//! loaded is left where it is.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fades_library::Library;
use fades_library::received::{Origin, ReceivedFile};
use serde::{Deserialize, Serialize};

use super::placer::{self, LibraryAccess, Locked, Source};
use super::sweep::{self, Known, Need, Ready, Resolved, Waits};

/// The folder name Fades Share gave each giver's files before.
const SHARE_PREFIX: &str = "Received from ";

/// What the move looks at.
#[derive(Debug, Clone, Default)]
pub(crate) struct Job {
    /// The earlier Fades Sync folder, as a sweep sees staging (it is laid
    /// out the same way), with `hurry` on.
    pub sync: sweep::Job,
    /// The folder the earlier Fades Share folders are in.
    pub imports: Option<PathBuf>,
    /// The collection picked for each Fades Share sender (fingerprint,
    /// hex); one with none goes into `share_fallback`.
    pub share_collections: BTreeMap<String, String>,
    pub share_fallback: String,
    /// Where the library's safety copy goes before the first move.
    pub copies: Option<PathBuf>,
}

/// One sender's share of the move.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Count {
    pub tracks: usize,
    pub bytes: u64,
    /// Of them, how many go to the place the sender keeps them at; the
    /// others go by their file name.
    pub placed: usize,
}

/// What the move would do (nothing changes to find it out).
#[derive(Debug, Clone, Default)]
pub(crate) struct DryRun {
    pub senders: BTreeMap<String, Count>,
    /// Left where they are: loaded on a deck.
    pub loaded: usize,
    /// Left where they are until a question is answered.
    pub waiting: usize,
    /// Left where they are until the sending device says which of its
    /// collections they are in.
    pub unknown: usize,
    pub needs: BTreeSet<Need>,
    pub ready: Vec<Ready>,
}

impl DryRun {
    pub fn total(&self) -> Count {
        self.senders.values().fold(Count::default(), |a, c| Count {
            tracks: a.tracks + c.tracks,
            bytes: a.bytes + c.bytes,
            placed: a.placed + c.placed,
        })
    }
}

/// One line of the move log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Moved {
    pub row: i64,
    pub from: PathBuf,
    pub to: PathBuf,
}

/// How a move (or its undo) went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub moved: usize,
    pub failed: usize,
    /// Left as they were (moved since, or loaded on a deck).
    pub skipped: usize,
}

/// Finds what would move, and where.
pub(crate) fn dry_run(lib: &Mutex<Library>, job: &Job) -> DryRun {
    let mut out = DryRun::default();
    let known = Known::new(&job.sync);
    let staging = job.sync.staging.to_string_lossy().into_owned();
    let rows = Locked(lib)
        .with(|l| l.tracks_under_folder(&staging))
        .unwrap_or_default();
    for (row, path) in rows {
        let resolved = known.resolve(row, &path);
        out.add(resolved);
    }
    for resolved in share_rows(lib, job) {
        out.add(resolved);
    }
    out
}

impl DryRun {
    fn add(&mut self, resolved: Resolved) {
        match resolved {
            Resolved::Gone | Resolved::Waits(Waits::Sender | Waits::Place(_)) => {}
            Resolved::Waits(Waits::Unknown | Waits::Unadded { .. } | Waits::Old(_)) => {
                self.unknown += 1;
            }
            Resolved::Waits(Waits::Loaded) => self.loaded += 1,
            Resolved::Waits(Waits::Need(need)) => {
                self.waiting += 1;
                self.needs.insert(need);
            }
            Resolved::Ready(ready) => {
                let count = self.senders.entry(ready.source.name.clone()).or_default();
                count.tracks += 1;
                count.bytes += std::fs::metadata(&ready.file).map_or(0, |m| m.len());
                count.placed += usize::from(ready.place.is_some());
                self.ready.push(ready);
            }
        }
    }
}

/// The files Fades Share kept in `<imports>/Received from <name>/`, each
/// with its giver as the library noted it.
fn share_rows(lib: &Mutex<Library>, job: &Job) -> Vec<Resolved> {
    let Some(imports) = &job.imports else {
        return Vec::new();
    };
    let folders: Vec<PathBuf> = std::fs::read_dir(imports)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(SHARE_PREFIX))
        })
        .collect();
    let mut access = Locked(lib);
    let mut out = Vec::new();
    for folder in folders {
        let rows = access
            .with(|l| l.tracks_under_folder(&folder.to_string_lossy()))
            .unwrap_or_default();
        for (row, path) in rows {
            let giver = access.with(|l| l.received_giver(row)).ok().flatten();
            let uid = access
                .with(|l| l.row_at_path(&path))
                .ok()
                .flatten()
                .and_then(|(_, uid)| uid)
                .unwrap_or_default();
            out.push(share_row(job, row, &path, giver, uid));
        }
    }
    out
}

fn share_row(
    job: &Job,
    row: i64,
    path: &str,
    giver: Option<(String, String)>,
    uid: String,
) -> Resolved {
    let file = PathBuf::from(path);
    if !file.is_file() {
        return Resolved::Gone;
    }
    // Without a giver noted (a paired computer wrote there), the folder
    // names it.
    let (id, name) = giver.unwrap_or_else(|| {
        let folder = file
            .parent()
            .and_then(Path::file_name)
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let name = folder.trim_start_matches(SHARE_PREFIX).to_owned();
        (format!("folder:{name}"), name)
    });
    if job.sync.loaded.contains(path) {
        return Resolved::Waits(Waits::Loaded);
    }
    let collection = job
        .share_collections
        .get(&id)
        .unwrap_or(&job.share_fallback)
        .clone();
    // A collection deleted since: the fallback one.
    let dests = &job.sync.destinations;
    let Some((cid, spot)) = [&collection, &job.share_fallback]
        .into_iter()
        .find_map(|name| dests.id_of_name(name))
        .and_then(|cid| Some((cid, dests.of_id(cid)?)))
    else {
        return Resolved::Waits(Waits::Unknown);
    };
    let short: String = id.chars().take(7).collect::<String>().to_uppercase();
    Resolved::Ready(Ready {
        row,
        name: file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        file,
        uid,
        source: Source {
            id,
            name,
            short,
            origin: Origin::Share,
        },
        root: spot.folder.clone(),
        joins: spot.joins.then(|| cid.to_owned()),
        place: None,
    })
}

/// The stem files kept beside a track, under the current and the earlier
/// name.
fn stems_beside(track: &Path) -> [PathBuf; 2] {
    [
        track.with_extension(fades_formats::bstem::EXTENSION),
        track.with_extension(fades_formats::bstem::EARLIER_EXTENSION),
    ]
}

pub(crate) fn moves_stems(from: &Path, to: &Path) {
    for (old, new) in stems_beside(from).into_iter().zip(stems_beside(to)) {
        if old.is_file()
            && !new.exists()
            && let Err(e) = placer::move_file(&old, &new)
        {
            log::warn!("received: stems {} not moved: {e}", old.display());
        }
    }
}

/// Moves what the dry run found ready, writing each move to `log` before
/// it is made. A safety copy of the library comes first.
pub(crate) fn run(lib: &Mutex<Library>, job: &Job, ready: &[Ready], log: &Path) -> Outcome {
    let mut out = Outcome::default();
    if let Some(copies) = &job.copies {
        let copied = Locked(lib).with(|l| {
            fades_syncdata::importer::write_backup(l.sync_connection(), copies, "move", "Fades")
        });
        if let Err(e) = copied {
            log::warn!("received: no safety copy before the move: {e}");
            out.failed = ready.len();
            return out;
        }
    }
    let mut access = Locked(lib);
    for r in ready {
        let base = [Some(&job.sync.staging), job.imports.as_ref()]
            .into_iter()
            .flatten()
            .find(|b| r.file.starts_with(b))
            .cloned()
            .unwrap_or_default();
        match move_one(&mut access, &job.sync.loaded, r, (log, &base)) {
            Ok(true) => out.moved += 1,
            Ok(false) => out.skipped += 1,
            Err(e) => {
                log::warn!("received: {e}");
                out.failed += 1;
            }
        }
    }
    out
}

fn move_one(
    access: &mut Locked<'_>,
    loaded: &BTreeSet<String>,
    r: &Ready,
    (log, base): (&Path, &Path),
) -> Result<bool, String> {
    if loaded.contains(&*r.file.to_string_lossy()) || !r.file.is_file() {
        return Ok(false);
    }
    let Some(spot) = placer::spot(
        access,
        &r.root,
        &r.source,
        (&r.file, &r.uid),
        r.place.as_deref(),
        &r.name,
    )?
    else {
        return Ok(false);
    };
    if spot.already {
        // Another row holds the file there: this one is left alone.
        return Ok(false);
    }
    append(
        log,
        &Moved {
            row: r.row,
            from: r.file.clone(),
            to: spot.path.clone(),
        },
    )?;
    // The row names the place before the file is there: a scan that finds
    // the file then knows it, and never adds it as a new track.
    access
        .with(|l| l.repoint(&[(r.row, spot.path.to_string_lossy().into_owned())]))
        .map_err(|e| format!("{}: {e}", spot.path.display()))?;
    if let Err(e) = placer::move_file(&r.file, &spot.path) {
        let back = r.file.to_string_lossy().into_owned();
        if let Err(not) = access.with(|l| l.repoint(&[(r.row, back)])) {
            log::warn!("moving: {} not pointed back: {not}", r.file.display());
        }
        return Err(format!("{}: {e}", r.file.display()));
    }
    let marked = access.with(|l| {
        l.mark_received_file(&ReceivedFile {
            track_id: r.row,
            origin: r.source.origin,
            sender: r.source.id.clone(),
            place: spot.place.clone(),
        })
    });
    if let Err(e) = marked {
        log::warn!(
            "moving: {} not marked as received: {e}",
            spot.path.display()
        );
    }
    moves_stems(&r.file, &spot.path);
    remove_emptied(&r.file, base);
    Ok(true)
}

/// The folders a move emptied (the track's, then its sender's) go, up to
/// `base` (which stays).
fn remove_emptied(file: &Path, base: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir.filter(|d| d.starts_with(base) && *d != base) {
        if std::fs::remove_dir(d).is_err() {
            return;
        }
        dir = d.parent();
    }
}

pub(crate) fn append(log: &Path, line: &Moved) -> Result<(), String> {
    let text = serde_json::to_string(line).map_err(|e| e.to_string())?;
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .map_err(|e| format!("{}: {e}", log.display()))?;
    writeln!(file, "{text}")
        .and_then(|()| file.sync_data())
        .map_err(|e| format!("{}: {e}", log.display()))
}

/// The moves written in `log` (a line that cannot be read is left out).
pub(crate) fn read_log(log: &Path) -> Vec<Moved> {
    let Ok(file) = std::fs::File::open(log) else {
        return Vec::new();
    };
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str(&l).ok())
        .collect()
}

fn path_of(access: &mut impl LibraryAccess, row: i64) -> Option<String> {
    access.with(|l| l.path_of_row(row)).ok().flatten()
}

/// After a stop halfway: a row still at its old path whose file is gone
/// from there and is at the new one points at the new one. How many.
pub(crate) fn resume(lib: &Mutex<Library>, log: &Path) -> usize {
    resume_in(&mut Locked(lib), log)
}

/// [`resume`] for a library however the caller holds it.
pub(crate) fn resume_in(access: &mut impl LibraryAccess, log: &Path) -> usize {
    let mut done = 0;
    for m in read_log(log) {
        let at_old = path_of(access, m.row).as_deref() == Some(&*m.from.to_string_lossy());
        if at_old && !m.from.exists() && m.to.is_file() {
            let pointed =
                access.with(|l| l.repoint(&[(m.row, m.to.to_string_lossy().into_owned())]));
            match pointed {
                Ok(_) => done += 1,
                Err(e) => log::warn!("received: {} not repointed: {e}", m.to.display()),
            }
        }
    }
    done
}

/// Moves everything in `log` back, last first; a file moved or loaded
/// since is left. The log is kept, renamed `….undone`.
pub(crate) fn undo(lib: &Mutex<Library>, log: &Path, loaded: &BTreeSet<String>) -> Outcome {
    let mut access = Locked(lib);
    let mut out = Outcome::default();
    for m in read_log(log).into_iter().rev() {
        let to = m.to.to_string_lossy().into_owned();
        let here = path_of(&mut access, m.row).as_deref() == Some(to.as_str());
        if !here || loaded.contains(&to) || m.from.exists() || !m.to.is_file() {
            out.skipped += 1;
            continue;
        }
        if let Err(e) = placer::move_file(&m.to, &m.from) {
            log::warn!("received: {} not moved back: {e}", m.to.display());
            out.failed += 1;
            continue;
        }
        let back = m.from.to_string_lossy().into_owned();
        if let Err(e) = access.with(|l| l.repoint(&[(m.row, back)])) {
            log::warn!("received: {} not repointed: {e}", m.from.display());
            let _ = placer::move_file(&m.from, &m.to);
            out.failed += 1;
            continue;
        }
        moves_stems(&m.to, &m.from);
        // Up to the sender's folder in the destination.
        let base = m.to.parent().and_then(Path::parent).unwrap_or(&m.to);
        remove_emptied(&m.to, base);
        out.moved += 1;
    }
    if out.failed == 0 {
        let _ = std::fs::rename(log, log.with_extension("jsonl.undone"));
    }
    out
}

#[cfg(test)]
#[path = "moving_tests.rs"]
mod tests;

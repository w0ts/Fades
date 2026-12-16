//! Tracks that leave a shared collection, the files' side (the rules are
//! `fades_syncdata::leaving`): at the start of a round each shared
//! collection is looked at; a track that left it on another own device has
//! its file moved here to a folder "Left <collection>" beside the
//! collection's folder, its row following, and one put back there comes
//! back. No file is deleted or replaced, a file a deck has loaded waits, and
//! each move is written to a log before it is made, so a stop halfway is
//! resumed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fades_library::Library;
use fades_syncdata::leaving::{Leaving, Left, Look, Removal, Replies, Shared};
use fades_syncdata::{Holds, scope_db};

use crate::collections::{Collection, Collections};
use crate::received::moving::{self, Moved};
use crate::received::placer::{self, LibraryAccess};

/// What a round is given to follow the tracks that left.
#[derive(Debug, Clone, Default)]
pub(crate) struct Job {
    /// Where what was seen is kept, and the log of the moves.
    pub state: PathBuf,
    pub log: PathBuf,
    /// This device's ID.
    pub device: String,
    /// The collections (by identity) shared now, with what each device
    /// they are shared with says left them.
    pub shared: BTreeMap<String, Vec<Left>>,
    /// The collections ticked with any device, shared now or held back:
    /// what was seen of the others is forgotten.
    pub ticked: BTreeSet<String>,
    /// The person's answers about most of a collection gone at once.
    pub replies: Replies,
    /// The paths the decks have loaded: never moved now.
    pub loaded: BTreeSet<String>,
    /// The folder the "Left" folders go into when there can be none beside
    /// the collection's.
    pub fallback: PathBuf,
}

/// What a round found and did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Done {
    /// What left each collection, for this device's summary.
    pub left: BTreeMap<String, Left>,
    /// What this device has of each shared collection.
    pub holds: BTreeMap<String, Holds>,
    /// The "Left" folders files were moved to: what is in them is in no
    /// collection.
    pub folders: BTreeSet<PathBuf>,
    /// Files moved, so the lists change.
    pub moved: usize,
    /// Files that could not be moved now (a deck has them).
    pub waiting: usize,
    /// The removals that wait for the person's answer, by collection.
    pub asks: BTreeMap<String, Removal>,
    /// The tracks to come back here, by collection.
    pub wants: BTreeMap<String, BTreeSet<String>>,
    /// It ran to its end: what is above is how it stands.
    pub looked: bool,
}

/// A library the caller holds already.
struct Held<'a>(&'a mut Library);

impl LibraryAccess for Held<'_> {
    fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T {
        f(self.0)
    }
}

/// The audio of the library: identity, file, size.
type Files = Vec<(String, String, u64)>;

/// What collection `index` holds: its tracks with their audio here.
/// `arrived`: the tracks another device added (never loose ones).
fn look(
    collections: &Collections,
    index: usize,
    (files, arrived): (&Files, &BTreeSet<String>),
) -> (Look, Holds) {
    let (folders, scope) = collections.scope_for(&[index]);
    let mut holds = Holds::default();
    let mut look = Look {
        folders: folders
            .iter()
            .map(|f| f.to_string_lossy().into_owned())
            .collect(),
        ..Look::default()
    };
    for (uid, path, bytes) in files {
        if scope.holds_unclaimed(path, &folders, arrived.contains(uid)) {
            holds.tracks += 1;
            holds.bytes += bytes;
            look.members.insert(uid.clone(), path.clone());
        }
    }
    (look, holds)
}

/// Whether a file of `collection` that has no track any more still is where
/// it was, or cannot be looked at: its folder is not there or cannot be read
/// (a drive that is not connected).
fn still_there(collection: &Collection, file: &Path) -> bool {
    let away = |folder: &PathBuf| std::fs::read_dir(folder).is_err();
    file.is_file()
        || collection
            .folders
            .iter()
            .any(|f| file.starts_with(f) && away(f))
}

/// The folder a track that leaves `collection` goes to, and its place in it:
/// "Left <collection>" beside the collection's folder `file` is in (else
/// beside the file's own folder).
pub(crate) fn left_place(collection: &Collection, file: &Path) -> Option<(PathBuf, PathBuf)> {
    let folder = collection
        .folders
        .iter()
        .filter(|f| file.starts_with(f))
        .max_by_key(|f| f.components().count())
        .map_or_else(|| file.parent(), |f| Some(f.as_path()))?;
    let rel = file.strip_prefix(folder).ok()?.to_owned();
    let beside = folder.parent()?;
    Some((beside.join(left_name(&collection.name)), rel))
}

/// "Left <collection>", safe as a folder's name.
fn left_name(collection: &str) -> String {
    let safe: String = collection
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    format!("Left {}", safe.trim().trim_end_matches('.'))
}

/// The most names with a number tried beside a taken one.
const NAMES: u32 = 10_000;

/// `path`, or the same name with a number when a file is there; `None` when
/// every name is taken.
fn free(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return Some(path.to_owned());
    }
    let part = |s: Option<&std::ffi::OsStr>| {
        s.map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    };
    let (stem, ext) = (part(path.file_stem()), part(path.extension()));
    (2..NAMES)
        .map(|n| {
            let name = if ext.is_empty() {
                format!("{stem} {n}")
            } else {
                format!("{stem} {n}.{ext}")
            };
            path.with_file_name(name)
        })
        .find(|p| !p.exists())
}

/// Moves `from` to `to` (a free name there), written to the log first; its
/// row (`None`: it has none) and the stem files beside it follow. A row that
/// cannot follow leaves the file where it was.
fn move_one(
    access: &mut Held<'_>,
    log: &Path,
    row: Option<i64>,
    (from, to): (&Path, &Path),
) -> Result<PathBuf, String> {
    let failed = |e: String| format!("{}: {e}", from.display());
    let to = free(to).ok_or_else(|| failed("no free name".to_owned()))?;
    if let Some(row) = row {
        let line = Moved {
            row,
            from: from.to_owned(),
            to: to.clone(),
        };
        moving::append(log, &line)?;
    }
    placer::move_file(from, &to).map_err(|e| failed(e.to_string()))?;
    if let Some(row) = row {
        let path = to.to_string_lossy().into_owned();
        if let Err(e) = access.with(|l| l.repoint(&[(row, path)])) {
            if let Err(back) = placer::move_file(&to, from) {
                log::warn!("fades sync: {} not moved back: {back}", to.display());
            }
            return Err(failed(e.to_string()));
        }
    }
    moving::moves_stems(from, &to);
    Ok(to)
}

/// One collection's round: what `theirs` say is done here, then what is
/// there now is noted.
struct Run<'a> {
    lib: &'a mut Library,
    job: &'a Job,
    collections: &'a Collections,
    arrived: &'a BTreeSet<String>,
    done: Done,
}

impl Run<'_> {
    fn files(&mut self) -> Result<Files, String> {
        scope_db::audio_files(self.lib.sync_connection()).map_err(|e| e.to_string())
    }

    fn collection(
        &mut self,
        index: usize,
        was: &Shared,
        theirs: &[Left],
    ) -> Result<Shared, String> {
        let collection = &self.collections.list()[index];
        let files = self.files()?;
        let (mut now, mut holds) = look(self.collections, index, (&files, self.arrived));
        let mut shared = theirs.iter().fold(was.clone(), |s, left| s.merged(left));
        if let Some(reply) = self.job.replies.get(&collection.id) {
            let at = crate::collections::now_ms();
            let (next, kept) = shared.replied(reply, at, &self.job.device);
            shared = next;
            self.bring_back(&mut shared, &kept, &files)?;
        }
        let due = shared.due(&now);
        let before = self.done.moved;
        for (uid, file) in &due.leave {
            self.leave(collection, &mut shared, uid, Path::new(file));
        }
        for uid in &due.back {
            self.back(&mut shared, uid);
        }
        if self.done.moved > before {
            let files = self.files()?;
            let known = self.collections.with_left_folders(self.done.folders.iter());
            let collections = known.as_ref().unwrap_or(self.collections);
            (now, holds) = look(collections, index, (&files, self.arrived));
        }
        self.done.holds.insert(collection.id.clone(), holds);
        now.in_place = shared
            .members
            .iter()
            .filter(|(uid, file)| {
                !now.members.contains_key(*uid) && still_there(collection, Path::new(file))
            })
            .map(|(uid, _)| uid.clone())
            .collect();
        Ok(shared.looked(&now, crate::collections::now_ms(), &self.job.device))
    }

    /// The tracks `kept` on the other devices come back here: their rows at
    /// once, their audio from those devices. One whose audio is elsewhere on
    /// this device stays where the person put it.
    fn bring_back(
        &mut self,
        shared: &mut Shared,
        kept: &BTreeSet<String>,
        files: &Files,
    ) -> Result<(), String> {
        let here: BTreeSet<&String> = files.iter().map(|(uid, ..)| uid).collect();
        let back: BTreeSet<String> = kept.iter().filter(|u| !here.contains(u)).cloned().collect();
        fades_syncdata::bring_back::bring_back(self.lib, &self.job.device, &back)
            .map_err(|e| e.to_string())?;
        shared.back.extend(back);
        Ok(())
    }

    /// Track `uid` left on another device: its file goes to the "Left"
    /// folder.
    fn leave(&mut self, collection: &Collection, shared: &mut Shared, uid: &str, file: &Path) {
        let text = file.to_string_lossy();
        if self.job.loaded.contains(&*text) {
            self.done.waiting += 1;
            return;
        }
        let row = match self.lib.row_at_path(&text) {
            // Another track's file: not this one's to move.
            Ok(Some((_, Some(other)))) if other != uid => return,
            Ok(row) => row.map(|(id, _)| id),
            Err(e) => return log::warn!("fades sync: {text}: {e}"),
        };
        if !file.is_file() {
            return;
        }
        let Some((folder, rel)) = left_place(collection, file) else {
            return;
        };
        let spare = self.job.fallback.join(left_name(&collection.name));
        let mut access = Held(self.lib);
        for folder in [folder, spare] {
            let to = folder.join(&rel);
            match move_one(&mut access, &self.job.log, row, (file, &to)) {
                Ok(to) => {
                    self.done.moved += 1;
                    self.done.folders.insert(folder);
                    let moved = (text.into_owned(), to.to_string_lossy().into_owned());
                    shared.moved.insert(uid.to_owned(), moved);
                    return;
                }
                // No folder can be made there: the spare one.
                Err(e) => log::warn!("fades sync: {} was not moved: {e}", file.display()),
            }
        }
    }

    /// Track `uid` was put back on another device: its file comes back from
    /// the "Left" folder, when it is still there.
    fn back(&mut self, shared: &mut Shared, uid: &str) {
        shared.gone.remove(uid);
        let Some((home, left)) = shared.moved.remove(uid) else {
            return;
        };
        let row = self.lib.row_at_path(&left).ok().flatten();
        let Some((id, _)) = row.filter(|(_, other)| other.as_deref() == Some(uid)) else {
            return;
        };
        if self.job.loaded.contains(&left) || !Path::new(&left).is_file() {
            self.done.waiting += 1;
            shared.gone.insert(uid.to_owned());
            shared.moved.insert(uid.to_owned(), (home, left));
            return;
        }
        let mut access = Held(self.lib);
        let way = (Path::new(&left), Path::new(&home));
        match move_one(&mut access, &self.job.log, Some(id), way) {
            Ok(_) => self.done.moved += 1,
            Err(e) => log::warn!("fades sync: {e}"),
        }
    }
}

/// Looks at every shared collection: what left on another device leaves
/// here, what was taken out here is noted for the other devices.
pub(crate) fn run(lib: &mut Library, collections: &Collections, job: &Job) -> Result<Done, String> {
    moving::resume_in(&mut Held(lib), &job.log);
    let mut state = Leaving::read(&job.state);
    state.collections.retain(|id, _| job.ticked.contains(id));
    let arrived = arrived_uids(lib)?;
    let mut run = Run {
        lib,
        job,
        collections,
        arrived: &arrived,
        done: Done::default(),
    };
    for (id, theirs) in &job.shared {
        let Some(index) = collections.index_of_id(id) else {
            continue;
        };
        let was = state.collections.get(id).cloned().unwrap_or_default();
        let next = run.collection(index, &was, theirs)?;
        state.collections.insert(id.clone(), next);
    }
    let mut done = run.done;
    if !state.collections.is_empty() || job.state.exists() {
        state.write(&job.state).map_err(|e| e.to_string())?;
    }
    done.left = state.said();
    done.asks = state.asks();
    done.wants = state.back();
    done.looked = true;
    Ok(done)
}

/// The identities of the tracks another device added.
fn arrived_uids(lib: &mut Library) -> Result<BTreeSet<String>, String> {
    let conn = lib.sync_connection();
    let rows = fades_syncdata::arrived::arrived_tracks(conn).map_err(|e| e.to_string())?;
    let uids = scope_db::track_uids(conn).map_err(|e| e.to_string())?;
    Ok(rows.iter().filter_map(|id| uids.get(id).cloned()).collect())
}

#[cfg(test)]
#[path = "leaving_tests.rs"]
mod tests;

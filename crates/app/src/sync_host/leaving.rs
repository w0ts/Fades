//! Tracks that leave a shared collection, the files' side (the rules are
//! `fades_syncdata::leaving`): at the start of a round each shared
//! collection is looked at, and a track that left it on another own device
//! leaves it here too.
//!
//! - Something else here points to its file ([`pointers`]): the file stays,
//!   moved to a folder "Kept from <collection>" beside the collection's, its
//!   row following. Where that would take it out of another collection it
//!   stays in its place, and only counts as out of this one.
//! - Nothing does: it goes to the trash ([`to_trash`]).
//! - A second copy of a track that is shared goes to the trash too
//!   ([`copies`]).
//! - A file that stayed goes to the trash at the round after its last
//!   pointer went ([`Kept`]). No other file ever does.
//!
//! One put back on the other device comes back: from the "Kept from" folder,
//! or fetched again. A file a deck has loaded waits. No file is replaced, and
//! each move is written to a log before it is made, so a stop halfway is
//! resumed.

mod copies;
mod pointers;
mod to_trash;

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fades_library::Library;
use fades_syncdata::leaving::{Kept, Leaving, Left, Look, Removal, Replies, Shared};
use fades_syncdata::offers::Offers;
use fades_syncdata::{Holds, Takes, scope_db};

use self::pointers::{Fate, Places, Pointer, fate};
pub(crate) use self::to_trash::Bin;
use self::to_trash::{Doomed, Way};
use crate::browser::is_inside_other_app_data;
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
    /// The folder the "Kept from" folders go into when there can be none
    /// beside the collection's.
    pub fallback: PathBuf,
    /// This device's trash.
    pub bin: Bin,
    /// The own devices' names, by their IDs.
    pub names: BTreeMap<String, String>,
    /// The folder the other devices' files are in, and what this device
    /// takes of them: what they still bring.
    pub records: PathBuf,
    pub takes: Takes,
}

impl Job {
    /// Where the file on its way to the trash is written down.
    fn intent(&self) -> PathBuf {
        self.log.with_file_name("left-trash.json")
    }
}

/// What a round found and did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Done {
    /// What left each collection, for this device's summary.
    pub left: BTreeMap<String, Left>,
    /// What this device has of each shared collection.
    pub holds: BTreeMap<String, Holds>,
    /// The "Kept from" folders files were moved to: what is in them is in
    /// no collection.
    pub folders: BTreeSet<PathBuf>,
    /// Files moved, so the lists change.
    pub moved: usize,
    /// Files that went to the trash.
    pub trashed: usize,
    /// Why the trash did not take a file, the last one's.
    pub refused: Option<String>,
    /// Another round is to look at tracks only playlists hold.
    pub again: bool,
    /// There are files kept for what points to them.
    pub keeps: bool,
    /// What each collection holds in its folders but is out of it.
    pub out: BTreeMap<String, BTreeSet<String>>,
    /// The tracks that left and are not to be fetched again.
    pub aside: BTreeSet<String>,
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
/// `arrived`: the tracks another device added (never loose ones); `out`:
/// those that left it though their files stayed in its folder. `elsewhere`:
/// whether a track of another device belongs to one that is not shared:
/// it is looked at like the others, and not counted.
fn look(
    collections: &Collections,
    index: usize,
    (files, arrived, out): (&Files, &BTreeSet<String>, &BTreeSet<String>),
    elsewhere: impl Fn(&str) -> bool,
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
        if !out.contains(uid) && scope.holds_unclaimed(path, &folders, arrived.contains(uid)) {
            if !elsewhere(uid) {
                holds.tracks += 1;
                holds.bytes += bytes;
            }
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

/// The folder a file that stays here goes to when its track leaves
/// `collection`, and its place in it: "Kept from <collection>" beside the
/// collection's folder `file` is in (else beside the file's own folder).
fn kept_place(collection: &Collection, file: &Path) -> Option<(PathBuf, PathBuf)> {
    let folder = collection
        .folders
        .iter()
        .filter(|f| file.starts_with(f))
        .max_by_key(|f| f.components().count())
        .map_or_else(|| file.parent(), |f| Some(f.as_path()))?;
    let rel = file.strip_prefix(folder).ok()?.to_owned();
    let beside = folder.parent()?;
    Some((beside.join(kept_name(&collection.name)), rel))
}

/// "Kept from <collection>", safe as a folder's name.
fn kept_name(collection: &str) -> String {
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
    format!("Kept from {}", safe.trim().trim_end_matches('.'))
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

/// One look at the shared collections: what the other devices say is done
/// here, then what is there now is noted.
struct Run<'a> {
    lib: &'a mut Library,
    job: &'a Job,
    /// With the folders kept files went to in this look.
    collections: Collections,
    arrived: &'a BTreeSet<String>,
    /// The tracks another device merged one into: from there too.
    merged: &'a BTreeSet<String>,
    /// The shared collections with what every device says of them, and those
    /// looked at already as this look leaves them.
    shared: BTreeMap<String, Shared>,
    kept: BTreeMap<String, Kept>,
    /// What the other devices bring, read when it is first asked.
    offers: OnceCell<Offers>,
    done: Done,
}

/// A track that left collection `index` on another device.
struct Leaver<'a> {
    uid: &'a str,
    file: &'a Path,
    row: i64,
    index: usize,
}

impl Run<'_> {
    fn files(&mut self) -> Result<Files, String> {
        scope_db::audio_files(self.lib.sync_connection()).map_err(|e| e.to_string())
    }

    /// The tracks that left collection `id` though their files stayed in its
    /// folder.
    fn out_of(&self, id: &str) -> BTreeSet<String> {
        let out = |(_, k): &(&String, &Kept)| k.in_place && k.from.contains(id);
        let uids = self.kept.iter().filter(out).map(|(uid, _)| uid.clone());
        uids.collect()
    }

    /// Whether `uid` came from another device, and is there in a collection
    /// that is not shared rather than in `id`.
    fn stray(&self, uid: &str, id: &str) -> bool {
        (self.arrived.contains(uid) || self.merged.contains(uid))
            && self.offers().only_unshared(uid, id)
    }

    fn look(&mut self, index: usize, id: &str) -> Result<(Files, (Look, Holds)), String> {
        let files = self.files()?;
        let out = self.out_of(id);
        let elsewhere = |uid: &str| self.stray(uid, id);
        let these = (&files, self.arrived, &out);
        let found = look(&self.collections, index, these, elsewhere);
        Ok((files, found))
    }

    fn collection(&mut self, index: usize, mut shared: Shared) -> Result<Shared, String> {
        let collection = self.collections.list()[index].clone();
        let id = &collection.id;
        if !shared.looked {
            // Sharing starts: both devices' tracks together.
            self.kept.retain(|_, k| k.retain_from(|c| c != id));
        }
        let (files, (mut now, mut holds)) = self.look(index, id)?;
        if let Some(reply) = self.job.replies.get(id) {
            let at = crate::collections::now_ms();
            let (next, kept) = shared.replied(reply, at, &self.job.device);
            shared = next;
            self.bring_back(&mut shared, &kept, &files)?;
        }
        let due = shared.due(&now);
        let leaving: BTreeSet<&String> = due.leave.iter().map(|(uid, _)| uid).collect();
        shared.waits.retain(|uid| leaving.contains(uid));
        for (uid, file) in &due.leave {
            self.leave(index, &mut shared, uid, Path::new(file));
        }
        for uid in &due.back {
            self.back(id, &mut shared, uid)?;
        }
        if !(due.leave.is_empty() && due.back.is_empty()) {
            (_, (now, holds)) = self.look(index, id)?;
        }
        // Moved out here: gone, so that a track put back from the trash is
        // said to be back, and not taken out once more.
        for (uid, _) in &due.leave {
            if !now.members.contains_key(uid) {
                shared.gone.insert(uid.clone());
            }
        }
        if self.second_copies(id, &shared, &now)? {
            (_, (now, holds)) = self.look(index, id)?;
        }
        // What is in no shared collection there did not leave this one when
        // it goes: nothing is said of it, or it would be taken out there once
        // the person puts it in.
        let strays: Vec<String> = shared
            .members
            .keys()
            .filter(|uid| !now.members.contains_key(*uid))
            .filter(|uid| self.offers().only_unshared(uid, id))
            .cloned()
            .collect();
        shared.members.retain(|uid, _| !strays.contains(uid));
        self.done.holds.insert(id.clone(), holds);
        now.in_place = shared
            .members
            .iter()
            .filter(|(uid, file)| {
                !now.members.contains_key(*uid)
                    && !shared.gone.contains(*uid)
                    && still_there(&collection, Path::new(file))
            })
            .map(|(uid, _)| uid.clone())
            .collect();
        Ok(shared.looked(&now, crate::collections::now_ms(), &self.job.device))
    }

    /// The tracks `uids` come back here: their rows at once, their audio
    /// from the devices that have it. One whose audio is elsewhere on this
    /// device stays where the person put it.
    fn bring_back(
        &mut self,
        shared: &mut Shared,
        uids: &BTreeSet<String>,
        files: &Files,
    ) -> Result<(), String> {
        let here: BTreeSet<&String> = files.iter().map(|(uid, ..)| uid).collect();
        let back: BTreeSet<String> = uids.iter().filter(|u| !here.contains(u)).cloned().collect();
        fades_syncdata::bring_back::bring_back(self.lib, &self.job.device, &back)
            .map_err(|e| e.to_string())?;
        shared.back.extend(back);
        Ok(())
    }

    /// The shared collections that let go of `uid`.
    fn left(&self, uid: &str) -> BTreeSet<String> {
        let let_go = self.shared.iter().filter(|(_, s)| s.let_go(uid));
        let_go.map(|(id, _)| id.clone()).collect()
    }

    /// What still points to `file`, the one of track `uid`, here, other than
    /// the collections `left`.
    fn pointers(
        &self,
        uid: &str,
        row: i64,
        file: &Path,
        left: &BTreeSet<String>,
    ) -> Result<BTreeSet<Pointer>, String> {
        let arrived = self.arrived.contains(uid);
        let held = self.lib.held_in(row).map_err(|e| e.to_string())?;
        let places = Places::new(&self.collections);
        let found = [
            (
                Pointer::Collection,
                !places.holding(file, left, arrived).is_empty(),
            ),
            (Pointer::SampleSet, held.sample_set),
            (Pointer::Playlist, held.playlist),
            (Pointer::Brought, self.offers().bring(uid, left)),
        ];
        Ok(found.into_iter().filter(|f| f.1).map(|f| f.0).collect())
    }

    fn offers(&self) -> &Offers {
        let job = self.job;
        self.offers
            .get_or_init(|| Offers::read(&job.records, &job.device, &job.takes))
    }

    /// Track `uid` left collection `index` on another device: its file
    /// stays, or goes to the trash, or waits.
    fn leave(&mut self, index: usize, shared: &mut Shared, uid: &str, file: &Path) {
        let text = file.to_string_lossy();
        if self.job.loaded.contains(&*text) {
            self.done.waiting += 1;
            return;
        }
        let row = match self.lib.row_at_path(&text) {
            Ok(Some((row, Some(it)))) if it == uid => row,
            // Another track's file now.
            Ok(Some(_)) => return,
            // Taken out of the library here, its file left where it is: the
            // person's to keep.
            Ok(None) => {
                shared.gone.insert(uid.to_owned());
                return;
            }
            Err(e) => return log::warn!("fades sync: {text}: {e}"),
        };
        if !file.is_file() {
            return;
        }
        let leaver = Leaver {
            uid,
            file,
            row,
            index,
        };
        let by = shared.left.get(uid).map(|e| e.at.device.clone());
        let by = by.unwrap_or_default();
        if is_inside_other_app_data(file) {
            return self.stay(shared, &leaver, by);
        }
        let pointers = match self.pointers(uid, row, file, &self.left(uid)) {
            Ok(pointers) => pointers,
            Err(e) => return log::warn!("fades sync: {text}: {e}"),
        };
        match fate(&pointers, shared.waits.contains(uid)) {
            Fate::Wait => {
                shared.waits.insert(uid.to_owned());
                self.done.again = true;
            }
            Fate::Keep => self.keep(shared, &leaver, by),
            Fate::Trash => {
                self.trash(uid, row, file, &by);
            }
        }
    }

    /// The file of `leaver` stays on this device, out of the collection.
    fn keep(&mut self, shared: &mut Shared, leaver: &Leaver<'_>, by: String) {
        let Leaver {
            uid,
            file,
            row,
            index,
        } = *leaver;
        let collection = &self.collections.list()[index];
        let Some((beside, rel)) = kept_place(collection, file) else {
            return self.stay(shared, leaver, by);
        };
        let spare = self.job.fallback.join(kept_name(&collection.name));
        let from = collection.id.clone();
        let mut failed = false;
        for folder in [beside, spare] {
            let to = folder.join(&rel);
            if self.takes_out(uid, file, (&folder, &to)) {
                continue;
            }
            match move_one(&mut Held(self.lib), &self.job.log, Some(row), (file, &to)) {
                Ok(to) => {
                    self.done.moved += 1;
                    self.know_folder(folder);
                    let to = to.to_string_lossy().into_owned();
                    let way = (file.to_string_lossy().into_owned(), to.clone());
                    shared.moved.insert(uid.to_owned(), way);
                    let kept = Kept {
                        file: to,
                        from: [from].into(),
                        by,
                        in_place: false,
                    };
                    self.kept.insert(uid.to_owned(), kept);
                    return;
                }
                // No folder can be made there: the spare one.
                Err(e) => {
                    log::warn!("fades sync: {} was not moved: {e}", file.display());
                    failed = true;
                }
            }
        }
        if !failed {
            self.stay(shared, leaver, by);
        }
    }

    /// Whether moving `file` to `to` in the folder `folder` would take it out
    /// of another collection that holds it.
    fn takes_out(&self, uid: &str, file: &Path, (folder, to): (&PathBuf, &Path)) -> bool {
        let (left, arrived) = (self.left(uid), self.arrived.contains(uid));
        let then = self.collections.with_left_folders([folder].into_iter());
        let then = Places::new(then.as_ref().unwrap_or(&self.collections));
        let now = Places::new(&self.collections);
        let now = now.holding(file, &left, arrived);
        !now.is_subset(&then.holding(to, &left, arrived))
    }

    /// What is in `folder` is in no collection from now on.
    fn know_folder(&mut self, folder: PathBuf) {
        if let Some(next) = self.collections.with_left_folders([&folder].into_iter()) {
            self.collections = next;
        }
        self.done.folders.insert(folder);
    }

    /// The file of `leaver` stays where it is, and only counts as out of the
    /// collection.
    fn stay(&mut self, shared: &mut Shared, leaver: &Leaver<'_>, by: String) {
        shared.gone.insert(leaver.uid.to_owned());
        let file = leaver.file.to_string_lossy().into_owned();
        // Out of another collection already, in the same place.
        let before = self.kept.remove(leaver.uid);
        let before = before.filter(|k| k.in_place && k.file == file);
        let mut from = before.map_or_else(BTreeSet::new, |k| k.from);
        from.insert(self.collections.list()[leaver.index].id.clone());
        let kept = Kept {
            file,
            from,
            by,
            in_place: true,
        };
        self.kept.insert(leaver.uid.to_owned(), kept);
    }

    /// Puts `file` in the trash; whether it went.
    fn trash(&mut self, uid: &str, row: i64, file: &Path, by: &str) -> bool {
        let name = self.job.names.get(by).cloned();
        let doomed = Doomed {
            uid,
            file,
            row,
            by: name.unwrap_or_else(|| by.chars().take(7).collect()),
        };
        let intent = self.job.intent();
        let way = Way {
            device: &self.job.device,
            bin: &self.job.bin,
            intent: &intent,
        };
        match to_trash::put(self.lib, &way, &doomed) {
            Ok(()) => {
                self.done.trashed += 1;
                true
            }
            Err(why) => {
                log::warn!("fades sync: {} not in the trash: {why}", file.display());
                self.done.refused = Some(why);
                false
            }
        }
    }

    /// Track `uid` was put back on another device: its file comes back from
    /// the "Kept from" folder, or else is fetched again.
    fn back(&mut self, id: &String, shared: &mut Shared, uid: &str) -> Result<(), String> {
        shared.gone.remove(uid);
        if let Some(kept) = self.kept.get_mut(uid)
            && kept.in_place
        {
            if !kept.retain_from(|c| c != id) {
                self.kept.remove(uid);
            }
            return Ok(());
        }
        let moved = shared.moved.remove(uid);
        let row = match &moved {
            Some((_, left)) => self.lib.row_at_path(left).map_err(|e| e.to_string())?,
            None => None,
        };
        let row = row.filter(|(_, other)| other.as_deref() == Some(uid));
        let (Some((home, left)), Some((id, _))) = (moved, row) else {
            let files = self.files()?;
            return self.bring_back(shared, &[uid.to_owned()].into(), &files);
        };
        if self.job.loaded.contains(&left) || !Path::new(&left).is_file() {
            self.done.waiting += 1;
            shared.gone.insert(uid.to_owned());
            shared.moved.insert(uid.to_owned(), (home, left));
            return Ok(());
        }
        let way = (Path::new(&left), Path::new(&home));
        match move_one(&mut Held(self.lib), &self.job.log, Some(id), way) {
            Ok(_) => {
                self.done.moved += 1;
                self.kept.remove(uid);
            }
            Err(e) => log::warn!("fades sync: {e}"),
        }
        Ok(())
    }

    /// The files kept for what pointed to them: one nothing points to any
    /// more goes to the trash. One that is not where it was kept, or is
    /// another track's, is the person's: forgotten, and left alone.
    fn kept_files(&mut self) {
        for (uid, kept) in self.kept.clone() {
            let file = Path::new(&kept.file);
            let row = match self.lib.row_at_path(&kept.file) {
                Ok(Some((row, Some(other)))) if other == uid => row,
                Ok(_) => {
                    self.kept.remove(&uid);
                    continue;
                }
                Err(e) => {
                    log::warn!("fades sync: {}: {e}", kept.file);
                    continue;
                }
            };
            // (A drive that is not connected, another application's file.)
            if !file.is_file() || is_inside_other_app_data(file) {
                continue;
            }
            match self.pointers(&uid, row, file, &self.left(&uid)) {
                Ok(pointers) if pointers.is_empty() => {}
                Ok(_) => continue,
                Err(e) => {
                    log::warn!("fades sync: {}: {e}", kept.file);
                    continue;
                }
            }
            if self.job.loaded.contains(&kept.file) {
                self.done.waiting += 1;
            } else if self.trash(&uid, row, file, &kept.by) {
                self.kept.remove(&uid);
            }
        }
    }

    /// The tracks that left, are not here and come through nothing else.
    fn aside(&mut self) -> Result<BTreeSet<String>, String> {
        let here = self.files()?;
        let here: BTreeSet<&String> = here.iter().map(|(uid, ..)| uid).collect();
        let all = self.shared.values().flat_map(|s| s.left.keys());
        let gone: BTreeSet<&String> = all.filter(|uid| !here.contains(uid)).collect();
        let aside = gone.into_iter().filter(|uid| {
            let left = self.left(uid);
            !left.is_empty() && !self.offers().bring(uid, &left)
        });
        Ok(aside.cloned().collect())
    }
}

/// Looks at every shared collection: what left on another device leaves
/// here, what was taken out here is noted for the other devices.
pub(crate) fn run(lib: &mut Library, collections: &Collections, job: &Job) -> Result<Done, String> {
    moving::resume_in(&mut Held(lib), &job.log);
    to_trash::resume(lib, &job.device, &job.intent());
    let mut state = Leaving::read(&job.state);
    state.collections.retain(|id, _| job.ticked.contains(id));
    // Not shared any more, a collection holds all that is in its folders.
    state
        .kept
        .retain(|_, k| k.retain_from(|id| job.ticked.contains(id)));
    let arrived = arrived_uids(lib)?;
    let merged = fades_syncdata::arrived::merged_elsewhere(lib.sync_connection())
        .map_err(|e| e.to_string())?;
    let shared: BTreeMap<String, Shared> = job
        .shared
        .iter()
        .filter(|(id, _)| collections.index_of_id(id).is_some())
        .map(|(id, theirs)| {
            let was = state.collections.get(id).cloned().unwrap_or_default();
            (
                id.clone(),
                theirs.iter().fold(was, |s, left| s.merged(left)),
            )
        })
        .collect();
    let mut run = Run {
        lib,
        job,
        collections: collections.clone(),
        arrived: &arrived,
        merged: &merged,
        kept: std::mem::take(&mut state.kept),
        shared,
        offers: OnceCell::new(),
        done: Done::default(),
    };
    let ids: Vec<String> = run.shared.keys().cloned().collect();
    for id in ids {
        let (Some(index), Some(merged)) =
            (collections.index_of_id(&id), run.shared.get(&id).cloned())
        else {
            continue;
        };
        let next = run.collection(index, merged)?;
        run.shared.insert(id, next);
    }
    run.kept_files();
    if run.done.trashed > 0
        && let Some(memory) = &job.bin.memory
    {
        memory.prune();
    }
    state.aside = run.aside()?;
    let out = run.shared.keys().map(|id| (id.clone(), run.out_of(id)));
    run.done.out = out.filter(|(_, uids)| !uids.is_empty()).collect();
    let (shared, kept, mut done) = (run.shared, run.kept, run.done);
    state.collections.extend(shared);
    state.kept = kept;
    if state != Leaving::default() || job.state.exists() {
        state.write(&job.state).map_err(|e| e.to_string())?;
    }
    done.left = state.said();
    done.asks = state.asks();
    done.wants = state.back();
    done.keeps = !state.kept.is_empty();
    done.aside = state.aside;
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

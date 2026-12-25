//! The sweep: every row whose file is still in a staging folder is placed
//! in the tree (what just arrived, what waited for its collection or its
//! folder, the audio a guest brought back and the intake linked), and every
//! sender's folder follows its name. Each file goes into a collection's
//! folder for received music (`destination`): an own device's into the
//! collection here with the identity of the one the track has there,
//! someone else's into the collection picked for them. What cannot be
//! placed yet waits in staging, playable: its collection not added here, a
//! device whose Fades is too old to name its collections, a folder not
//! reachable. Nothing is asked between the own devices. A file a deck has
//! loaded is never moved. Runs on a worker thread; the library is locked
//! only while it is read or written.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fades_library::Library;
use fades_syncdata::CollectionInfo;

use super::destination::{Base, Destinations};
use super::placer::{self, Arrival, LibraryAccess as _, Locked, Placed, Source};

/// Which collection a sender's music goes into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Into {
    /// Someone else's: the collection picked for them (empty: not yet).
    Collection(String),
    /// An own device's: each track into the collection here with the
    /// identity of the one it has there. Its catalog (in the library folder
    /// `root`) says which.
    Own { root: PathBuf },
}

/// The files of one sender in staging: `<staging>/<dir>/<uid>/<file>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Staged {
    pub dir: String,
    pub source: Source,
    /// The folder of the places file the sender writes, when it is one
    /// that may (see `fades_syncdata::places`). A file of such a sender
    /// whose place is not there yet waits for it (the place file travels
    /// apart from the audio), up to `Job::impatient`.
    pub places: Option<PathBuf>,
    pub into: Into,
}

/// One sweep's work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Job {
    pub staging: PathBuf,
    pub senders: Vec<Staged>,
    /// Each collection here, with its folder for received music.
    pub destinations: Destinations,
    /// The tracks whose place was awaited long enough: they go under the
    /// file's name now (an earlier sender never gives one).
    pub impatient: BTreeSet<String>,
    /// The paths the decks have loaded: never moved now.
    pub loaded: BTreeSet<String>,
    /// Never wait for a place: what has none goes by its file name now
    /// (the one-time move of what arrived before).
    pub hurry: bool,
    /// The folder of those that choose none (this device's own, or the music
    /// folder chosen): a collection's folder inside it is made when music
    /// first goes there.
    pub base: Base,
}

/// What the person is asked before some files can be placed: only about
/// someone else's music (nothing is asked between the own devices).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Need {
    /// Someone else's music, and no collection picked for them.
    Person { id: String, name: String },
}

/// What a sweep did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub placed: usize,
    /// Left in staging until their collection is added or their folder is
    /// reachable (or the sender is listed again, or their place comes, or a
    /// deck lets go).
    pub waiting: usize,
    pub failed: usize,
    /// The tracks left waiting for their place.
    pub held: Vec<String>,
    pub needs: BTreeSet<Need>,
    /// The collections of the own devices (by device ID) whose music came
    /// and that are not here: its music waits until they are added.
    pub unadded: BTreeMap<String, BTreeMap<String, CollectionInfo>>,
    /// The own devices (their names) whose Fades is too old to name its
    /// collections: their music waits, playable, until it is updated.
    pub old: BTreeSet<String>,
    /// The folders music was placed in that are not yet one of their
    /// collection's (collection identity, folder): they join it.
    pub joined: BTreeSet<(String, PathBuf)>,
}

fn parts(rel: &Path) -> Vec<String> {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

/// What a sender's catalog says: each track's collections there, by
/// identity. `old`: its collections have no identity (an earlier Fades).
#[derive(Default)]
struct Theirs {
    of_track: BTreeMap<String, Vec<CollectionInfo>>,
    old: bool,
}

fn theirs(staged: &Staged) -> Option<Theirs> {
    let Into::Own { root } = &staged.into else {
        return None;
    };
    let dir = fades_syncdata::shard::device_dir(&staged.source.id);
    let catalog = fades_syncdata::scope_file::read(root, &dir).ok()??.catalog;
    let mut out = Theirs {
        old: catalog.collection_info.is_empty() && !catalog.collections.is_empty(),
        ..Theirs::default()
    };
    for info in &catalog.collection_info {
        for uid in catalog.collections.get(&info.name).into_iter().flatten() {
            out.of_track
                .entry(uid.clone())
                .or_default()
                .push(info.clone());
        }
    }
    Some(out)
}

/// The sweep's view of every sender, read once.
pub(crate) struct Known<'a> {
    job: &'a Job,
    places: BTreeMap<&'a str, fades_syncdata::places::Places>,
    theirs: BTreeMap<&'a str, Theirs>,
}

impl<'a> Known<'a> {
    pub(crate) fn new(job: &'a Job) -> Self {
        let mut places = BTreeMap::new();
        let mut all = BTreeMap::new();
        for s in &job.senders {
            if let Some(dir) = s.places.as_deref() {
                places.insert(s.dir.as_str(), fades_syncdata::places::read_at(dir));
            }
            if let Some(t) = theirs(s) {
                all.insert(s.dir.as_str(), t);
            }
        }
        Self {
            job,
            places,
            theirs: all,
        }
    }

    /// The collection here and the folder track `uid` of `staged` goes
    /// into, or why it waits.
    fn destination(&self, staged: &Staged, uid: &str) -> Result<Target, Waits> {
        let dests = &self.job.destinations;
        let id = match &staged.into {
            Into::Collection(name) => dests.id_of_name(name).ok_or_else(|| {
                Waits::Need(Need::Person {
                    id: staged.source.id.clone(),
                    name: staged.source.name.clone(),
                })
            })?,
            Into::Own { .. } => {
                let Some(theirs) = self.theirs.get(staged.dir.as_str()) else {
                    return Err(Waits::Unknown);
                };
                if theirs.old {
                    return Err(Waits::Old(staged.source.name.clone()));
                }
                let Some(infos) = theirs.of_track.get(uid).filter(|i| !i.is_empty()) else {
                    return Err(Waits::Unknown);
                };
                match infos.iter().find(|i| dests.of_id(&i.id).is_some()) {
                    Some(info) => info.id.as_str(),
                    None => {
                        return Err(Waits::Unadded {
                            device: staged.source.id.clone(),
                            info: infos[0].clone(),
                        });
                    }
                }
            }
        };
        let spot = dests.of_id(id).ok_or(Waits::Unknown)?;
        Ok(Target {
            collection: id.to_owned(),
            root: spot.folder.clone(),
            joins: spot.joins,
        })
    }
}

/// Where a file goes: the collection here (its identity) and its folder
/// for received music.
struct Target {
    collection: String,
    root: PathBuf,
    /// The folder is not one of the collection's yet.
    joins: bool,
}

/// Each sender whose name changed gets its folders renamed, in every
/// destination that can be reached.
fn follow_names(access: &mut Locked<'_>, job: &Job) {
    let Ok(all) = access.with(|l| l.received_senders()) else {
        return;
    };
    for kept in all {
        let Some(staged) = job.senders.iter().find(|s| s.source.id == kept.sender) else {
            continue;
        };
        let root = PathBuf::from(&kept.root);
        if kept.name != staged.source.name
            && super::destination::usable(&root)
            && let Err(e) = placer::folder_of(access, &root, &staged.source)
        {
            log::warn!("received: {e}");
        }
    }
}

/// Places what waits in `job.staging`.
pub(crate) fn run(lib: &Mutex<Library>, job: &Job) -> Report {
    let mut access = Locked(lib);
    let mut report = Report::default();
    follow_names(&mut access, job);
    let known = Known::new(job);
    let staging = job.staging.to_string_lossy().into_owned();
    let rows = match access.with(|l| l.tracks_under_folder(&staging)) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("received: the waiting files cannot be read: {e}");
            return report;
        }
    };
    for (row, path) in rows {
        match known.resolve(row, &path) {
            Resolved::Gone => {}
            Resolved::Waits(why) => {
                report.waiting += 1;
                match why {
                    Waits::Need(need) => {
                        report.needs.insert(need);
                    }
                    Waits::Place(uid) => report.held.push(uid),
                    Waits::Unadded { device, info } => {
                        report
                            .unadded
                            .entry(device)
                            .or_default()
                            .insert(info.id.clone(), info);
                    }
                    Waits::Old(name) => {
                        report.old.insert(name);
                    }
                    Waits::Sender | Waits::Loaded | Waits::Unknown => {}
                }
            }
            Resolved::Ready(ready) => place_ready(&mut access, (job, &ready), &mut report),
        }
    }
    drop_partials(&mut access, job);
    report
}

/// Removes the partial copies of tracks whose file is here already. The
/// engine can start a file again when it was placed before it was told that
/// nothing more comes for it; the round's end then leaves what it had
/// written. A partial file of any other track stays: its transfer goes on
/// from it.
fn drop_partials(access: &mut Locked<'_>, job: &Job) {
    for staged in &job.senders {
        let tracks = std::fs::read_dir(job.staging.join(&staged.dir));
        for track in tracks.into_iter().flatten().flatten() {
            let folder = track.path();
            let Some(partials) = only_partials(&folder) else {
                continue;
            };
            let uid = track.file_name().to_string_lossy().into_owned();
            let rows = access.with(|l| l.rows_of_uid(&uid)).unwrap_or_default();
            let here = rows.iter().any(|(_, path)| {
                !fades_syncdata::is_placeholder(path)
                    && fades_library::drives::file_of(path).is_file()
            });
            if !here {
                continue;
            }
            for partial in partials {
                if let Err(e) = std::fs::remove_file(&partial) {
                    log::warn!("received: {}: {e}", partial.display());
                }
            }
            let _ = std::fs::remove_dir(&folder);
        }
    }
}

/// The files of a track's staging folder when all are partial ones (at
/// least one).
fn only_partials(folder: &Path) -> Option<Vec<PathBuf>> {
    let files: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    let partial = |p: &PathBuf| p.extension().is_some_and(|e| e == "part") && p.is_file();
    (!files.is_empty() && files.iter().all(partial)).then_some(files)
}

/// A file whose destination and place are known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ready {
    pub row: i64,
    pub file: PathBuf,
    pub uid: String,
    pub source: Source,
    /// The destination folder (a collection's folder for receiving).
    pub root: PathBuf,
    /// The collection it goes into (identity), when the folder is not one
    /// of its folders yet (it joins once a file is there).
    pub joins: Option<String>,
    /// The place it was sent with, when one is known.
    pub place: Option<String>,
    /// Its file name, used when no place is known.
    pub name: String,
}

/// Why a file is not placed now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Waits {
    /// No listed sender has its folder.
    Sender,
    /// A deck has it loaded.
    Loaded,
    /// Its place has not come yet (track `uid`).
    Place(String),
    /// Something must be asked first (someone else's music only).
    Need(Need),
    /// Its collection on the sending device is not known yet.
    Unknown,
    /// Its collection on own device `device` is not added here.
    Unadded {
        device: String,
        info: CollectionInfo,
    },
    /// The own device (its name) runs a Fades too old to name its
    /// collections.
    Old(String),
}

/// What a row under `job.staging` is ready for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Resolved {
    /// Not a received file (or its file is gone).
    Gone,
    Waits(Waits),
    Ready(Ready),
}

impl Known<'_> {
    /// Where row `row`'s file `path` goes, or why it waits.
    pub(crate) fn resolve(&self, row: i64, path: &str) -> Resolved {
        let job = self.job;
        let file = PathBuf::from(path);
        let Ok(rel) = file.strip_prefix(&job.staging) else {
            return Resolved::Gone;
        };
        let parts = parts(rel);
        let ([dir, uid, ..], Some(name)) = (parts.as_slice(), parts.last()) else {
            return Resolved::Gone;
        };
        if parts.len() < 3 || !file.is_file() {
            return Resolved::Gone;
        }
        let Some(staged) = job.senders.iter().find(|s| &s.dir == dir) else {
            return Resolved::Waits(Waits::Sender);
        };
        if job.loaded.contains(path) {
            // On a deck: moved once it is let go.
            return Resolved::Waits(Waits::Loaded);
        }
        let target = match self.destination(staged, uid) {
            Ok(target) => target,
            Err(why) => return Resolved::Waits(why),
        };
        let place = self
            .places
            .get(staged.dir.as_str())
            .and_then(|p| p.get(uid))
            .cloned();
        if place.is_none() && staged.places.is_some() && !job.hurry && !job.impatient.contains(uid)
        {
            return Resolved::Waits(Waits::Place(uid.clone()));
        }
        Resolved::Ready(Ready {
            row,
            file,
            uid: uid.clone(),
            source: staged.source.clone(),
            root: target.root,
            joins: target.joins.then_some(target.collection),
            place,
            name: name.clone(),
        })
    }
}

/// Places one ready file.
fn place_ready(access: &mut Locked<'_>, (job, ready): (&Job, &Ready), report: &mut Report) {
    let arrival = Arrival {
        row: ready.row,
        uid: &ready.uid,
        staged: &ready.file,
        source: &ready.source,
        place: ready.place.as_deref(),
        fallback: &ready.name,
    };
    // The default folder is this device's own: made when first used. The
    // music folder chosen is never made in its absence: the file waits.
    let root = job.base.root();
    let in_default = !root.as_os_str().is_empty() && ready.root.starts_with(root);
    let layout = job.base.layout();
    if in_default && layout.is_some() && !crate::storage::folders::is_there(root) {
        report.waiting += 1;
        return;
    }
    if (ready.joins.is_some() || in_default)
        && let Err(e) = std::fs::create_dir_all(&ready.root)
    {
        log::warn!("received: {}: {e}", ready.root.display());
    }
    let placed = match &layout {
        Some(layout) => placer::place_by_tags(access, layout, &ready.root, &arrival),
        None => placer::place(access, &ready.root, &arrival),
    };
    match placed {
        Ok(Placed::Waiting) => report.waiting += 1,
        Ok(Placed::Moved(_) | Placed::Joined(_)) => {
            report.placed += 1;
            if let Some(id) = &ready.joins {
                report.joined.insert((id.clone(), ready.root.clone()));
            }
            // The track's folder in staging goes when it is empty (the
            // engine then lets nothing more in for it).
            if let Some(folder) = ready.file.parent() {
                let _ = std::fs::remove_dir(folder);
            }
        }
        Err(e) => {
            log::warn!("received: {e}");
            report.failed += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use fades_library::received::Origin;

    use super::*;
    use crate::collections::Collections;
    use crate::received::destination;

    fn source(id: &str, name: &str, origin: Origin) -> Source {
        Source {
            id: id.to_owned(),
            name: name.to_owned(),
            short: id.to_uppercase(),
            origin,
        }
    }

    fn stage(lib: &Mutex<Library>, staging: &Path, rel: &str) -> i64 {
        let path = staging.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, rel).expect("file");
        let uid = rel.split('/').nth(1).expect("uid");
        let mut lib = lib.lock().expect("lock");
        lib.sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES (?1, 'T', ?2)",
                rusqlite::params![path.to_string_lossy(), uid],
            )
            .expect("row");
        lib.sync_connection().last_insert_rowid()
    }

    /// Writes the catalog own device `id` published: its collections
    /// (identity, name, members); `None` as identity: an earlier Fades,
    /// which names none.
    fn catalog(root: &Path, id: &str, collections: &[(Option<&str>, &str, &[&str])]) {
        let mut published = fades_syncdata::scope_file::Published::default();
        for (cid, name, uids) in collections {
            published.catalog.collections.insert(
                (*name).to_owned(),
                uids.iter().map(|u| (*u).to_owned()).collect(),
            );
            if let Some(cid) = cid {
                published.catalog.collection_info.push(CollectionInfo {
                    id: (*cid).to_owned(),
                    name: (*name).to_owned(),
                    ..CollectionInfo::default()
                });
            }
        }
        fades_syncdata::scope_file::write(root, id, &published).expect("catalog");
    }

    struct Bench {
        dir: tempfile::TempDir,
        lib: Mutex<Library>,
    }

    impl Bench {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().expect("dir"),
                lib: Mutex::new(Library::open_in_memory().expect("library")),
            }
        }

        /// (Its parts separated the system's way, as the library has them.)
        fn at(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel).components().collect()
        }

        fn stage(&self, rel: &str) -> i64 {
            stage(&self.lib, &self.at("incoming"), rel)
        }

        /// The collections here: Club (folder `Club`), and Friends with
        /// no folder; the destinations with the default folder `Default`.
        fn here(&self) -> (Collections, Destinations) {
            let c = Collections::from_folders(vec![self.at("Club")])
                .renamed(0, "Club")
                .expect("renamed")
                .created("Friends")
                .expect("friends")
                .with_identities()
                .expect("given");
            let d = destination::destinations(&c, &destination::Base::before(self.at("Default")));
            (c, d)
        }
    }

    fn mac(b: &Bench) -> Staged {
        Staged {
            dir: "aaa".to_owned(),
            source: source("aaa", "Mac", Origin::Sync),
            places: Some(b.at("mac-records")),
            into: Into::Own {
                root: b.at("library"),
            },
        }
    }

    #[test]
    fn an_own_devices_track_goes_into_the_collection_with_its_identity_unasked() {
        let b = Bench::new();
        let (here, destinations) = b.here();
        let club = here.list()[0].id.clone();
        b.stage("aaa/u1/one.mp3");
        b.stage("aaa/u2/two.mp3");
        b.stage("share-from-bbb/u3/three.mp3");
        b.stage("zzz/u4/four.mp3");
        // Same identity as Club here, another name there; "Techno" is not
        // here.
        catalog(
            &b.at("library"),
            "aaa",
            &[
                (Some(club.as_str()), "Club Mac", &["u1"]),
                (Some("techno-id"), "Techno", &["u2"]),
            ],
        );
        let places = [("u1".to_owned(), "Live/one.mp3".to_owned())].into();
        fades_syncdata::places::write_at(&b.at("mac-records"), &places).expect("places");
        let sam = Staged {
            dir: "share-from-bbb".to_owned(),
            source: source("bbb", "Sam", Origin::Back),
            places: None,
            into: Into::Collection(String::new()),
        };
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b), sam.clone()],
            destinations,
            impatient: BTreeSet::from(["u2".to_owned()]),
            ..Job::default()
        };
        let first = run(&b.lib, &job);
        assert_eq!((first.placed, first.waiting), (1, 3));
        assert!(b.at("Club/Mac/Live/one.mp3").is_file());
        assert_eq!(
            first.needs,
            BTreeSet::from([Need::Person {
                id: "bbb".to_owned(),
                name: "Sam".to_owned()
            }]),
            "only someone else's music is asked about"
        );
        assert_eq!(
            first.unadded["aaa"].keys().collect::<Vec<_>>(),
            ["techno-id"],
            "a collection not added here waits for it, unasked"
        );
        // Sam's music into Friends, which has no folder: the default one.
        let job = Job {
            senders: vec![
                mac(&b),
                Staged {
                    into: Into::Collection("friends".to_owned()),
                    ..sam
                },
            ],
            ..job
        };
        let second = run(&b.lib, &job);
        assert_eq!(second.placed, 1);
        assert!(b.at("Default/Friends/Sam/three.mp3").is_file());
        let friends = here.list()[1].id.clone();
        assert_eq!(
            second.joined,
            BTreeSet::from([(friends, b.at("Default/Friends"))])
        );
        assert!(
            b.at("incoming/zzz/u4/four.mp3").is_file(),
            "no sender: kept"
        );
    }

    #[test]
    fn a_partial_copy_goes_only_when_its_track_is_here() {
        let b = Bench::new();
        // u1 is here; u2 waits for its audio; u3 is not known yet; u4's
        // row names a file that is gone.
        b.stage("Club/u1/one.mp3");
        b.stage("Club/u4/four.mp3");
        std::fs::remove_file(b.at("incoming/Club/u4/four.mp3")).expect("gone");
        b.lib
            .lock()
            .expect("lock")
            .sync_connection()
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES ('fades-sync:u2', 'T', 'u2')",
                [],
            )
            .expect("row");
        let partial = |uid: &str| b.at(&format!("incoming/aaa/{uid}/{uid}.mp3.part"));
        for uid in ["u1", "u2", "u3", "u4"] {
            std::fs::create_dir_all(partial(uid).parent().expect("parent")).expect("dir");
            std::fs::write(partial(uid), "half").expect("partial");
        }
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b)],
            ..Job::default()
        };
        run(&b.lib, &job);
        assert!(!b.at("incoming/aaa/u1").exists(), "here: nothing to resume");
        for uid in ["u2", "u3", "u4"] {
            assert!(partial(uid).is_file(), "{uid} still comes");
        }
        assert!(b.at("incoming/Club/u1/one.mp3").is_file());
    }

    /// Into the music folder chosen, by the tags; while its drive is away
    /// the music waits, and nothing is made where it should be.
    #[test]
    fn in_the_music_folder_music_is_filed_by_tags_and_waits_while_it_is_away() {
        let b = Bench::new();
        let (here, _) = b.here();
        b.stage("share-from-bbb/u3/three.mp3");
        let base = Base::chosen(b.at("Drive/Fades"));
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![Staged {
                dir: "share-from-bbb".to_owned(),
                source: source("bbb", "Sam", Origin::Back),
                places: None,
                into: Into::Collection("friends".to_owned()),
            }],
            destinations: destination::destinations(&here, &base),
            base,
            ..Job::default()
        };
        let away = run(&b.lib, &job);
        assert_eq!((away.placed, away.waiting), (0, 1));
        assert!(!b.at("Drive").exists() && !b.at("Default").exists());
        assert!(b.at("incoming/share-from-bbb/u3/three.mp3").is_file());

        std::fs::create_dir_all(b.at("Drive/Fades")).expect("back");
        let back = run(&b.lib, &job);
        assert_eq!((back.placed, back.waiting), (1, 0));
        let file = b.at("Drive/Fades/Friends/Unknown Artist/Singles/T.mp3");
        assert!(file.is_file());
        let lib = b.lib.lock().expect("lock");
        let row = lib.row_at_path(&file.to_string_lossy()).expect("read");
        assert_eq!(
            row.expect("there").1.as_deref(),
            Some("u3"),
            "the same track"
        );
    }

    #[test]
    fn an_older_fades_names_no_collection_and_its_music_waits() {
        let b = Bench::new();
        let (_, destinations) = b.here();
        b.stage("aaa/u1/one.mp3");
        catalog(&b.at("library"), "aaa", &[(None, "Club", &["u1"])]);
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b)],
            destinations,
            hurry: true,
            ..Job::default()
        };
        let report = run(&b.lib, &job);
        assert_eq!((report.placed, report.waiting), (0, 1));
        assert_eq!(
            report.old,
            BTreeSet::from(["Mac".to_owned()]),
            "never matched by name"
        );
        assert!(report.needs.is_empty());
    }

    #[test]
    fn a_file_a_deck_has_loaded_or_without_its_place_waits() {
        let b = Bench::new();
        let (here, destinations) = b.here();
        b.stage("aaa/u1/one.mp3");
        let club = here.list()[0].id.clone();
        catalog(
            &b.at("library"),
            "aaa",
            &[(Some(club.as_str()), "Techno", &["u1"])],
        );
        let loaded = b
            .at("incoming/aaa/u1/one.mp3")
            .to_string_lossy()
            .into_owned();
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b)],
            destinations,
            loaded: BTreeSet::from([loaded]),
            ..Job::default()
        };
        assert_eq!(run(&b.lib, &job).waiting, 1, "on a deck");
        let job = Job {
            loaded: BTreeSet::new(),
            ..job
        };
        // Its place has not come: it waits for it, then goes by its name.
        let held = run(&b.lib, &job);
        assert_eq!(held.held, ["u1"]);
        let job = Job {
            impatient: BTreeSet::from(["u1".to_owned()]),
            ..job
        };
        assert_eq!(run(&b.lib, &job).placed, 1);
        assert!(b.at("Club/Mac/one.mp3").is_file());
    }

    #[test]
    fn a_renamed_sender_has_its_folder_renamed_in_each_destination() {
        let b = Bench::new();
        let (here, destinations) = b.here();
        b.stage("aaa/u1/one.mp3");
        let club = here.list()[0].id.clone();
        catalog(
            &b.at("library"),
            "aaa",
            &[(Some(club.as_str()), "Techno", &["u1"])],
        );
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b)],
            destinations,
            impatient: BTreeSet::from(["u1".to_owned()]),
            ..Job::default()
        };
        assert_eq!(run(&b.lib, &job).placed, 1);
        let mut renamed = job.clone();
        renamed.senders[0].source.name = "Studio".to_owned();
        run(&b.lib, &renamed);
        assert!(b.at("Club/Studio/one.mp3").is_file());
        assert!(!b.at("Club/Mac").exists());
    }
}

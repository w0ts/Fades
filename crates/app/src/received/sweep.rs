//! The sweep: every row whose file is still in a staging folder is placed
//! in the tree (what just arrived, what waited for its destination to be
//! chosen or reachable, the audio a guest brought back and the intake
//! linked), and every sender's folder follows its name. Each file goes into
//! a collection's folder for received music (`destination`): an own
//! device's by the pairing of the collection the track has there, someone
//! else's into the collection picked for them. What cannot be placed yet
//! waits in staging, playable, and the sweep says what it needs to be
//! asked. A file a deck has loaded is never moved. Runs on a worker thread;
//! the library is locked only while it is read or written.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fades_library::Library;

use super::destination::{self, Destinations};
use super::placer::{self, Arrival, LibraryAccess as _, Locked, Placed, Source};
use crate::sync_host::settings::Paired;

/// Which collection a sender's music goes into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Into {
    /// Someone else's: the collection picked for them (empty: not yet).
    Collection(String),
    /// An own device's: each track by the collection it has there, paired
    /// with one here. Its catalog (in the library folder `root`) says
    /// which.
    Paired { pairs: Vec<Paired>, root: PathBuf },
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
}

/// What the person is asked before some files can be placed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Need {
    /// The collection has no folder for received music yet (`own`: the
    /// music comes from the own devices).
    Destination { collection: String, own: bool },
    /// Own device `device` (named `name`): its collection `theirs` is not
    /// paired with one here.
    Pairing {
        device: String,
        name: String,
        theirs: String,
    },
    /// Someone else's music, and no collection picked for them.
    Person { id: String, name: String },
    /// Own device `device` renamed its paired collection `old` to `new`.
    Rename {
        device: String,
        name: String,
        old: String,
        new: String,
    },
}

/// What a sweep did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub placed: usize,
    /// Left in staging until their destination is chosen or reachable (or
    /// the sender is listed again, or their place comes, or a deck lets go).
    pub waiting: usize,
    pub failed: usize,
    /// The tracks left waiting for their place.
    pub held: Vec<String>,
    pub needs: BTreeSet<Need>,
}

fn parts(rel: &Path) -> Vec<String> {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

/// What a sender's catalog says: each track's collections there, and the
/// names of all its collections.
#[derive(Default)]
struct Theirs {
    of_track: BTreeMap<String, Vec<String>>,
    names: Vec<String>,
}

fn theirs(staged: &Staged) -> Option<Theirs> {
    let Into::Paired { root, .. } = &staged.into else {
        return None;
    };
    let dir = fades_syncdata::shard::device_dir(&staged.source.id);
    let catalog = fades_syncdata::scope_file::read(root, &dir).ok()??.catalog;
    let mut out = Theirs {
        names: catalog.collections.keys().cloned().collect(),
        ..Theirs::default()
    };
    for (name, uids) in catalog.collections {
        for uid in uids {
            out.of_track.entry(uid).or_default().push(name.clone());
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

    /// The destination folder of track `uid` of `staged`, or what has to
    /// be asked first. `None` with nothing to ask: not known yet.
    fn destination(&self, staged: &Staged, uid: &str) -> Result<Option<PathBuf>, Need> {
        let dests = &self.job.destinations;
        let ours = match &staged.into {
            Into::Collection(name) if dests.contains_key(&destination::key(name)) => name.clone(),
            Into::Collection(_) => {
                return Err(Need::Person {
                    id: staged.source.id.clone(),
                    name: staged.source.name.clone(),
                });
            }
            Into::Paired { pairs, .. } => {
                let Some(names) = self
                    .theirs
                    .get(staged.dir.as_str())
                    .and_then(|t| t.of_track.get(uid))
                else {
                    return Ok(None);
                };
                let found = names
                    .iter()
                    .find_map(|n| destination::paired(pairs, n, dests));
                match (found, names.first()) {
                    (Some(ours), _) => ours.to_owned(),
                    (None, Some(theirs)) => {
                        return Err(Need::Pairing {
                            device: staged.source.id.clone(),
                            name: staged.source.name.clone(),
                            theirs: theirs.clone(),
                        });
                    }
                    (None, None) => return Ok(None),
                }
            }
        };
        match dests.get(&destination::key(&ours)) {
            Some(Some(folder)) => Ok(Some(folder.clone())),
            _ => Err(Need::Destination {
                collection: ours,
                own: matches!(staged.into, Into::Paired { .. }),
            }),
        }
    }

    /// The renames the own devices made of their paired collections.
    fn renames(&self) -> Vec<Need> {
        self.job
            .senders
            .iter()
            .filter_map(|s| {
                let Into::Paired { pairs, .. } = &s.into else {
                    return None;
                };
                let names = &self.theirs.get(s.dir.as_str())?.names;
                let (old, new) = destination::renamed(pairs, names)?;
                Some(Need::Rename {
                    device: s.source.id.clone(),
                    name: s.source.name.clone(),
                    old,
                    new,
                })
            })
            .collect()
    }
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
            && destination::usable(&root)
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
    report.needs.extend(known.renames());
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
                    Waits::Sender | Waits::Loaded | Waits::Unknown => {}
                }
            }
            Resolved::Ready(ready) => place_ready(&mut access, &ready, &mut report),
        }
    }
    report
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
    /// Something must be asked first.
    Need(Need),
    /// Its collection on the sending device is not known yet.
    Unknown,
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
        let root = match self.destination(staged, uid) {
            Ok(Some(root)) => root,
            Ok(None) => return Resolved::Waits(Waits::Unknown),
            Err(need) => return Resolved::Waits(Waits::Need(need)),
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
            root,
            place,
            name: name.clone(),
        })
    }
}

/// Places one ready file.
fn place_ready(access: &mut Locked<'_>, ready: &Ready, report: &mut Report) {
    let arrival = Arrival {
        row: ready.row,
        uid: &ready.uid,
        staged: &ready.file,
        source: &ready.source,
        place: ready.place.as_deref(),
        fallback: &ready.name,
    };
    match placer::place(access, &ready.root, &arrival) {
        Ok(Placed::Waiting) => report.waiting += 1,
        Ok(Placed::Moved(_) | Placed::Joined(_)) => {
            report.placed += 1;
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

    /// Writes the catalog own device `id` published, with its collections.
    fn catalog(root: &Path, id: &str, collections: &[(&str, &[&str])]) {
        let mut published = fades_syncdata::scope_file::Published::default();
        for (name, uids) in collections {
            published.catalog.collections.insert(
                (*name).to_owned(),
                uids.iter().map(|u| (*u).to_owned()).collect(),
            );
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

        fn at(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }

        fn stage(&self, rel: &str) -> i64 {
            stage(&self.lib, &self.at("incoming"), rel)
        }
    }

    fn pairs(theirs: &str, ours: &str) -> Vec<Paired> {
        vec![Paired {
            theirs: theirs.to_owned(),
            ours: ours.to_owned(),
        }]
    }

    fn mac(b: &Bench, pairs: Vec<Paired>) -> Staged {
        Staged {
            dir: "aaa".to_owned(),
            source: source("aaa", "Mac", Origin::Sync),
            places: Some(b.at("mac-records")),
            into: Into::Paired {
                pairs,
                root: b.at("library"),
            },
        }
    }

    #[test]
    fn a_sweep_files_each_track_into_its_collection_or_says_what_to_ask() {
        let b = Bench::new();
        b.stage("aaa/u1/one.mp3");
        b.stage("share-from-bbb/u2/two.mp3");
        b.stage("zzz/u3/three.mp3");
        catalog(&b.at("library"), "aaa", &[("Techno", &["u1"])]);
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
            senders: vec![mac(&b, Vec::new()), sam.clone()],
            destinations: [
                ("club".to_owned(), Some(b.at("Club"))),
                ("friends".to_owned(), None),
            ]
            .into(),
            ..Job::default()
        };
        // Nothing paired, no collection for Sam: both asked, nothing moved.
        let first = run(&b.lib, &job);
        assert_eq!((first.placed, first.waiting), (0, 3));
        assert_eq!(
            first.needs,
            BTreeSet::from([
                Need::Pairing {
                    device: "aaa".to_owned(),
                    name: "Mac".to_owned(),
                    theirs: "Techno".to_owned()
                },
                Need::Person {
                    id: "bbb".to_owned(),
                    name: "Sam".to_owned()
                },
            ])
        );
        // Paired with Club, Sam's music into Friends (no folder yet).
        let job = Job {
            senders: vec![
                mac(&b, pairs("Techno", "Club")),
                Staged {
                    into: Into::Collection("Friends".to_owned()),
                    ..sam
                },
            ],
            ..job
        };
        let second = run(&b.lib, &job);
        assert_eq!(second.placed, 1);
        assert!(b.at("Club/Mac/Live/one.mp3").is_file());
        assert_eq!(
            second.needs,
            BTreeSet::from([Need::Destination {
                collection: "Friends".to_owned(),
                own: false
            }])
        );
        // Friends gets a folder made in one of its own: Sam's file goes
        // there.
        std::fs::create_dir_all(b.at("Mine")).expect("dir");
        let mut job = job;
        job.destinations
            .insert("friends".to_owned(), Some(b.at("Mine/Shared")));
        assert_eq!(run(&b.lib, &job).placed, 1);
        assert!(b.at("Mine/Shared/Sam/two.mp3").is_file());
        assert!(
            b.at("incoming/zzz/u3/three.mp3").is_file(),
            "no sender: kept"
        );
        // Mac renames Techno: proposed here.
        catalog(&b.at("library"), "aaa", &[("Techno 2024", &["u1"])]);
        assert_eq!(
            run(&b.lib, &job).needs,
            BTreeSet::from([Need::Rename {
                device: "aaa".to_owned(),
                name: "Mac".to_owned(),
                old: "Techno".to_owned(),
                new: "Techno 2024".to_owned()
            }])
        );
    }

    #[test]
    fn a_file_a_deck_has_loaded_or_without_its_place_waits() {
        let b = Bench::new();
        b.stage("aaa/u1/one.mp3");
        catalog(&b.at("library"), "aaa", &[("Techno", &["u1"])]);
        let loaded = b
            .at("incoming/aaa/u1/one.mp3")
            .to_string_lossy()
            .into_owned();
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b, pairs("Techno", "Club"))],
            destinations: [("club".to_owned(), Some(b.at("Club")))].into(),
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
        b.stage("aaa/u1/one.mp3");
        catalog(&b.at("library"), "aaa", &[("Techno", &["u1"])]);
        let job = Job {
            staging: b.at("incoming"),
            senders: vec![mac(&b, pairs("Techno", "Club"))],
            destinations: [("club".to_owned(), Some(b.at("Club")))].into(),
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

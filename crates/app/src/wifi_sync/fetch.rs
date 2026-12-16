//! The audio transfer worker (Wi-Fi sync, stage 2): on a thread of its own it
//! brings the planned tracks over from a paired computer, each into a
//! staging folder, files it under the sender in the received folder (at
//! the place the sender keeps it, see `crate::received`) as the app's own
//! copy, then adds the copy to this device's library with the identity it
//! was verified to have, so the computer's cues, ratings and tags apply to
//! it at once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use fades_library::clock::LocalTime;
use fades_library::received::{Origin, ReceivedFile};
use fades_library::transfer_lists::{Direction, info_line};
use fades_library::{FileFacts, Library};
use fades_wifisync::{AudioOptions, AudioProgressFn, AudioSink, Peer, StopFlag, Wanted};

use super::LibrarySource;
use super::audio::{self, Item};
use super::rules;
use super::tablet::{Fetched, Job, Phase, Shared, lock};
use crate::received::placer::{self, LibraryAccess, Source};
use crate::storage::layout::{Layout, TrackTags};
use crate::transfer_list::TransferList;

/// What a transfer needs, taken on the screen's thread.
#[derive(Debug, Clone)]
pub(crate) struct FetchJob {
    pub base: Job,
    /// The tracks to bring over (the plan's items: none of them here).
    pub items: Vec<Item>,
    /// The staging folder this computer's audio is received into.
    pub dir: PathBuf,
    /// The received folder it is filed in; `None` keeps it in `dir`.
    pub received: Option<PathBuf>,
    /// The music folder chosen: in it files are kept by their tags.
    pub layout: Option<Layout>,
    /// The computer's name, for the screen.
    pub name: String,
    /// Set when the audio comes from a person who shared playlists: the
    /// device id of the giver, so each copy is marked as received.
    pub received_from: Option<String>,
}

/// The library the copies are added to: one of this worker's own, or the
/// shared one (tests), locked only for the moment it is used.
enum Db {
    Own(Library),
    Shared(Arc<Mutex<Library>>),
}

impl Db {
    fn open(source: &LibrarySource) -> Result<Self, fades_wifisync::Error> {
        Ok(match source {
            LibrarySource::File(path) => Self::Own(Library::open(path)?),
            LibrarySource::Shared(library) => Self::Shared(Arc::clone(library)),
        })
    }

    fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T {
        match self {
            Self::Own(library) => f(library),
            Self::Shared(library) => f(&mut library.lock().unwrap_or_else(PoisonError::into_inner)),
        }
    }
}

impl LibraryAccess for Db {
    fn with<T>(&mut self, f: impl FnOnce(&mut Library) -> T) -> T {
        Self::with(self, f)
    }
}

/// Takes the verified files: names them, adds them to the library and gives
/// them the identity that was checked, never hashing them again.
struct LibrarySink {
    db: Db,
    /// Where the copies live; their final names are chosen here.
    dir: PathBuf,
    names: HashMap<String, (String, String)>,
    /// Where the sender keeps each track (see `RemoteTrack::place`).
    places: HashMap<String, String>,
    /// The received folder and the sender the copies are filed under.
    filing: Option<(PathBuf, Source)>,
    layout: Option<Layout>,
    /// The giver (device id, name) the copies are marked as received from.
    received_from: Option<(String, String)>,
    /// Where the screen's list of the tracks is told what arrived, and
    /// what it calls each track (by uid).
    shown: Shared,
    labels: HashMap<String, String>,
}

/// Where a copy went.
enum Kept {
    /// Filed in the received folder, at this place (empty: by its name).
    Placed(PathBuf, String),
    /// Kept in the staging folder (no received folder, or it cannot be
    /// reached now).
    Staged(PathBuf),
    /// The file there is this track's already.
    Here,
}

impl LibrarySink {
    /// Files the verified copy `path` of `uid`, named `name` when its place
    /// is not known.
    fn keep(&mut self, uid: &str, path: &Path, name: &str) -> std::io::Result<Kept> {
        if let Some((root, source)) = &self.filing {
            let place = self.places.get(uid).map(String::as_str);
            let place = place.filter(|p| !p.is_empty());
            let spot = match &self.layout {
                Some(layout) => {
                    let mut tags = TrackTags::read(FileFacts::read(path).tags(), Path::new(name));
                    if let Some((artist, title)) =
                        self.names.get(uid).filter(|_| tags.title.is_empty())
                    {
                        tags.artist.clone_from(artist);
                        tags.title.clone_from(title);
                    }
                    placer::spot_by_tags(&mut self.db, (layout, root), (path, uid), &tags)
                }
                None => placer::spot(&mut self.db, root, source, (path, uid), place, name),
            };
            match spot {
                Ok(Some(spot)) if spot.already => {
                    std::fs::remove_file(path)?;
                    return Ok(Kept::Here);
                }
                Ok(Some(spot)) => {
                    placer::move_file(path, &spot.path)?;
                    return Ok(Kept::Placed(spot.path, spot.place));
                }
                Ok(None) => {}
                Err(e) => return Err(other(e)),
            }
        }
        let target = audio::free_path(&self.dir, name, Path::exists);
        std::fs::rename(path, &target)?;
        Ok(Kept::Staged(target))
    }
}

fn other(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

impl LibrarySink {
    /// The screen's list: `uid` is here.
    fn arrived(&self, uid: &str) {
        let name = self.labels.get(uid).map_or(uid, String::as_str);
        lock(&self.shown).transfers.arrive(uid, name);
    }
}

impl AudioSink for LibrarySink {
    fn have(&mut self, uid: &str) -> bool {
        let here = self
            .db
            .with(|lib| lib.track_by_uid(uid))
            .ok()
            .flatten()
            .is_some();
        if here {
            self.arrived(uid);
        }
        here
    }

    fn accept(&mut self, wanted: &Wanted, path: &Path) -> std::io::Result<()> {
        let kept = self.keep_verified(wanted, path);
        if kept.is_ok() {
            self.arrived(&wanted.uid);
        }
        kept
    }
}

impl LibrarySink {
    /// Files and adds the verified copy of `wanted` at `path`.
    fn keep_verified(&mut self, wanted: &Wanted, path: &Path) -> std::io::Result<()> {
        let (artist, title) = self.names.get(&wanted.uid).cloned().unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let name = audio::file_name(&artist, &title, ext);
        let (target, place) = match self.keep(&wanted.uid, path, &name)? {
            Kept::Placed(target, place) => (target, Some(place)),
            Kept::Staged(target) => (target, None),
            Kept::Here => return Ok(()),
        };
        let sender = self.filing.as_ref().map(|(_, s)| s.id.clone());
        let added = self.db.with(|lib| {
            let facts = FileFacts::read(&target);
            let id = lib
                .add_read_files(vec![(target.clone(), facts)])
                .map_err(other)?
                .into_iter()
                .next()
                .flatten()
                .ok_or_else(|| other("the library did not take the file"))?;
            lib.set_track_uid(id, &wanted.uid).map_err(other)?;
            if let (Some(place), Some(sender)) = (place, sender) {
                let file = ReceivedFile {
                    track_id: id,
                    origin: Origin::Share,
                    sender,
                    place,
                };
                lib.mark_received_file(&file).map_err(other)?;
            }
            if let Some((device, giver)) = &self.received_from {
                lib.mark_received(id, device, giver).map_err(other)?;
                let info = info_line(Direction::Received, giver, LocalTime::now(), "Wi-Fi");
                lib.record_transfer(Direction::Received, &[id], &info)
                    .map_err(other)?;
            }
            Ok(())
        });
        if let Err(e) = added {
            // Not in the library: it would be a file nobody knows of.
            std::fs::remove_file(&target).ok();
            return Err(e);
        }
        Ok(())
    }
}

/// Who a transfer's copies are filed under: the giver (or the computer),
/// by its fingerprint.
fn sender_of(job: &FetchJob, peer: &Peer) -> Source {
    let id = job
        .received_from
        .clone()
        .unwrap_or_else(|| peer.fingerprint.to_hex());
    Source {
        short: id.chars().take(7).collect::<String>().to_uppercase(),
        id,
        name: job.name.clone(),
        origin: Origin::Share,
    }
}

/// The tracks of a transfer as the screen lists them (by uid), in the
/// order they come.
fn labels(items: &[Item]) -> Vec<(String, String)> {
    items.iter().map(|i| (i.uid.clone(), i.label())).collect()
}

/// The screen's list of a transfer of `items` that has not begun.
pub(super) fn planned(items: &[Item]) -> TransferList {
    let mut list = TransferList::new(items.len());
    list.set_waiting(labels(items), items.len());
    list
}

/// What a transfer tells the shared state as it goes: how far the file
/// is, and, when the file changes, the tracks still to come in the list.
fn progress_of(shared: &Shared, items: &[Item]) -> AudioProgressFn {
    let told = Arc::clone(shared);
    let files = labels(items);
    let at = AtomicUsize::new(usize::MAX);
    AudioProgressFn::new(move |p| {
        let mut state = lock(&told);
        if at.swap(p.index, Ordering::Relaxed) != p.index {
            let rest = files.get(p.index..).unwrap_or_default();
            state
                .transfers
                .set_waiting(rest.iter().cloned(), rest.len());
        }
        state.audio = Some(p.clone());
    })
}

/// Runs the transfer and leaves its end in the shared state.
pub(super) fn run(shared: &Shared, job: &FetchJob, peer: &Peer, stop: &StopFlag) {
    let client = job.base.client(stop.clone());
    let options = AudioOptions {
        progress: progress_of(shared, &job.items),
        ..AudioOptions::default()
    };
    let wanted: Vec<Wanted> = job
        .items
        .iter()
        .map(|i| Wanted {
            uid: i.uid.clone(),
            size: i.size,
            label: i.label(),
        })
        .collect();
    let names = job
        .items
        .iter()
        .map(|i| (i.uid.clone(), (i.artist.clone(), i.title.clone())))
        .collect();
    let places = job
        .items
        .iter()
        .map(|i| (i.uid.clone(), i.place.clone()))
        .collect();
    let filing = job
        .received
        .clone()
        .map(|root| (root, sender_of(job, peer)));
    let result = Db::open(&job.base.library).and_then(|db| {
        let mut sink = LibrarySink {
            db,
            dir: job.dir.clone(),
            names,
            places,
            filing,
            layout: job.layout.clone(),
            received_from: job
                .received_from
                .clone()
                .map(|device| (device, job.name.clone())),
            shown: Arc::clone(shared),
            labels: labels(&job.items).into_iter().collect(),
        };
        client.fetch_audio(peer, &wanted, &job.dir, &mut sink, &options)
    });
    let phase = match result {
        Ok(report) => {
            {
                let list = &mut lock(shared).transfers;
                for f in &report.failed {
                    list.fail(&f.uid, &f.label, &f.reason);
                }
            }
            job.base.tell_sender(peer, &client, None);
            Phase::Fetched(Fetched {
                name: job.name.clone(),
                received: report.received,
                skipped: report.skipped,
                failed: report.failed,
                bytes: report.bytes,
                attempts: report.attempts,
                at: SystemTime::now(),
            })
        }
        Err(e) => {
            log::warn!("wifi sync: audio: {e}");
            let failure = rules::describe(&e, job.base.ios);
            job.base.tell_sender(peer, &client, Some(&failure.message));
            Phase::Failed(failure)
        }
    };
    let mut state = lock(shared);
    state.audio = None;
    state.fetched += 1;
    state.phase = phase;
}

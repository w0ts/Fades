//! What is left to sync with each device, read from the engine's indexes
//! and from what the devices publish. One reading walks every file of every
//! shared folder, so it runs on a thread of its own, one at a time, with
//! [`GAP`] between two.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

use fades_bep::DeviceId;
use fades_bep::engine::SyncEngine;
use fades_bep::standing::{Amount, Want};
use fades_syncdata::{Take, places, scope_file, shard};

use super::device_shares::Taken;
use super::overall::Reading;

/// The least time between the starts of two readings.
const GAP: Duration = Duration::from_secs(2);

/// What a folder carries between this device and another, and what can be
/// known of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Carries {
    /// Both ways, both known from the indexes.
    Both,
    /// To this device. `held_back`: it is not let in yet, its size is still
    /// looked at.
    In { held_back: bool },
    /// This device's audio, offered to its own devices: each says what it
    /// takes and which tracks it has.
    OwnAudio,
    /// To someone else's device, which does not say what it takes.
    OutUnknown,
}

/// One device to read, with the folders shared with it.
#[derive(Debug, Clone)]
pub(super) struct Ask {
    pub id: String,
    pub peer: DeviceId,
    pub folders: Vec<(String, Carries)>,
}

/// What another own device says of this one's audio, both known: what it
/// takes, and the tracks it has audio of.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Says {
    take: Take,
    has: BTreeSet<String>,
}

/// What one device published, as last read.
#[derive(Debug, Default)]
struct Heard {
    /// The files it was read from, as they were.
    stamps: [Stamp; 3],
    says: Option<Says>,
    /// How much it takes of each collection here.
    taken: Taken,
}

impl Says {
    /// Whether the file `name` (`<track identity>/<file>`) is for it.
    fn want(&self, name: &str) -> Want {
        let uid = name.split('/').next().unwrap_or_default();
        let taken = match &self.take {
            Take::Whole => true,
            Take::Tracks(tracks) => tracks.contains(uid),
        };
        match (taken, self.has.contains(uid)) {
            (false, _) => Want::Leaves,
            (true, true) => Want::Has,
            (true, false) => Want::Takes,
        }
    }
}

/// A file's time and size: it is read again only when they change.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// What each device says, kept between readings.
type Said = BTreeMap<DeviceId, Heard>;

/// What `peer` says it takes of this device in the library folder `root`;
/// `None` when its list is not here or does not name this device.
fn take(root: &Path, own: DeviceId, peer: DeviceId) -> Option<Take> {
    let published = scope_file::read(root, &shard::device_dir(&peer.to_string())).ok()??;
    let named = shard::device_dir(&own.to_string());
    published.takes.get(&named).cloned()
}

/// The tracks `peer` says it has audio of; `None` when it published no such
/// list (an earlier version never does).
fn has(root: &Path, peer: DeviceId) -> Option<BTreeSet<String>> {
    let dir = places::records_dir(root, &peer.to_string());
    dir.join(places::PLACES_FILE)
        .is_file()
        .then(|| places::read_at(&dir).into_keys().collect())
}

/// What `peer` says, read again when a file changed since `before`.
fn heard(root: &Path, own: DeviceId, peer: DeviceId, before: Option<Heard>) -> Heard {
    let list = |id: DeviceId| scope_file::file_of(root, &shard::device_dir(&id.to_string()));
    let stamps = [
        stamp(&list(peer)),
        stamp(&places::records_dir(root, &peer.to_string()).join(places::PLACES_FILE)),
        stamp(&list(own)),
    ];
    if let Some(before) = before.filter(|b| b.stamps == stamps) {
        return before;
    }
    let take = take(root, own, peer);
    // This device's own list is large: not read for a device that says nothing.
    let lists = take.as_ref().and_then(|_| {
        let published = scope_file::read(root, &shard::device_dir(&own.to_string())).ok()??;
        Some(published.catalog)
    });
    Heard {
        stamps,
        taken: Taken::new(take.as_ref(), lists.as_ref()),
        says: take
            .zip(has(root, peer))
            .map(|(take, has)| Says { take, has }),
    }
}

/// What is left with the device of `ask`.
fn read(engine: &SyncEngine, ask: &Ask, says: Option<&Says>) -> Reading {
    let mut out = Reading {
        comparing: false,
        incoming: Some(Amount::default()),
        outgoing: Some(Amount::default()),
    };
    for (folder, carries) in &ask.folders {
        let listed = engine.peer_progress(folder, ask.peer);
        if matches!(carries, Carries::Both | Carries::In { .. }) {
            // Not shared from over there: nothing can move.
            let Some((_, sequence)) = listed.filter(|(index, _)| *index != 0) else {
                continue;
            };
            let held_back = matches!(carries, Carries::In { held_back: true });
            // The settings folder stays empty while no kind is given either
            // way: an empty index there is all there is.
            let empty_is_all = folder == fades_syncdata::FOLDER_SETTINGS;
            out.comparing |= (sequence == 0 && !empty_is_all) || held_back;
        }
        let want = |name: &str| match (carries, says) {
            (Carries::OwnAudio, Some(says)) => says.want(name),
            _ => Want::Takes,
        };
        let Some(standing) = engine.standing(folder, ask.peer, &want) else {
            continue;
        };
        let known = match carries {
            Carries::Both | Carries::In { .. } => true,
            Carries::OwnAudio => says.is_some(),
            Carries::OutUnknown => false,
        };
        out.incoming = out.incoming.map(|a| a.plus(standing.incoming));
        out.outgoing = out
            .outgoing
            .filter(|_| known)
            .map(|a| a.plus(standing.outgoing));
    }
    out
}

/// Every device asked about, with what the devices say read again where it
/// changed.
fn read_all(
    engine: &SyncEngine,
    (root, own): &(PathBuf, DeviceId),
    asks: &[Ask],
    mut said: Said,
) -> (BTreeMap<String, Reading>, Said) {
    let mut kept = Said::new();
    let mut out = BTreeMap::new();
    for ask in asks {
        let heard = heard(root, *own, ask.peer, said.remove(&ask.peer));
        out.insert(ask.id.clone(), read(engine, ask, heard.says.as_ref()));
        kept.insert(ask.peer, heard);
    }
    (out, kept)
}

/// The readings, and the one under way.
#[derive(Debug, Default)]
pub(super) struct Reader {
    readings: BTreeMap<String, Reading>,
    /// How much each device takes of the collections here (kept when the
    /// page goes: it opens again with it).
    taken: BTreeMap<String, Taken>,
    said: Said,
    started: Option<Instant>,
    running: Option<Receiver<(BTreeMap<String, Reading>, Said)>>,
}

impl Reader {
    /// What was last read of the device `id`.
    pub fn of(&self, id: &str) -> Option<Reading> {
        self.readings.get(id).copied()
    }

    /// How much the device `id` takes of the collections here.
    pub fn taken(&self, id: &str) -> Taken {
        self.taken.get(id).cloned().unwrap_or_default()
    }

    /// As if the device `id` had said so (tests of the page).
    #[cfg(test)]
    pub fn hear_taken(&mut self, id: &str, taken: Taken) {
        self.taken.insert(id.to_owned(), taken);
    }

    /// Lets go of what was read as left (the page is gone).
    pub fn forget(&mut self) {
        self.readings.clear();
    }

    /// Takes the reading that ended, and starts the next when it is time.
    pub fn follow(
        &mut self,
        engine: &Arc<SyncEngine>,
        place: (PathBuf, DeviceId),
        asks: impl FnOnce() -> Vec<Ask>,
        now: Instant,
    ) {
        if let Some(running) = &self.running {
            match running.try_recv() {
                Ok((readings, said)) => {
                    self.readings = readings;
                    self.taken = said
                        .iter()
                        .map(|(id, heard)| (id.to_string(), heard.taken.clone()))
                        .collect();
                    self.said = said;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => log::warn!("fades sync: a reading failed"),
            }
            self.running = None;
        }
        if self
            .started
            .is_some_and(|at| now.saturating_duration_since(at) < GAP)
        {
            return;
        }
        self.started = Some(now);
        let (engine, asks, said) = (Arc::clone(engine), asks(), std::mem::take(&mut self.said));
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("sync-left".into())
            .spawn(move || {
                // Nobody waits any more when the node stopped meanwhile.
                let _ = tx.send(read_all(&engine, &place, &asks, said));
            });
        match spawned {
            Ok(_) => self.running = Some(rx),
            Err(e) => log::warn!("fades sync: what is left is not read: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_sent_only_what_it_takes_and_lacks() {
        let says = |take| Says {
            take,
            has: ["u2".to_owned()].into(),
        };
        let some = says(Take::Tracks(["u1", "u2"].map(str::to_owned).into()));
        assert_eq!(some.want("u1/a.mp3"), Want::Takes);
        assert_eq!(some.want("u2/b.mp3"), Want::Has);
        assert_eq!(some.want("u3/c.mp3"), Want::Leaves);
        assert_eq!(says(Take::Whole).want("u3/c.mp3"), Want::Takes);
    }

    #[test]
    fn a_device_says_nothing_until_both_files_are_here() {
        let dir = tempfile::tempdir().expect("dir");
        let (own, peer) = (DeviceId::from_bytes([1; 32]), DeviceId::from_bytes([2; 32]));
        let says = |dir: &Path| heard(dir, own, peer, None).says;
        assert_eq!(says(dir.path()), None);
        let published = fades_syncdata::Published {
            takes: [(shard::device_dir(&own.to_string()), Take::Whole)].into(),
            ..fades_syncdata::Published::default()
        };
        scope_file::write(dir.path(), &peer.to_string(), &published).expect("written");
        let told = heard(dir.path(), own, peer, None);
        assert_eq!(told.says, None, "no list of what it has");
        assert_eq!(told.taken, Taken::new(Some(&Take::Whole), None));
        let at = places::records_dir(dir.path(), &peer.to_string());
        places::write_at(&at, &[("u1".to_owned(), "a.mp3".to_owned())].into()).expect("written");
        let heard = says(dir.path()).expect("both here");
        assert_eq!(heard.want("u1/a.mp3"), Want::Has);
        assert_eq!(heard.want("u9/z.mp3"), Want::Takes);
    }
}

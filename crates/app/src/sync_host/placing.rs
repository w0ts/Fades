//! Fades Sync's side of received music (see `crate::received`): the engine
//! keeps receiving into its staging folders, `<audio folder>/<short ID>`,
//! `share-<host>` and `share-from-<guest>`; a sweep on a worker places what
//! is whole into `<collection's folder for receiving>/<sender>/<place>`.
//! Removing a device's audio deletes the files where the library has them
//! now.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fades_bep::DeviceId;
use fades_library::received::Origin;
use fades_syncdata::places::{self, Places};

use super::settings::SyncSettings;
use super::{Outcome, SyncHost};
use crate::collections::Collections;
use crate::received::destination::{self, Base, Destinations};
use crate::received::placer::Source;
use crate::received::sweep::{self, Need, Staged};

/// How often a sweep runs again while files wait for the received folder.
const PLACE_RECHECK: Duration = Duration::from_secs(15);
/// How long a file waits for its place before it goes under its name (the
/// sender's places travel apart from its audio; an earlier version never
/// sends them). Meanwhile the track plays from staging.
const PLACE_GRACE: Duration = Duration::from_mins(5);

/// The senders whose audio may be in staging, by their staging folder:
/// the own devices (`<short ID>`), the hosts sharing playlists
/// (`share-<short ID>`) and the guests that bring audio back
/// (`share-from-<short ID>`), each with where its places file is (in the
/// host's folder `dir`).
pub(crate) fn staged_senders(settings: &SyncSettings, dir: &Path) -> Vec<Staged> {
    let mut out = Vec::new();
    let mut add = |folder: String, id: DeviceId, name: &str, origin| {
        let name = if name.trim().is_empty() {
            id.short_text()
        } else {
            name.to_owned()
        };
        let places = match origin {
            Origin::Sync => Some(places::records_dir(
                &super::library_root(dir),
                &id.to_string(),
            )),
            Origin::ShareIn => Some(super::guest_folders::in_dir(dir, id)),
            Origin::Back => Some(super::back_folders::from_dir(dir, id)),
            Origin::Share => None,
        };
        let into = match origin {
            Origin::Sync => sweep::Into::Own {
                root: super::library_root(dir),
            },
            Origin::ShareIn | Origin::Back | Origin::Share => sweep::Into::Collection(
                settings
                    .guests
                    .iter()
                    .find(|g| DeviceId::parse(&g.id).ok() == Some(id))
                    .map_or_else(String::new, |g| g.collection.clone()),
            ),
        };
        out.push(Staged {
            dir: folder,
            places,
            into,
            source: Source {
                id: id.to_string(),
                name,
                short: id.short_text(),
                origin,
            },
        });
    };
    for d in &settings.devices {
        if let Ok(id) = DeviceId::parse(&d.id) {
            add(id.short_text(), id, &d.name, Origin::Sync);
        }
    }
    for g in &settings.guests {
        if let Ok(id) = DeviceId::parse(&g.id) {
            let short = id.short_text();
            add(format!("share-{short}"), id, &g.name, Origin::ShareIn);
            add(format!("share-from-{short}"), id, &g.name, Origin::Back);
        }
    }
    out
}

/// A sweep on its worker.
pub(super) struct Placing {
    handle: std::thread::JoinHandle<sweep::Report>,
}

/// Where the placing stands.
#[derive(Default)]
pub(super) struct PlaceState {
    /// The collections as the app last handed them in (see
    /// `use_collections`).
    pub collections: Option<Collections>,
    /// The music folder chosen (see `use_root`).
    pub root: Option<PathBuf>,
    /// Each collection's folder for received music.
    pub destinations: Destinations,
    /// The music folders of this device (all its collections'), for the
    /// places it gives the files it offers.
    pub music: Vec<PathBuf>,
    /// The paths the decks have loaded (see `use_loaded`).
    pub loaded: BTreeSet<String>,
    /// What the last sweep needs the person to answer.
    pub needs: BTreeSet<Need>,
    /// The own devices' collections whose music came and are not here
    /// (by device ID, then identity).
    pub unadded: BTreeMap<String, BTreeMap<String, fades_syncdata::CollectionInfo>>,
    /// The own devices whose Fades is too old to name its collections.
    pub old: BTreeSet<String>,
    /// Folders music was placed in that join their collection (identity,
    /// folder), until the app has added them.
    pub joined: BTreeSet<(String, PathBuf)>,
    pub running: Option<Placing>,
    /// Something arrived or changed: sweep at the next chance.
    pub due: bool,
    /// The last sweep left files waiting, and when it ended.
    pub waiting: bool,
    pub at: Option<Instant>,
    /// The tracks waiting for their place, since when.
    pub held: BTreeMap<String, Instant>,
}

impl SyncHost {
    /// The collections changed (or this is the first frame): received
    /// music follows their folders for receiving. Cheap when nothing
    /// changed: compared, not copied.
    pub fn use_collections(&mut self, collections: &Collections) {
        if self.placing.collections.as_ref() == Some(collections) {
            return;
        }
        self.placing.destinations = destination::destinations(collections, &self.received_base());
        self.placing.music = collections.all_folders();
        self.placing.collections = Some(collections.clone());
        self.placing.due = true;
    }

    /// The music folder the person chose, if one is: received music goes
    /// into it from now on.
    pub fn use_root(&mut self, root: Option<&Path>) {
        if self.placing.root.as_deref() != root {
            self.placing.root = root.map(Path::to_path_buf);
            // The destinations follow at `use_collections`.
            self.placing.collections = None;
        }
    }

    /// Where a collection that says nothing receives.
    pub(crate) fn received_base(&self) -> Base {
        self.placing.root.clone().map_or_else(
            || Base::before(self.config.received_root.clone()),
            Base::chosen,
        )
    }

    /// The paths the decks have loaded now: their files are not moved
    /// until they are let go. Cheap when nothing changed.
    pub fn use_loaded<'a>(&mut self, paths: impl Iterator<Item = &'a str> + Clone) {
        let same = paths.clone().count() == self.placing.loaded.len()
            && paths.clone().all(|p| self.placing.loaded.contains(p));
        if same {
            return;
        }
        self.placing.loaded = paths.map(str::to_owned).collect();
        self.placing.due = true;
        if std::mem::take(&mut self.pairs.left_waiting) > 0 {
            self.schedule
                .note(super::schedule::Why::Arrived, Instant::now());
        }
    }

    /// An answer about received music came: sweep at the next chance.
    pub fn place_soon(&mut self) {
        self.placing.due = true;
    }

    /// What the sweeps need the person to answer before some files can be
    /// placed (only which collection someone else's music goes into).
    pub fn received_needs(&self) -> impl Iterator<Item = &Need> {
        self.placing.needs.union(&self.moving.needs)
    }

    /// The own devices' collections whose music waits because they are not
    /// added here (device ID, then identity).
    pub fn unadded(&self) -> &BTreeMap<String, BTreeMap<String, fades_syncdata::CollectionInfo>> {
        &self.placing.unadded
    }

    /// The own devices (names) whose music waits for Fades to be updated
    /// there.
    pub fn too_old(&self) -> &BTreeSet<String> {
        &self.placing.old
    }

    /// The collections with a folder the sweep placed music in that is not
    /// one of theirs: `collections` with those folders added, when any is
    /// missing. Taken once.
    pub fn joined_folders(&mut self, collections: &Collections) -> Option<Collections> {
        let joined = std::mem::take(&mut self.placing.joined);
        let mut next = collections.clone();
        for (id, folder) in joined {
            let Some(i) = next.index_of_id(&id) else {
                continue;
            };
            if next.list()[i].folders.iter().any(|f| folder.starts_with(f)) {
                continue;
            }
            // In the music folder chosen nothing is marked: it follows that.
            let with = if self.placing.root.is_some() {
                next.with_folder(i, folder)
            } else {
                next.with_receive(i, Some(folder))
            };
            if let Some(with) = with {
                next = with;
            }
        }
        (&next != collections).then_some(next)
    }

    /// The folders whose files are kept under who sent them. In the music
    /// folder chosen they are kept by their tags, like any other.
    pub(crate) fn receive_roots(&self) -> Vec<PathBuf> {
        if self.placing.root.is_some() {
            return Vec::new();
        }
        self.placing.destinations.folders()
    }

    /// Ends a sweep that finished and starts one when due: after arrivals
    /// and rounds, when the settings changed (a name), and every
    /// [`PLACE_RECHECK`] while files wait. Never while a round runs.
    pub(super) fn place_received(
        &mut self,
        settings: &SyncSettings,
        now: Instant,
        out: &mut Outcome,
    ) {
        if let Some(placing) = self.placing.running.take_if(|p| p.handle.is_finished()) {
            match placing.handle.join() {
                Ok(report) => {
                    out.library_changed |= report.placed > 0;
                    self.placing.waiting = report.waiting > 0;
                    self.placing.needs = report.needs;
                    self.placing.unadded = report.unadded;
                    self.placing.old = report.old;
                    self.placing.joined.extend(report.joined);
                    let held = &mut self.placing.held;
                    held.retain(|uid, _| report.held.contains(uid));
                    for uid in report.held {
                        held.entry(uid).or_insert(now);
                    }
                    if report.placed > 0 {
                        self.audio_due = true;
                        // The own devices are told what is here now.
                        if settings.devices.iter().any(|d| settings.takes_part(d)) {
                            self.schedule.note(super::schedule::Why::Edited, now);
                        }
                    }
                }
                Err(_) => log::warn!("fades sync: the received files sweep stopped"),
            }
            self.placing.at = Some(now);
        }
        let again = self.placing.waiting
            && self
                .placing
                .at
                .is_none_or(|at| now.saturating_duration_since(at) >= PLACE_RECHECK);
        if self.placing.running.is_some() || self.schedule.running() || !(self.placing.due || again)
        {
            return;
        }
        let (Some(lib), Some(staging), Some(dir)) = (
            self.library.clone(),
            self.config.audio_dir.clone(),
            self.config.dir.clone(),
        ) else {
            return;
        };
        self.placing.due = false;
        let job = sweep::Job {
            staging,
            senders: staged_senders(settings, &dir),
            destinations: self.placing.destinations.clone(),
            impatient: self
                .placing
                .held
                .iter()
                .filter(|(_, since)| now.saturating_duration_since(**since) >= PLACE_GRACE)
                .map(|(uid, _)| uid.clone())
                .collect(),
            loaded: self.placing.loaded.clone(),
            hurry: false,
            base: self.received_base(),
        };
        let spawned = std::thread::Builder::new()
            .name("received sweep".to_owned())
            .spawn(move || sweep::run(&lib, &job));
        match spawned {
            Ok(handle) => self.placing.running = Some(Placing { handle }),
            Err(e) => log::warn!("fades sync: no sweep of the received files: {e}"),
        }
    }

    /// Writes where each file this device sends sits in its music folders
    /// (`places.json`), for the receivers to file them the same way: for
    /// the own devices beside its catalog in the library folder `dir`
    /// (every track with a file, so the places are there before any audio
    /// is offered, and only while an own device takes part), for a guest in
    /// its cut, for a host in what goes back to it (the files `plan`
    /// offers). Read only: nothing of the files is touched.
    pub(super) fn publish_places(
        &self,
        lib: &mut fades_library::Library,
        (settings, dir, own): (&SyncSettings, &Path, DeviceId),
        plan: Option<&super::shares::AudioPlan>,
    ) {
        let root = self.receive_roots();
        let place = |files: &[(String, String, u64)]| places_of(files, &self.placing.music, &root);
        let write = |at: PathBuf, places: &Places| {
            if let Err(e) = places::write_at(&at, places) {
                log::warn!("fades sync: places: {e}");
            }
        };
        if settings.devices.iter().any(|d| settings.takes_part(d)) {
            match fades_syncdata::scope_db::audio_files(lib.sync_connection()) {
                Ok(files) => write(
                    places::records_dir(&super::library_root(dir), &own.to_string()),
                    &place(&files),
                ),
                Err(e) => log::warn!("fades sync: places: {e}"),
            }
        }
        let Some(plan) = plan else { return };
        for (guest, files) in &plan.guest_send {
            let at = super::guest_folders::out_dir(dir, *guest);
            if at.is_dir() {
                write(at, &place(&sent(files)));
            }
        }
        for (host, files) in &plan.back_send {
            let at = super::back_folders::out_dir(dir, *host);
            if at.is_dir() {
                write(at, &place(&sent(files)));
            }
        }
    }

    /// Waits for a sweep that runs (the app is closing).
    pub(super) fn end_placing(&mut self) {
        if let Some(placing) = self.placing.running.take() {
            crate::bounded::run_within("received sweep", crate::bounded::QUIT_WAIT, move || {
                drop(placing.handle.join());
            });
        }
    }

    /// A file that arrived for a track whose file is here already (another
    /// sender brought it first): no second row; the copy goes.
    pub(super) fn already_here(lib: &fades_library::Library, uid: &str, path: &Path) -> bool {
        let text = path.to_string_lossy();
        let held = lib
            .rows_of_uid(uid)
            .unwrap_or_default()
            .into_iter()
            .any(|(_, p)| {
                !fades_syncdata::is_placeholder(&p)
                    && p != text
                    && fades_library::drives::file_of(&p).is_file()
            });
        if held {
            let _ = std::fs::remove_file(path);
            if let Some(folder) = path.parent() {
                let _ = std::fs::remove_dir(folder);
            }
        }
        held
    }
}

/// The places of the tracks' files (identity, path, size): the path inside
/// the outermost music folder (or the destination folder for received
/// music) holding each, else its name; one per track.
pub(crate) fn places_of(
    files: &[(String, String, u64)],
    music: &[PathBuf],
    received: &[PathBuf],
) -> Places {
    let mut out = Places::new();
    for (uid, path, _) in files {
        out.entry(uid.clone())
            .or_insert_with(|| fades_library::received::place_of(path, music, received));
    }
    out
}

/// The files of a folder's send map (`<uid>/<file>` → path) as
/// (identity, path, size) for `places_of`.
fn sent(files: &BTreeMap<String, PathBuf>) -> Vec<(String, String, u64)> {
    files
        .iter()
        .filter_map(|(name, path)| {
            let uid = name.split('/').next()?;
            Some((uid.to_owned(), path.to_string_lossy().into_owned(), 0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_host::guests::Guest;
    use crate::sync_host::settings::SyncDevice;

    #[test]
    fn the_places_given_are_inside_the_music_folders() {
        let file = |uid: &str, path: &str| (uid.to_owned(), path.to_owned(), 0);
        let files = [
            file("u1", "/m/Music/Techno/a.mp3"),
            file("u2", "/elsewhere/b.mp3"),
            file("u3", "/m/Received/Bob/House/c.mp3"),
            file("u1", "/m/Music/a copy.mp3"),
        ];
        let got = places_of(
            &files,
            &[PathBuf::from("/m/Music")],
            &[PathBuf::from("/m/Received")],
        );
        assert_eq!(got["u1"], "Techno/a.mp3");
        assert_eq!(got["u2"], "b.mp3");
        assert_eq!(got["u3"], "Bob/House/c.mp3");
    }

    #[test]
    fn each_staging_folder_names_its_sender() {
        let mac = DeviceId::from_bytes([2; 32]);
        let sam = DeviceId::from_bytes([3; 32]);
        let settings = SyncSettings {
            devices: vec![SyncDevice {
                id: mac.to_string(),
                name: "Studio Mac".to_owned(),
                ..SyncDevice::default()
            }],
            guests: vec![Guest {
                id: sam.to_string(),
                ..Guest::default()
            }],
            ..SyncSettings::default()
        };
        let staged = staged_senders(&settings, Path::new("/sync"));
        let dirs: Vec<(&str, &str, Origin)> = staged
            .iter()
            .map(|s| (s.dir.as_str(), s.source.name.as_str(), s.source.origin))
            .collect();
        let short = sam.short_text();
        assert_eq!(
            dirs,
            [
                (mac.short_text().as_str(), "Studio Mac", Origin::Sync),
                (
                    format!("share-{short}").as_str(),
                    short.as_str(),
                    Origin::ShareIn
                ),
                (
                    format!("share-from-{short}").as_str(),
                    short.as_str(),
                    Origin::Back
                ),
            ]
        );
    }
}

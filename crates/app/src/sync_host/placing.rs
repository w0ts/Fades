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
use super::{Outcome, SyncHost, audio};
use crate::collections::Collections;
use crate::received::destination::{self, Destinations};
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
            Origin::Sync => sweep::Into::Paired {
                pairs: settings
                    .devices
                    .iter()
                    .find(|d| DeviceId::parse(&d.id).ok() == Some(id))
                    .map_or_else(Vec::new, |d| d.collections.clone()),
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
    /// Each collection's folder for received music.
    pub destinations: Destinations,
    /// The music folders of this device (all its collections'), for the
    /// places it gives the files it offers.
    pub music: Vec<PathBuf>,
    /// The paths the decks have loaded (see `use_loaded`).
    pub loaded: BTreeSet<String>,
    /// What the last sweep needs the person to answer.
    pub needs: BTreeSet<Need>,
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
        self.placing.destinations = destination::destinations(collections);
        self.placing.music = collections.all_folders();
        self.placing.collections = Some(collections.clone());
        self.placing.due = true;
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
    }

    /// An answer about received music came: sweep at the next chance.
    pub fn place_soon(&mut self) {
        self.placing.due = true;
    }

    /// What the sweeps need the person to answer before some files can be
    /// placed (a collection's folder, a pairing, a person's collection, a
    /// rename to follow).
    pub fn received_needs(&self) -> impl Iterator<Item = &Need> {
        self.placing.needs.union(&self.moving.needs)
    }

    /// The destination folders for received music now.
    pub(crate) fn receive_roots(&self) -> Vec<PathBuf> {
        destination::folders(&self.placing.destinations)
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
                    let held = &mut self.placing.held;
                    held.retain(|uid, _| report.held.contains(uid));
                    for uid in report.held {
                        held.entry(uid).or_insert(now);
                    }
                    if report.placed > 0 {
                        self.audio_due = true;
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

    /// Deletes the audio sync brought from device `id` for the tracks
    /// `uids` (the person chose to remove them with their lists): the files
    /// the engine lists in its staging folder (and in the folder of earlier
    /// versions), and the received files of that device where the library
    /// has them now; never another file. The engine forgets them, so they
    /// come again if the tracks are taken again. The rows become stand-ins.
    pub fn remove_audio(&mut self, id: &str, uids: &BTreeSet<String>) {
        let Ok(peer) = DeviceId::parse(id) else {
            return;
        };
        let mut gone = Vec::new();
        if let (Some(running), Some(audio_dir)) = (&self.running, self.config.audio_dir.clone()) {
            let (folder, path) = audio::receive_folder(peer, &audio_dir);
            let names = audio::files_of(&running.engine.local_files(&folder), uids);
            let legacy = self
                .config
                .legacy_audio_dir
                .as_ref()
                .map(|l| l.join(peer.short_text()));
            for dir in std::iter::once(path).chain(legacy) {
                for name in &names {
                    remove_file(&dir.join(name), &dir, &mut gone);
                }
            }
            running.engine.forget(&folder, &names);
        }
        if let Some(lib) = self.library.clone() {
            let lib = lib
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match lib.received_files_of(&peer.to_string()) {
                Ok(files) => {
                    let mine: Vec<_> = files
                        .into_iter()
                        .filter(|f| f.uid.as_ref().is_some_and(|u| uids.contains(u)))
                        .filter(|f| !fades_syncdata::is_placeholder(&f.path))
                        .collect();
                    for f in &mine {
                        let file = PathBuf::from(&f.path);
                        let dir = file.parent().map_or_else(PathBuf::new, Path::to_path_buf);
                        remove_file(&file, &dir, &mut gone);
                    }
                    let ids: Vec<i64> = mine.iter().map(|f| f.track_id).collect();
                    if let Err(e) = lib.forget_received_files(&ids) {
                        log::warn!("fades sync: received files: {e}");
                    }
                }
                Err(e) => log::warn!("fades sync: received files: {e}"),
            }
        }
        self.unlink.extend(gone);
        self.audio_due = true;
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

/// Removes a received file and, when it is left empty, its folder (not
/// `stop`); a removed file's path is added to `gone`.
fn remove_file(file: &Path, stop: &Path, gone: &mut Vec<String>) {
    if !file.is_file() {
        return;
    }
    match std::fs::remove_file(file) {
        Ok(()) => gone.push(file.to_string_lossy().into_owned()),
        Err(e) => log::warn!("fades sync: {}: {e}", file.display()),
    }
    if let Some(parent) = file.parent().filter(|p| *p != stop) {
        let _ = std::fs::remove_dir(parent);
    }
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

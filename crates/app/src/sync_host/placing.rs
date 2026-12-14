//! Fades Sync's side of received music (see `crate::received`): the engine
//! keeps receiving into its staging folders, `<audio folder>/<short ID>`,
//! `share-<host>` and `share-from-<guest>`; a sweep on a worker places what
//! is whole into `<received folder>/<sender>/<place>`. Removing a device's
//! audio deletes the files where the library has them now.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fades_bep::DeviceId;
use fades_library::received::Origin;

use super::settings::SyncSettings;
use super::{Outcome, SyncHost, audio};
use crate::received::placer::Source;
use crate::received::sweep::{self, Staged};

/// How often a sweep runs again while files wait for the received folder.
const PLACE_RECHECK: Duration = Duration::from_secs(15);

/// The senders whose audio may be in staging, by their staging folder:
/// the own devices (`<short ID>`), the hosts sharing playlists
/// (`share-<short ID>`) and the guests that bring audio back
/// (`share-from-<short ID>`).
pub(crate) fn staged_senders(settings: &SyncSettings) -> Vec<Staged> {
    let mut out = Vec::new();
    let mut add = |dir: String, id: DeviceId, name: &str, origin| {
        let name = if name.trim().is_empty() {
            id.short_text()
        } else {
            name.to_owned()
        };
        out.push(Staged {
            dir,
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
    /// The received folder in use (the app hands it in), else the config's.
    pub root: Option<PathBuf>,
    /// The places the senders gave (see `places`): sender → uid → place.
    pub places: BTreeMap<String, BTreeMap<String, String>>,
    pub running: Option<Placing>,
    /// Something arrived or changed: sweep at the next chance.
    pub due: bool,
    /// The last sweep left files waiting, and when it ended.
    pub waiting: bool,
    pub at: Option<Instant>,
}

impl SyncHost {
    /// The received folder files go to now.
    pub(crate) fn received_root(&self) -> Option<PathBuf> {
        self.placing
            .root
            .clone()
            .or_else(|| self.config.received.clone())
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
        let (Some(lib), Some(staging), Some(root)) = (
            self.library.clone(),
            self.config.audio_dir.clone(),
            self.received_root(),
        ) else {
            return;
        };
        self.placing.due = false;
        let job = sweep::Job {
            staging,
            root,
            senders: staged_senders(settings),
            places: self.placing.places.clone(),
        };
        let spawned = std::thread::Builder::new()
            .name("received sweep".to_owned())
            .spawn(move || sweep::run(&lib, &job));
        match spawned {
            Ok(handle) => self.placing.running = Some(Placing { handle }),
            Err(e) => log::warn!("fades sync: no sweep of the received files: {e}"),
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
        let staged = staged_senders(&settings);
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

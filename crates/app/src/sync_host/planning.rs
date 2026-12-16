//! Working out the audio folders, on a thread of its own: on a large
//! library it takes longer than a frame, and it follows every round.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_bep::DeviceId;
use fades_bep::engine::SyncEngine;
use fades_library::Library;
use fades_syncdata::places::{self, Places};

use super::placing::places_of;
use super::removals::Apart;
use super::schedule::Why;
use super::settings::SyncSettings;
use super::shares::{self, AudioPlan};
use super::{AUDIO_RECHECK, PROBE, SyncHost};

/// What the audio folders are worked out from.
pub(super) struct Work {
    pub settings: SyncSettings,
    pub takes: fades_syncdata::Takes,
    pub apart: Apart,
    pub dir: PathBuf,
    pub own: DeviceId,
    pub audio_dir: Option<PathBuf>,
    pub engine: Arc<SyncEngine>,
    /// This device's music folders, and those for received music.
    pub music: Vec<PathBuf>,
    pub received: Vec<PathBuf>,
}

impl Work {
    pub fn run(&self, lib: &mut Library) -> Result<AudioPlan, String> {
        let plan = shares::plan(
            lib,
            &self.settings,
            (&self.takes, &self.apart),
            &self.dir,
            self.own,
            self.audio_dir.as_deref(),
            &self.engine,
        );
        self.publish_places(lib, plan.as_ref().ok());
        plan
    }

    /// Writes where each file this device sends sits in its music folders
    /// (`places.json`), for the receivers to file them the same way: for
    /// the own devices beside its catalog in the library folder (every
    /// track with a file, so the places are there before any audio is
    /// offered, and only while an own device takes part), for a guest in
    /// its cut, for a host in what goes back to it (the files `plan`
    /// offers). Read only: nothing of the files is touched.
    fn publish_places(&self, lib: &mut Library, plan: Option<&AudioPlan>) {
        let (settings, dir) = (&self.settings, &self.dir);
        let place = |files: &[(String, String, u64)]| places_of(files, &self.music, &self.received);
        if settings.devices.iter().any(|d| settings.takes_part(d)) {
            match fades_syncdata::scope_db::audio_files(lib.sync_connection()) {
                Ok(files) => write(
                    &places::records_dir(&super::library_root(dir), &self.own.to_string()),
                    &place(&files),
                ),
                Err(e) => log::warn!("fades sync: places: {e}"),
            }
        }
        let Some(plan) = plan else { return };
        for (guest, files) in &plan.guest_send {
            let at = super::guest_folders::out_dir(dir, *guest);
            if at.is_dir() {
                write(&at, &place(&sent(files)));
            }
        }
        for (host, files) in &plan.back_send {
            let at = super::back_folders::out_dir(dir, *host);
            if at.is_dir() {
                write(&at, &place(&sent(files)));
            }
        }
    }
}

fn write(at: &Path, places: &Places) {
    if let Err(e) = places::write_at(at, places) {
        log::warn!("fades sync: places: {e}");
    }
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

/// The folders being worked out, and what for.
#[derive(Debug)]
pub(super) struct Planning {
    handle: JoinHandle<Result<AudioPlan, String>>,
    settings: SyncSettings,
    engine: Arc<SyncEngine>,
}

impl SyncHost {
    /// Works the audio folders out again when due: after a round or a
    /// change of the settings, and every `AUDIO_RECHECK` while a receive
    /// folder waits for the other device's list of files (its size is
    /// checked before anything is let in). The progress lines follow every
    /// few seconds. Never while a round holds the library, and no round
    /// begins meanwhile.
    pub(super) fn plan_audio(&mut self, settings: &SyncSettings, now: Instant) {
        let ended = self.planning.take_if(|p| p.handle.is_finished());
        if self.planning.is_some() {
            return;
        }
        let planned = ended.is_some();
        if let Some(ended) = ended {
            self.take_plan(ended, settings, now);
        }
        let since =
            |at: Option<Instant>| at.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        if self.schedule.running() {
            return;
        }
        let due =
            self.audio_due || (self.audio.pending() && since(self.audio_planned) >= AUDIO_RECHECK);
        // What was just worked out is followed first.
        if due && !planned {
            self.start_planning(settings, now);
            return;
        }
        if !planned && since(self.audio_read) < PROBE {
            return;
        }
        let Some(engine) = self.running.as_ref().map(|r| Arc::clone(&r.engine)) else {
            return;
        };
        self.audio_read = Some(now);
        let lines = shares::progress(&self.audio, &engine, &mut self.transfers);
        self.log_audio(&lines);
        self.audio_lines = lines;
        self.update_folders(settings);
    }

    fn start_planning(&mut self, settings: &SyncSettings, now: Instant) {
        let (Some(engine), Some(dir), Some(own), Some(lib)) = (
            self.running.as_ref().map(|r| Arc::clone(&r.engine)),
            self.config.dir.clone(),
            self.device_id(),
            self.library.clone(),
        ) else {
            return;
        };
        let work = Work {
            settings: settings.clone(),
            takes: self.takes_now(settings),
            apart: self.apart(),
            dir,
            own,
            audio_dir: self.config.audio_dir.clone(),
            engine: Arc::clone(&engine),
            music: self.placing.music.clone(),
            received: self.receive_roots(),
        };
        self.audio_due = false;
        self.audio_planned = Some(now);
        let spawned = std::thread::Builder::new()
            .name("audio folders".to_owned())
            .spawn(move || work.run(&mut lib.lock().unwrap_or_else(PoisonError::into_inner)));
        match spawned {
            Ok(handle) => {
                self.planning = Some(Planning {
                    handle,
                    settings: settings.clone(),
                    engine,
                });
            }
            Err(e) => log::warn!("fades sync: audio: {e}"),
        }
    }

    /// The folders as worked out; again, when the settings or the node
    /// changed meanwhile.
    fn take_plan(&mut self, ended: Planning, settings: &SyncSettings, now: Instant) {
        let same_node = self
            .running
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.engine, &ended.engine));
        if !same_node || ended.settings != *settings {
            self.audio_due = true;
            return;
        }
        match ended.handle.join() {
            Ok(Ok(plan)) => {
                if plan != self.audio {
                    let waited = self.waits_for();
                    self.audio = plan;
                    self.followed = None;
                    // The sender's card says what does not fit here.
                    if self.waits_for() != waited {
                        self.schedule.note(Why::Asked, now);
                    }
                }
            }
            Ok(Err(e)) => log::warn!("fades sync: audio: {e}"),
            Err(_) => log::warn!("fades sync: audio: working the folders out stopped"),
        }
    }

    /// Waits for the thread (the app is closing).
    pub(super) fn end_planning(&mut self) {
        if let Some(planning) = self.planning.take() {
            crate::bounded::run_within("audio folders", crate::bounded::QUIT_WAIT, move || {
                drop(planning.handle.join());
            });
        }
    }
}

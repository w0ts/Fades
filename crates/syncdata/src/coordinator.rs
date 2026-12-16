//! The coordinator: export, wait for the engine, import, on a worker thread.
//!
//! [`SyncData`] knows nothing about sockets. It talks to the sync engine
//! through the small [`SyncTransport`] trait (publish a folder's changes,
//! wait until the peers' changes have arrived), so tests use a fake that
//! copies files between two temp directories, and [`EngineTransport`] adapts
//! a real `fades_bep::SyncEngine`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fades_bep::engine::SyncEngine;
use fades_bep::{CancelToken, DeviceId};
use fades_library::Library;
use fades_library::backup::KEEPS_BACKUPS;

use crate::capture::capture_in_turns;
use crate::db;
use crate::error::{Error, Result};
use crate::exporter::{ExportOptions, ExportReport, Exporter};
use crate::importer::{ImportOptions, ImportOutcome, ImportPlan, Importer};
use crate::policy::FOLDER_CATALOG;
use crate::policy::{FOLDER_LIBRARY, FOLDER_SETTINGS};
use crate::scope::Catalog;
use crate::scope_file::{self, Published, Summary, Takes};
use crate::settings::{self, Ledger, SettingsPack, SettingsStore, Switches};
use crate::share_back::{self, BackOut};
use crate::share_export::{self, GuestShare};
use crate::share_in::Gate;
use crate::share_intake::{self, Intake, IntakeReport};
use crate::turns::Turns;

/// How a wait for the peers ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// The peers' changes for the folder have arrived (nothing new for a
    /// quiet while).
    Settled,
    /// The time ran out first; what arrived so far is imported anyway.
    TimedOut,
    /// No peer is connected.
    NoPeers,
}

/// What the coordinator needs from the sync engine.
pub trait SyncTransport: Send + Sync {
    /// Makes this device's changes in `folder` visible to the peers (a rescan).
    fn publish(&self, folder: &str) -> std::result::Result<(), String>;
    /// Waits until the peers' changes for `folder` have arrived, for at most
    /// `timeout`. Must return soon after `cancel` is set.
    fn wait_for_peers(
        &self,
        folder: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> std::result::Result<Wait, String>;
}

/// This library as the other devices' pickers see it, and what this device
/// takes from each of them: the app works it out (it owns the collections
/// and evaluates smart lists) from the library, on the round's thread,
/// before the export.
pub trait ScopeSource: Send + Sync + std::fmt::Debug {
    /// The catalog (smart matches and collection members filled in) and
    /// each track's audio size here. An error stops the round: the files
    /// published before are kept.
    fn catalog(
        &self,
        lib: &mut Library,
    ) -> std::result::Result<(Catalog, BTreeMap<String, u64>), String>;
    /// What this device takes from each listed device (by its ID).
    fn takes(&self) -> Takes;
    /// What this device gives each other one (by its directory name), to
    /// publish; `None`: not said, as an earlier version.
    fn gives(&self) -> Option<crate::given::Gives> {
        None
    }
    /// The summary this device publishes, with what only the app knows
    /// added (what it shares with each own device, whether it syncs).
    fn summary(&self, summary: Summary) -> Summary {
        summary
    }
}

/// [`SyncTransport`] for a running `fades_bep::SyncEngine`. A folder counts as
/// settled when the engine's and every listed peer's index position have not
/// moved for `quiet`. Not verified against a real network.
#[derive(Debug)]
pub struct EngineTransport {
    engine: Arc<SyncEngine>,
    peers: Vec<DeviceId>,
    quiet: Duration,
}

impl EngineTransport {
    pub fn new(engine: Arc<SyncEngine>, peers: Vec<DeviceId>) -> Self {
        Self {
            engine,
            peers,
            quiet: Duration::from_secs(3),
        }
    }

    #[must_use]
    pub fn with_quiet(mut self, quiet: Duration) -> Self {
        self.quiet = quiet;
        self
    }

    fn position(&self, folder: &str) -> Vec<i64> {
        let mut v = vec![self.engine.status(folder).map_or(-1, |s| s.max_sequence)];
        v.extend(
            self.peers
                .iter()
                .map(|p| self.engine.peer_progress(folder, *p).map_or(-1, |(_, s)| s)),
        );
        v
    }
}

impl SyncTransport for EngineTransport {
    fn publish(&self, folder: &str) -> std::result::Result<(), String> {
        self.engine
            .rescan(folder)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn wait_for_peers(
        &self,
        folder: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> std::result::Result<Wait, String> {
        if self.peers.is_empty() {
            return Ok(Wait::NoPeers);
        }
        let start = Instant::now();
        let (mut last, mut since) = (self.position(folder), Instant::now());
        while start.elapsed() < timeout {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(200));
            let now = self.position(folder);
            if now != last {
                (last, since) = (now, Instant::now());
            } else if since.elapsed() >= self.quiet {
                return Ok(Wait::Settled);
            }
        }
        Ok(Wait::TimedOut)
    }
}

/// Where the data lives and who this device is.
#[derive(Debug, Clone)]
pub struct SyncConfig {
    /// This device's ID.
    pub device: String,
    pub device_name: String,
    /// The directory of the `fades-library` folder.
    pub library_root: PathBuf,
    /// The directory of the `fades-settings` folder.
    pub settings_root: PathBuf,
    /// Where safety copies of the library go.
    pub backup_dir: PathBuf,
    pub switches: Switches,
    /// The kinds taken of a device that does not say what it gives (an
    /// earlier version): this device's own switches.
    pub before: Switches,
    /// The library travels (off: a round does the settings only).
    pub library: bool,
    /// How long to wait for the peers per folder.
    pub wait: Duration,
    /// Work out the identity of tracks that have none (reads their files).
    pub identify: bool,
    /// The catalog this device publishes and what it takes from each
    /// listed device (`None`: nothing published, everything taken).
    pub scope: Option<Arc<dyn ScopeSource>>,
    /// The directory of the small catalog folder (the summaries the
    /// pickers show, shared before a choice is made); `None`: none.
    pub catalog_root: Option<PathBuf>,
    /// Playlists shared with someone else, and shares received from a host.
    pub shares: Shares,
}

/// The sharing with people who are not this person's own devices (see
/// `share_export`). Empty: nothing is cut and nothing is read, a round is
/// exactly what it was before.
#[derive(Debug, Clone, Default)]
pub struct Shares {
    /// One cut per guest, written after the export and offered send-only.
    pub out: Vec<GuestShare>,
    /// Shares hosts offer this device: taken into the library after the
    /// import.
    pub receive: Vec<Incoming>,
    /// This device and the person's other own devices: what they wrote is
    /// theirs, and no share takes it over.
    pub mine: BTreeSet<String>,
    /// Guests with Read and write: what each sends back is taken in
    /// (`share_intake`), before the export.
    pub intake: Vec<Intake>,
    /// Hosts that gave this device Read and write: what goes back to each
    /// (`share_back`).
    pub back: Vec<BackOut>,
}

/// A host's share as it arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// The folder's directory (`share.json` and the host's `records/`).
    pub dir: PathBuf,
    /// The host's device ID.
    pub host: String,
    /// The host's keys of the lists the person accepted.
    pub accepted: BTreeSet<String>,
}

/// What a run is doing, for the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Exporting,
    Exported {
        lines: usize,
    },
    Waiting {
        folder: String,
    },
    Importing,
    Imported {
        files: usize,
        changed: usize,
        issues: usize,
    },
    /// The import would remove a lot: nothing was applied; ask the user and
    /// run again with `confirmed`.
    NeedsConfirm(ImportPlan),
    SettingsApplied {
        changes: usize,
    },
    Done,
    Failed(String),
}

/// Options of one run.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    /// The user confirmed a large removal that an earlier run reported.
    pub confirmed: bool,
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncSummary {
    pub export: ExportReport,
    pub import: Option<ImportOutcome>,
    /// The shares received from hosts, one outcome per share folder read.
    pub shares_in: Vec<ImportOutcome>,
    /// What was taken back from guests, one report per guest.
    pub shares_back: Vec<IntakeReport>,
    pub settings_changes: usize,
    pub waits: Vec<(String, Wait)>,
}

/// Runs Fades Sync's data side.
pub struct SyncData {
    config: SyncConfig,
    library: Arc<Mutex<Library>>,
    transport: Arc<dyn SyncTransport>,
    settings: Option<Arc<dyn SettingsStore>>,
    /// Taken before every step that holds the library (see `lock`).
    pacer: Option<fades_bep::pace::Pacer>,
}

/// The library, held for one step of a round at the application's pace:
/// the turn is taken before the library is locked and given back after.
struct Held<'a> {
    // Dropped first: the library is free before the turn goes back.
    lib: std::sync::MutexGuard<'a, Library>,
    _turn: Option<Box<dyn std::any::Any>>,
}

impl std::ops::Deref for Held<'_> {
    type Target = Library;
    fn deref(&self) -> &Library {
        &self.lib
    }
}

impl std::ops::DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Library {
        &mut self.lib
    }
}

impl std::fmt::Debug for SyncData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncData")
            .field("device", &self.config.device)
            .finish_non_exhaustive()
    }
}

/// A run on its worker thread.
#[derive(Debug)]
pub struct SyncHandle {
    cancel: CancelToken,
    thread: Option<JoinHandle<Result<SyncSummary>>>,
}

impl SyncHandle {
    /// Asks the run to stop; it ends at the next step.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Waits for the run and gives its result.
    pub fn join(mut self) -> Result<SyncSummary> {
        match self.thread.take().map(JoinHandle::join) {
            Some(Ok(result)) => result,
            _ => Err(Error::Invalid("the sync thread panicked".into())),
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

impl SyncData {
    pub fn new(
        config: SyncConfig,
        library: Arc<Mutex<Library>>,
        transport: Arc<dyn SyncTransport>,
        settings: Option<Arc<dyn SettingsStore>>,
    ) -> Self {
        Self {
            config,
            library,
            transport,
            settings,
            pacer: None,
        }
    }

    /// The round with every step that holds the library taken at the pace
    /// of `pacer` (waiting for the other devices holds no turn).
    #[must_use]
    pub fn with_pacer(mut self, pacer: fades_bep::pace::Pacer) -> Self {
        self.pacer = Some(pacer);
        self
    }

    fn lock(&self) -> Result<Held<'_>> {
        let turn = fades_bep::pace::turn(self.pacer.as_ref());
        let lib = self
            .library
            .lock()
            .map_err(|_| Error::Invalid("the library lock is poisoned".into()))?;
        Ok(Held { lib, _turn: turn })
    }

    /// One round on the calling thread: export, publish, wait, import.
    pub fn run_once(
        &self,
        opts: RunOptions,
        cancel: &CancelToken,
        on: &(dyn Fn(Progress) + Sync),
    ) -> Result<SyncSummary> {
        let result = self.run_inner(opts, cancel, on);
        match &result {
            Ok(_) => on(Progress::Done),
            Err(e) => on(Progress::Failed(e.to_string())),
        }
        result
    }

    fn check(cancel: &CancelToken) -> Result<()> {
        if cancel.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// This device's lists, worked out when the records or the catalog are
    /// shared: the small summary every connecting device's picker reads is
    /// written, and the full catalog with what this device takes goes with
    /// the records.
    fn catalog(&self) -> Result<Option<Published>> {
        let c = &self.config;
        let Some(source) = c
            .scope
            .as_ref()
            .filter(|_| c.library || c.catalog_root.is_some())
        else {
            return Ok(None);
        };
        let mut lib = self.lock()?;
        let (catalog, sizes) = source.catalog(&mut lib).map_err(|e| {
            Error::Invalid(format!("the list of playlists cannot be worked out: {e}"))
        })?;
        if let Some(root) = &c.catalog_root {
            let summary = source.summary(Summary::of(&catalog, &sizes));
            scope_file::write_summary(root, &c.device, &summary)?;
        }
        let takes = scope_file::agreed(&c.library_root, &c.device, &source.takes());
        Ok(Some(Published {
            catalog,
            takes: scope_file::takes_for(&c.library_root, &takes),
            gives: source.gives(),
        }))
    }

    fn run_inner(
        &self,
        opts: RunOptions,
        cancel: &CancelToken,
        on: &(dyn Fn(Progress) + Sync),
    ) -> Result<SyncSummary> {
        let c = &self.config;
        // First, so that what is taken in from guests is part of this round's
        // export and cuts.
        let shares_back = self.take_back(cancel, on)?;
        on(Progress::Exporting);
        let published = self.catalog()?;
        // The registers are what a guest's cut is made from: with a share,
        // the library is captured even when no device of this person takes
        // part (its record files are then written but offered to no one).
        // A received share needs it too: it is told apart from what is the
        // person's own by who wrote the registers.
        let export = if c.library || !c.shares.out.is_empty() || !c.shares.receive.is_empty() {
            let mut lib = self.lock()?;
            let mut exporter =
                Exporter::new(&c.device, &c.library_root).with_pacer(self.pacer.clone());
            if let Some(p) = published {
                exporter = exporter.with_scope(p);
            }
            exporter.run(
                &mut lib,
                ExportOptions {
                    identify: c.identify,
                    compact: false,
                },
                cancel,
            )?
        } else {
            ExportReport::default()
        };
        on(Progress::Exported {
            lines: export.lines_written,
        });
        Self::check(cancel)?;
        let pack = SettingsPack::new(&c.device, &c.settings_root, c.switches);
        let mut ledger = self.load_ledger()?;
        if let Some(store) = &self.settings {
            settings::take_seen(&c.settings_root, &mut ledger);
            pack.export(store.as_ref(), &mut ledger, now_ms())?;
            self.save_ledger(&ledger)?;
            settings::clear_seen(&c.settings_root);
        }
        if c.catalog_root.is_some() {
            // The pickers on the other devices wait for it; never a reason
            // to stop the round.
            if let Err(e) = self.transport.publish(FOLDER_CATALOG) {
                log::warn!("fades sync: the list of playlists was not shared: {e}");
            }
        }
        let mut waits = Vec::new();
        for folder in [FOLDER_LIBRARY, FOLDER_SETTINGS] {
            if (folder == FOLDER_SETTINGS && self.settings.is_none())
                || (folder == FOLDER_LIBRARY && !c.library)
            {
                continue;
            }
            self.transport.publish(folder).map_err(Error::Transport)?;
            on(Progress::Waiting {
                folder: folder.to_owned(),
            });
            let wait = self
                .transport
                .wait_for_peers(folder, c.wait, cancel)
                .map_err(|e| {
                    if cancel.is_cancelled() {
                        Error::Cancelled
                    } else {
                        Error::Transport(e)
                    }
                })?;
            waits.push((folder.to_owned(), wait));
            Self::check(cancel)?;
        }
        self.export_shares(cancel)?;
        self.export_back(cancel)?;
        let mut summary = SyncSummary {
            export,
            import: None,
            shares_in: Vec::new(),
            shares_back,
            settings_changes: 0,
            waits,
        };
        if c.library {
            summary.import = Some(self.import_library(opts, cancel, on)?);
        }
        summary.shares_in = self.import_shares(opts, cancel, on)?;
        if let Some(store) = &self.settings {
            // What each device gives may have just arrived.
            let got = self.taking(pack).import(&mut ledger)?;
            // Before the app has them: until it says what became of them
            // they are handed to it again.
            self.save_ledger(&ledger)?;
            store.apply(&got.changes).map_err(Error::Transport)?;
            summary.settings_changes = got.changes.len();
            on(Progress::SettingsApplied {
                changes: got.changes.len(),
            });
        }
        Ok(summary)
    }

    /// Merges the other devices' records into the library, as this
    /// device's choices say.
    /// `pack` taking from each device the kinds it gives this one.
    fn taking(&self, pack: SettingsPack) -> SettingsPack {
        let c = &self.config;
        let Some(source) = &c.scope else {
            return pack;
        };
        let dirs = pack.dir_names();
        let from =
            scope_file::kinds_taken(&c.library_root, &c.device, &source.takes(), c.before, &dirs);
        pack.with_sources(from)
    }

    fn import_library(
        &self,
        opts: RunOptions,
        cancel: &CancelToken,
        on: &(dyn Fn(Progress) + Sync),
    ) -> Result<ImportOutcome> {
        let c = &self.config;
        on(Progress::Importing);
        let outcome = {
            let mut lib = self.lock()?;
            let options = ImportOptions {
                backup_dir: Some(c.backup_dir.clone()),
                confirmed: opts.confirmed,
                device_name: c.device_name.clone(),
            };
            let mut importer =
                Importer::new(&c.device, &c.library_root).with_pacer(self.pacer.clone());
            if let Some(source) = &c.scope {
                importer = importer.with_takes(source.takes());
            }
            importer.run(&mut lib, &options, cancel)?
        };
        match &outcome {
            ImportOutcome::Applied(r) => on(Progress::Imported {
                files: r.files_read,
                changed: r.registers_changed,
                issues: r.issues.len(),
            }),
            ImportOutcome::NeedsConfirm(plan) => on(Progress::NeedsConfirm(plan.clone())),
        }
        Ok(outcome)
    }

    /// Takes in what guests with Read and write send back. A guest whose
    /// records cannot be applied never stops the round.
    fn take_back(
        &self,
        cancel: &CancelToken,
        on: &(dyn Fn(Progress) + Sync),
    ) -> Result<Vec<IntakeReport>> {
        let c = &self.config;
        let mut out = Vec::new();
        for intake in &c.shares.intake {
            Self::check(cancel)?;
            let mut lib = self.lock()?;
            db::install(lib.sync_connection())?;
            let mut turns = Turns::default();
            turns.set_pacer(self.pacer.clone());
            // What the intake captures first is small then: it is one step.
            capture_in_turns(lib.sync_connection(), &c.device, &turns, cancel)?;
            let _hurry = turns.hurry();
            let copies = KEEPS_BACKUPS.then_some(c.backup_dir.as_path());
            match share_intake::run(&mut lib, &c.device, intake, copies, &c.device_name) {
                Ok(report) => {
                    if let Some(plan) = &report.needs {
                        on(Progress::NeedsConfirm(plan.clone()));
                    }
                    out.push(report);
                }
                Err(e) => log::warn!(
                    "fades sync: changes of {} were not taken: {e}",
                    intake.guest
                ),
            }
        }
        Ok(out)
    }

    /// Writes what goes back to every host (after the export).
    fn export_back(&self, cancel: &CancelToken) -> Result<()> {
        let c = &self.config;
        for back in &c.shares.back {
            Self::check(cancel)?;
            {
                let mut lib = self.lock()?;
                share_back::export(&mut lib, &c.device, back)?;
            }
            if let Err(e) = self.transport.publish(&back.folder) {
                log::warn!(
                    "fades sync: the changes in {} were not sent: {e}",
                    back.folder
                );
            }
        }
        Ok(())
    }

    /// Writes the cut of every guest (after the export, which captured the
    /// library's changes) and has the engine look at it.
    fn export_shares(&self, cancel: &CancelToken) -> Result<()> {
        let c = &self.config;
        for share in &c.shares.out {
            Self::check(cancel)?;
            {
                let mut lib = self.lock()?;
                share_export::export(&mut lib, &c.device, share)?;
            }
            // A folder not shared yet is no reason to stop the round.
            if let Err(e) = self.transport.publish(&share.folder) {
                log::warn!(
                    "fades sync: the share {} was not published: {e}",
                    share.folder
                );
            }
        }
        Ok(())
    }

    /// Takes in what hosts offer this device (their cut of the playlists
    /// they share), through the gate of `share_in`.
    fn import_shares(
        &self,
        opts: RunOptions,
        cancel: &CancelToken,
        on: &(dyn Fn(Progress) + Sync),
    ) -> Result<Vec<ImportOutcome>> {
        let c = &self.config;
        let mut out = Vec::new();
        let mut mine = c.shares.mine.clone();
        mine.insert(c.device.clone());
        for share in &c.shares.receive {
            Self::check(cancel)?;
            let mut lib = self.lock()?;
            let options = ImportOptions {
                backup_dir: Some(c.backup_dir.clone()),
                confirmed: opts.confirmed,
                device_name: c.device_name.clone(),
            };
            let gate = Gate {
                host: share.host.clone(),
                mine: mine.clone(),
                accepted: share.accepted.clone(),
            };
            let outcome = Importer::new(&c.device, &share.dir)
                .with_gate(gate)
                .with_pacer(self.pacer.clone())
                .run(&mut lib, &options, cancel)?;
            if let ImportOutcome::NeedsConfirm(plan) = &outcome {
                on(Progress::NeedsConfirm(plan.clone()));
            }
            out.push(outcome);
        }
        Ok(out)
    }

    fn load_ledger(&self) -> Result<Ledger> {
        let mut lib = self.lock()?;
        let conn = lib.sync_connection();
        db::install(conn)?;
        Ok(db::meta(conn, "settings_ledger")?
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default())
    }

    fn save_ledger(&self, ledger: &Ledger) -> Result<()> {
        let mut lib = self.lock()?;
        db::set_meta(
            lib.sync_connection(),
            "settings_ledger",
            &serde_json::to_string(ledger).unwrap_or_default(),
        )
    }

    /// Runs one round on a worker thread. `on` is called from that thread.
    pub fn spawn(
        self: Arc<Self>,
        opts: RunOptions,
        on: impl Fn(Progress) + Send + Sync + 'static,
    ) -> SyncHandle {
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("fades-sync-data".into())
            .spawn(move || self.run_once(opts, &token, &on))
            .ok();
        SyncHandle { cancel, thread }
    }
}

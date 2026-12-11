//! The Backup part of the Library page: a daily backup of the whole
//! collection (the library and the settings) as one zip file in a folder,
//! with restore from it.
//!
//! The work runs on threads of its own (`job`, `restore::prepare`); the page
//! (`ui`) only draws and asks; `tick_backup` is the app's side, once a frame:
//! it collects what the threads finished, answers the page's requests, and
//! starts the daily backup once, a little after Fades started and when no
//! deck is playing. Nothing here runs at close and nothing runs on a timer.
//!
//! Where the device keeps no backups (`Config::keeps`), none is made or
//! listed, restore from a picked file stays, and the first frame removes the
//! ones this device made before (`purge`).

mod apply;
mod files;
mod job;
mod purge;
mod restore;
mod store;
mod ui;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use fades_library::backup::{Archive, Day, Listed, Listing, device_label, file_name};

use self::store::{Last, Stored};
pub(super) use self::ui::section;
use crate::App;

/// How long after the start the daily backup waits, so the app is up and
/// idle first.
const AUTO_DELAY: Duration = Duration::from_secs(20);

/// Where things are: injected by tests, the real places otherwise.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub store_file: PathBuf,
    pub data_dir: PathBuf,
    pub work_dir: PathBuf,
    /// Where earlier versions put plain library copies; only `purge` reads it.
    pub library_backup_dir: PathBuf,
    pub sync_backup_dir: PathBuf,
    pub default_folder: PathBuf,
    /// The library file; none: the browser's.
    pub library: Option<PathBuf>,
    pub auto_delay: Duration,
    /// This device keeps backups of the library.
    pub keeps: bool,
    /// Where Fades Sync puts its safety copies.
    pub safety_dir: PathBuf,
}

impl Config {
    pub(crate) fn real() -> Self {
        let settings = crate::prefs::settings_path();
        Self {
            store_file: settings.with_file_name("backup.json"),
            data_dir: settings
                .parent()
                .map_or_else(PathBuf::new, std::path::Path::to_path_buf),
            work_dir: settings.with_file_name("backup-work"),
            library_backup_dir: crate::browser::library_path().with_file_name("Backup"),
            sync_backup_dir: settings.with_file_name("sync-backups"),
            default_folder: crate::dirs::home().join("Documents").join("Fades Backup"),
            library: None,
            auto_delay: AUTO_DELAY,
            keeps: fades_library::backup::KEEPS_BACKUPS,
            safety_dir: crate::sync_host::safety_copies_dir(&settings.with_file_name("fades-sync")),
        }
    }
}

/// What the page asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    BackUpNow,
    Refresh,
    /// Check a backup and prepare the restore (the dry run).
    Prepare(PathBuf),
    /// Apply the prepared restore; with the device's own settings or not.
    Apply {
        with_device: bool,
    },
    /// Drop the prepared restore.
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dialog {
    Preparing(PathBuf),
    Ready {
        prepared: Box<restore::Prepared>,
        with_device: bool,
    },
    Failed(String),
    Done(String),
}

#[derive(Debug)]
enum Done {
    Made {
        auto: bool,
        result: Result<Box<job::Made>, String>,
    },
    Listing(Listing),
    Prepared(Result<Box<restore::Prepared>, String>),
}

#[derive(Debug, Default)]
struct Shared {
    backing_up: bool,
    done: Vec<Done>,
}

#[derive(Debug)]
pub(crate) struct State {
    pub(crate) config: Config,
    /// Tests run the tick without `persist`.
    forced: bool,
    stored: Option<Stored>,
    shared: Arc<Mutex<Shared>>,
    pub(crate) request: Option<Request>,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) backups: Vec<Listed>,
    pub(crate) ignored: usize,
    listed: bool,
    /// A plain-words failure, shown on the page until the next try.
    pub(crate) notice: Option<String>,
    started: Option<Instant>,
    auto_tried: bool,
}

impl Default for State {
    fn default() -> Self {
        Self::with(Config::real(), false)
    }
}

impl State {
    fn with(config: Config, forced: bool) -> Self {
        Self {
            config,
            forced,
            stored: None,
            shared: Arc::default(),
            request: None,
            dialog: None,
            backups: Vec::new(),
            ignored: 0,
            listed: false,
            notice: None,
            started: None,
            auto_tried: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(config: Config) -> Self {
        Self::with(config, true)
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stored(&mut self) -> &mut Stored {
        let path = &self.config.store_file;
        self.stored.get_or_insert_with(|| Stored::load(path))
    }

    pub(crate) fn save(&mut self) {
        let path = self.config.store_file.clone();
        self.stored().save(&path);
    }

    pub(crate) fn folder(&mut self) -> PathBuf {
        let default = self.config.default_folder.clone();
        self.stored().folder_or(&default)
    }

    pub(crate) fn busy(&self) -> bool {
        self.shared().backing_up
    }

    fn spawn(&self, ctx: &egui::Context, work: impl FnOnce() -> Done + Send + 'static) {
        let shared = Arc::clone(&self.shared);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("backup".into())
            .spawn(move || {
                fades_separate::lower_current_priority();
                let done = work();
                shared
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .done
                    .push(done);
                ctx.request_repaint();
            });
        if let Err(e) = spawned {
            log::error!("cannot start the backup thread: {e}");
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn day_of(unix: u64) -> Day {
    let t = fades_library::clock::LocalTime::from_unix(unix);
    Day::new(t.year, t.month, t.day).unwrap_or(Day {
        year: 1970,
        month: 1,
        day: 1,
    })
}

impl App {
    /// Once a frame: collects finished work, answers the page, and starts the
    /// daily backup (once, after the start, when no deck plays).
    pub(crate) fn tick_backup(&mut self, ctx: &egui::Context) {
        if !(self.persist || self.prefs.backup.forced) {
            return;
        }
        let now = Instant::now();
        if self.prefs.backup.started.is_none() && !self.prefs.backup.config.keeps {
            self.remove_own_backups();
        }
        self.prefs.backup.started.get_or_insert(now);
        let finished: Vec<Done> = std::mem::take(&mut self.prefs.backup.shared().done);
        for done in finished {
            self.backup_finished(ctx, done);
        }
        if let Some(request) = self.prefs.backup.request.take() {
            self.backup_request(ctx, request);
        }
        self.daily_backup(ctx, now);
        if self.prefs.backup.busy() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// Removes the backups this device made, on a thread of its own.
    fn remove_own_backups(&mut self) {
        let sync_id = self.sync.borrow().device_id().map(|id| id.to_string());
        let st = &mut self.prefs.backup;
        let mut folders = vec![st.folder(), st.config.default_folder.clone()];
        folders.dedup();
        let targets = purge::Targets {
            library_copies: st.config.library_backup_dir.clone(),
            work: st.config.work_dir.clone(),
            safety: st.config.safety_dir.clone(),
            sync_id: sync_id.unwrap_or_default(),
            folders,
            backup_id: st.stored().device_id.clone(),
        };
        let spawned = std::thread::Builder::new()
            .name("backup-removal".into())
            .spawn(move || {
                fades_separate::lower_current_priority();
                let removed = purge::run(&targets);
                if removed > 0 {
                    log::info!("removed {removed} backup files of this device");
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot remove the old backups: {e}");
        }
    }

    fn library_file(&mut self) -> Option<PathBuf> {
        self.prefs
            .backup
            .config
            .library
            .clone()
            .or_else(|| self.browser.library().and_then(|l| l.file_path()))
    }

    /// The copy a restore makes first: a whole backup, waveforms included.
    fn backup_before_restore(&mut self) -> Result<(), String> {
        // The two would share the working copy.
        if self.prefs.backup.busy() {
            return Err("a backup is running; try again when it is done".to_owned());
        }
        let job = job::Job {
            waveforms: true,
            before_restore: true,
            ..self.backup_job()?
        };
        job::run(&job).map(drop)
    }

    fn backup_job(&mut self) -> Result<job::Job, String> {
        let library = self
            .library_file()
            .ok_or_else(|| "The library is not a file on this device.".to_owned())?;
        let now = now_unix();
        let device_name = device_name_of(self);
        let st = &mut self.prefs.backup;
        let folder = st.folder();
        let stored = st.stored();
        let (device_id, waveforms) = (stored.device_id.clone(), stored.waveforms);
        Ok(job::Job {
            library,
            data_dir: st.config.data_dir.clone(),
            work_dir: st.config.work_dir.clone(),
            folder,
            device_id,
            device_name,
            waveforms,
            now_unix: now,
            today: day_of(now),
            before_restore: false,
        })
    }

    fn start_backup(&mut self, ctx: &egui::Context, auto: bool) {
        if !self.prefs.backup.config.keeps || self.prefs.backup.busy() {
            return;
        }
        let job = match self.backup_job() {
            Ok(job) => job,
            Err(e) => return self.backup_failed(auto, &e),
        };
        self.prefs.backup.notice = None;
        self.prefs.backup.shared().backing_up = true;
        let shared = Arc::clone(&self.prefs.backup.shared);
        self.prefs.backup.spawn(ctx, move || {
            let result = job::run(&job).map(Box::new);
            shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .backing_up = false;
            Done::Made { auto, result }
        });
    }

    fn backup_failed(&mut self, auto: bool, text: &str) {
        let st = &mut self.prefs.backup;
        st.notice = Some(text.to_owned());
        let last = Last {
            at_unix: now_unix(),
            ok: false,
            text: text.to_owned(),
            bytes: 0,
        };
        st.stored().last = Some(last);
        st.save();
        if auto {
            // Once, in the status line; the page keeps it. Not a dialog.
            crate::toast::warning(format!("Daily backup did not work: {text}"));
        }
    }

    fn backup_finished(&mut self, ctx: &egui::Context, done: Done) {
        match done {
            Done::Made {
                auto,
                result: Err(e),
            } => self.backup_failed(auto, &e),
            Done::Made {
                result: Ok(made), ..
            } => {
                let st = &mut self.prefs.backup;
                let name = made
                    .listed
                    .path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                st.stored().last = Some(Last {
                    at_unix: made.listed.created_unix,
                    ok: true,
                    text: name,
                    bytes: made.listed.bytes,
                });
                st.save();
                st.notice = None;
                st.request.get_or_insert(Request::Refresh);
            }
            Done::Listing(listing) => {
                let st = &mut self.prefs.backup;
                st.backups = listing.backups;
                st.ignored = listing.ignored;
                st.listed = true;
            }
            Done::Prepared(result) => {
                let st = &mut self.prefs.backup;
                if !matches!(st.dialog, Some(Dialog::Preparing(_))) {
                    // The person closed the dialog meanwhile: drop the file.
                    if let Ok(prepared) = &result {
                        fades_library::backup::remove_library_files(&prepared.target);
                    }
                    return;
                }
                st.dialog = Some(match result {
                    Ok(prepared) => Dialog::Ready {
                        prepared,
                        with_device: false,
                    },
                    Err(e) => Dialog::Failed(e),
                });
            }
        }
        ctx.request_repaint();
    }

    fn backup_request(&mut self, ctx: &egui::Context, request: Request) {
        match request {
            Request::BackUpNow => self.start_backup(ctx, false),
            Request::Refresh if !self.prefs.backup.config.keeps => {}
            Request::Refresh => {
                let folder = self.prefs.backup.folder();
                self.prefs.backup.spawn(ctx, move || {
                    Done::Listing(fades_library::backup::list(&folder, false))
                });
            }
            Request::Prepare(zip) => self.prepare_restore(ctx, zip),
            Request::Apply { with_device } => self.apply_prepared(ctx, with_device),
            Request::Cancel => self.drop_prepared(),
        }
    }

    /// The daily backup: once, at the start. It waits a little, waits for
    /// the decks to stop, and does nothing when today's backup is there.
    fn daily_backup(&mut self, ctx: &egui::Context, now: Instant) {
        let playing = self.playing.contains(&true);
        let name = device_name_of(self);
        let st = &mut self.prefs.backup;
        let waited = st
            .started
            .is_some_and(|s| now.duration_since(s) >= st.config.auto_delay);
        let (tried, daily) = (st.auto_tried, st.config.keeps && st.stored().daily);
        match auto_decision(tried || !daily, waited, playing) {
            Auto::Done => {}
            Auto::Wait(again) => ctx.request_repaint_after(again),
            Auto::Check => {
                st.auto_tried = true;
                let folder = st.folder();
                let label = device_label(&name, &st.stored().device_id);
                let have = folder.join(file_name(&label, day_of(now_unix())));
                if Archive::open_quick(&have).is_err() {
                    self.start_backup(ctx, true);
                }
            }
        }
    }
}

/// What the daily backup does this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Auto {
    /// Nothing, now or later (already tried, or switched off).
    Done,
    /// Not yet: look again after this long.
    Wait(Duration),
    /// Its time: see whether today's backup is there, and make it if not.
    Check,
}

/// The rule of the daily backup (`off`: already tried, or the switch is
/// off): only at the start (once), only when the switch is on, after the short wait, and never while a deck plays.
fn auto_decision(off: bool, waited: bool, playing: bool) -> Auto {
    if off {
        Auto::Done
    } else if !waited {
        Auto::Wait(Duration::from_secs(1))
    } else if playing {
        Auto::Wait(Duration::from_secs(5))
    } else {
        Auto::Check
    }
}

/// This computer's own name.
fn device_name() -> String {
    if cfg!(target_os = "ios") {
        return "iPad".to_owned();
    }
    let named = if cfg!(target_os = "macos") {
        std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
    } else {
        std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .ok()
    };
    named
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Fades device".to_owned())
}

fn device_name_of(app: &App) -> String {
    let own = app.settings.wifi_sync.name.trim();
    if own.is_empty() {
        device_name()
    } else {
        own.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daily_backup_waits_for_the_start_and_for_the_decks_and_runs_once() {
        // (off, waited, playing)
        assert_eq!(
            auto_decision(false, false, false),
            Auto::Wait(Duration::from_secs(1))
        );
        assert!(matches!(auto_decision(false, true, true), Auto::Wait(_)));
        assert_eq!(auto_decision(false, true, false), Auto::Check);
        // Tried already, or switched off.
        assert_eq!(auto_decision(true, true, false), Auto::Done);
        assert_eq!(auto_decision(true, false, false), Auto::Done);
    }
}

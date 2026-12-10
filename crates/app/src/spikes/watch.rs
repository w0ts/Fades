//! The thread that watches the callbacks for spikes and writes the files,
//! and the app's handle on it ([`Recorder`]).
//!
//! Every [`POLL`] the thread copies the callbacks recorded since its last
//! look and applies the trigger (`trigger`); a second after a spike it copies
//! both rings, writes the file to `Logs/spikes/` and one line to the log
//! (`summary::line`). It never touches the audio thread: the ring is read
//! with atomics only.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fades_engine::callback_ring::{self, CAPACITY, CallbackRecord, CallbackRing};
use fades_library::clock::LocalTime;

use super::events::{self, Event};
use super::file::{self, FORMAT, Parts, SpikeFile};
use super::trigger::{
    BEFORE_NS, Due, KEEP_FILES, Schedule, THRESHOLD_PERMILLE, spike_reason, to_delete,
};
use super::{summary, system};

/// How often the thread looks while the switch is on...
const POLL: Duration = Duration::from_millis(50);
/// ...and while it is off.
const IDLE: Duration = Duration::from_millis(250);
/// How far before a file's window its events are looked at, for the spans
/// that began earlier (a Core ML window, a decode).
const LOOKBACK_NS: u64 = 30_000_000_000;

/// The watcher's state between two looks.
#[derive(Debug, Default)]
pub(crate) struct Watcher {
    ring: Option<Arc<CallbackRing>>,
    /// Records of `ring` looked at so far, and the last of them.
    seen: u64,
    last: Option<CallbackRecord>,
    schedule: Schedule,
    fresh: Vec<CallbackRecord>,
    /// The thermal state and Low Power Mode at the last look.
    system: Option<(i64, bool)>,
}

impl Watcher {
    /// Watches `ring` from now on; a new engine's starts afresh.
    pub(crate) fn follow(&mut self, ring: &Arc<CallbackRing>) {
        if self.ring.as_ref().is_some_and(|r| Arc::ptr_eq(r, ring)) {
            return;
        }
        *self = Self {
            seen: ring.written(),
            ring: Some(Arc::clone(ring)),
            system: self.system,
            ..Self::default()
        };
    }

    /// One look at `now_ns`: the new records go through the trigger; a file
    /// due now is returned.
    pub(crate) fn look(&mut self, now_ns: u64) -> Option<Due> {
        let ring = self.ring.as_ref()?;
        self.fresh.clear();
        self.seen = ring.read_after(self.seen, &mut self.fresh);
        for record in &self.fresh {
            if let Some(reason) = spike_reason(record, self.last.as_ref(), ring.sample_rate()) {
                self.schedule.spike(record.start_ns, reason);
            }
            self.last = Some(*record);
        }
        self.schedule.due(now_ns)
    }

    /// Notes the system's state (`system::now`): a change is a mark.
    pub(crate) fn note_system(&mut self, now: Option<(i64, bool)>) {
        let Some((thermal, low_power)) = now else {
            return;
        };
        let before = self.system.replace((thermal, low_power));
        if before.is_none_or(|(t, _)| t != thermal) {
            events::mark("thermal state", thermal);
        }
        if before.is_none_or(|(_, l)| l != low_power) {
            events::mark("low power mode", i64::from(low_power));
        }
    }

    /// The file of `due`, from the ring and `events`; `when` is the spike's
    /// local time.
    pub(crate) fn file(&self, due: Due, events: &[Event], when: String) -> SpikeFile {
        let mut records = Vec::with_capacity(CAPACITY);
        let mut sample_rate = 0;
        if let Some(ring) = &self.ring {
            ring.read_after(0, &mut records);
            sample_rate = ring.sample_rate();
        }
        let mut spike = SpikeFile {
            format: FORMAT,
            when,
            reason: due.reason.describe(),
            sample_rate,
            threshold_permille: THRESHOLD_PERMILLE,
            skipped: due.skipped,
            system: self.system.map(system::describe),
            threads: events::thread_names(),
            ..SpikeFile::default()
        };
        file::fill(
            &mut spike,
            &Parts {
                spike_ns: due.spike_ns,
                records: &records,
                events,
            },
        );
        spike
    }
}

/// "2026-12-10 18:51:29" for `t`.
fn local_text(t: LocalTime) -> String {
    format!(
        "{}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year,
        t.month,
        t.day,
        t.seconds / 3600,
        t.seconds / 60 % 60,
        t.seconds % 60
    )
}

/// The local time of `at_ns` on the shared clock, now being `now_ns`.
fn local_time_of(at_ns: u64, now_ns: u64) -> String {
    let ago = Duration::from_nanos(now_ns.saturating_sub(at_ns));
    let at = SystemTime::now()
        .checked_sub(ago)
        .unwrap_or(UNIX_EPOCH)
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    local_text(LocalTime::from_unix(at))
}

/// Writes `spike` into `folder` and removes the oldest files past
/// [`KEEP_FILES`]: returns the file's name.
pub(crate) fn write(folder: &Path, spike: &SpikeFile) -> std::io::Result<String> {
    std::fs::create_dir_all(folder)?;
    // At most one file every few seconds: a second one in the same second
    // is rare, a hundred never.
    let name = (1..=100)
        .map(|n| file::file_name(&spike.when, n))
        .find(|name| !folder.join(name).exists())
        .ok_or_else(|| std::io::Error::other("every spike file name of that second is taken"))?;
    let text = file::to_text(spike).map_err(std::io::Error::other)?;
    std::fs::write(folder.join(&name), text)?;
    let names: Vec<String> = std::fs::read_dir(folder)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for old in to_delete(&names, KEEP_FILES) {
        if let Err(e) = std::fs::remove_file(folder.join(&old)) {
            log::warn!("diagnose: cannot remove the old spike file {old}: {e}");
        }
    }
    Ok(name)
}

/// The ring the thread watches: the app hands it the current engine's.
type Current = Arc<Mutex<Option<Arc<CallbackRing>>>>;

fn run(current: &Current, folder: &Path) {
    let mut watcher = Watcher::default();
    loop {
        if !callback_ring::enabled() {
            watcher = Watcher::default();
            std::thread::sleep(IDLE);
            continue;
        }
        std::thread::sleep(POLL);
        let ring = current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(ring) = ring else {
            continue;
        };
        watcher.follow(&ring);
        watcher.note_system(system::now());
        let now = callback_ring::now_ns();
        let Some(due) = watcher.look(now) else {
            continue;
        };
        let from = due.spike_ns.saturating_sub(BEFORE_NS + LOOKBACK_NS);
        let spike = watcher.file(due, &events::since(from), local_time_of(due.spike_ns, now));
        match write(folder, &spike) {
            Ok(name) => log::warn!("{}", summary::line(&name, &spike)),
            Err(e) => log::warn!(
                "diagnose: cannot write a spike file in {}: {e}",
                folder.display()
            ),
        }
    }
}

/// The app's handle: follows the Diagnose switch and the engine.
#[derive(Debug)]
pub(crate) struct Recorder {
    /// Whether it turns the recording on and writes files (off in the
    /// tests' offline app, which writes nothing).
    live: bool,
    on: bool,
    current: Current,
    started: bool,
}

impl Recorder {
    pub(crate) fn new(live: bool) -> Self {
        if live {
            fades_separate::set_phase_hook(events::hook);
            fades_engine::streamed::set_read_hook(events::hook);
        }
        Self {
            live,
            on: false,
            current: Arc::default(),
            started: false,
        }
    }

    /// Whether the switch was last seen on.
    #[cfg(test)]
    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    /// Each frame: the Diagnose switch, and the engine's ring while it is on.
    pub(crate) fn follow(&mut self, on: bool, ring: Option<Arc<CallbackRing>>) {
        if on != self.on {
            self.on = on;
            log::info!("diagnose: {}", if on { "on" } else { "off" });
            if self.live {
                callback_ring::set_enabled(on);
            }
        }
        if !on || !self.live {
            return;
        }
        if let Some(ring) = ring {
            let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
            if !current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &ring)) {
                *current = Some(ring);
            }
        }
        if !self.started {
            self.started = true;
            self.start();
        }
    }

    fn start(&self) {
        let folder = folder();
        log::info!("diagnose: spike files go to {}", folder.display());
        let current = Arc::clone(&self.current);
        let spawned = std::thread::Builder::new()
            .name("spike-watch".into())
            .spawn(move || run(&current, &folder));
        if let Err(e) = spawned {
            log::warn!("diagnose: the spike watcher did not start: {e}");
        }
    }
}

/// `Logs/spikes`, beside the log.
fn folder() -> PathBuf {
    crate::support::log::path().with_file_name("spikes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spikes::trigger::{AFTER_NS, Reason};

    const MS: u64 = 1_000_000;

    fn record(start_ms: u64, took_ns: u32) -> CallbackRecord {
        CallbackRecord {
            start_ns: start_ms * MS,
            took_ns,
            frames: 256,
            ..CallbackRecord::default()
        }
    }

    #[test]
    fn a_slow_callback_makes_a_file_a_second_later_with_its_neighbours() {
        let ring = Arc::new(CallbackRing::new(48_000));
        let mut watcher = Watcher::default();
        let push = |from_ms, to_ms, slow_at| {
            for t in (from_ms..to_ms).step_by(5) {
                let took = if t == slow_at { 5_000_000 } else { 1_000_000 };
                ring.push(&record(t, took));
            }
        };
        push(0, 100, u64::MAX);
        watcher.follow(&ring);
        assert_eq!(watcher.seen, 20, "what came before is not looked at");
        push(100, 3_000, 2_500);
        assert_eq!(watcher.look(3_000 * MS), None, "a second after only");
        push(3_000, 3_600, u64::MAX);
        let due = watcher.look(3_600 * MS).unwrap();
        assert_eq!(due.spike_ns, 2_500 * MS);
        assert!(matches!(due.reason, Reason::Slow(937)));
        let spike = watcher.file(due, &[], "2026-12-10 18:51:29".into());
        assert_eq!(spike.sample_rate, 48_000);
        assert_eq!(spike.callbacks.first().unwrap().t, -2_000_000);
        assert_eq!(
            spike.callbacks.last().unwrap().t,
            i64::try_from(AFTER_NS / 1000).unwrap()
        );
        let dir = tempfile::tempdir().unwrap();
        let name = write(dir.path(), &spike).unwrap();
        assert_eq!(name, "spike-20261210-185129.json");
        assert_eq!(
            write(dir.path(), &spike).unwrap(),
            "spike-20261210-185129-2.json"
        );
        let back: SpikeFile =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(name)).unwrap()).unwrap();
        assert_eq!(back, spike);
    }

    #[test]
    fn a_new_engine_is_watched_from_its_own_start() {
        let old = Arc::new(CallbackRing::new(48_000));
        let new = Arc::new(CallbackRing::new(44_100));
        let mut watcher = Watcher::default();
        watcher.follow(&old);
        old.push(&record(10, 9_000_000));
        watcher.follow(&new);
        assert_eq!(watcher.look(10_000 * MS), None, "the old spike is gone");
        assert_eq!(watcher.ring.as_ref().unwrap().sample_rate(), 44_100);
    }

    #[test]
    fn the_folder_is_beside_the_log() {
        assert!(folder().ends_with("Logs/spikes"));
        assert_eq!(
            local_text(LocalTime {
                year: 2026,
                month: 12,
                day: 10,
                seconds: 18 * 3600 + 51 * 60 + 29,
            }),
            "2026-12-10 18:51:29"
        );
    }

    #[test]
    fn the_offline_recorder_follows_the_switch_without_recording() {
        let mut recorder = Recorder::new(false);
        recorder.follow(true, None);
        assert!(recorder.is_on());
        assert!(!recorder.started, "no thread in the tests");
        recorder.follow(false, None);
        assert!(!recorder.is_on());
    }
}

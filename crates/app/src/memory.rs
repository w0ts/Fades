//! Memory on devices that stop an app by its footprint (iOS: the iPhone 16
//! Pro allows about 3.5 GB, a 4 GB iPad about 2 GB). Three things live here:
//! what the background work may take (`analysis_workers`, `may_start`,
//! `too_long`: pure rules with tests), a log line of the app's footprint and
//! its work counters on iOS (`start_log`), and diagnostic switches read from
//! `Documents/mem-flags.txt` on iOS (`Flags`), so that one install can be
//! run with several parts of the app turned off.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// Under this much physical memory, one track is analysed at a time.
const FEW_WORKERS_BELOW: u64 = 12 * GIB;
/// A new analysis waits while the system allows less than this.
const START_ABOVE: u64 = 1536 * MIB;
/// Tracks longer than this (seconds) are not analysed on iOS: decoding one
/// holds the whole track as 32-bit stereo (about 21 MB per minute at 44.1 kHz).
const MAX_ANALYSED_SECONDS: f64 = 15.0 * 60.0;
/// A file that states no length and is larger than this counts as too long.
const MAX_UNSTATED_BYTES: u64 = 48 * MIB;
/// How long a waiting analysis sleeps before it asks the system again.
pub(crate) const WAIT: Duration = Duration::from_secs(2);

/// How many tracks are analysed at once: half the processor's threads (at
/// least two) so playback keeps the rest, but one on a device with less than
/// 12 GiB (`physical` 0: not known), where each worker costs about 540 MB.
pub(crate) fn analysis_workers(threads: usize, physical: u64) -> usize {
    if physical != 0 && physical < FEW_WORKERS_BELOW {
        1
    } else {
        (threads / 2).max(2)
    }
}

/// Whether a new analysis may start with `available` bytes left before the
/// system stops the app (`None`: the platform does not tell).
pub(crate) fn may_start(available: Option<u64>) -> bool {
    available.is_none_or(|bytes| bytes >= START_ABOVE)
}

/// How much more the system must allow than it did when a separation was
/// refused for memory before another is tried.
const RETRY_GAIN: u64 = 256 * MIB;

/// Whether a separation's failure is the memory refusal (`Error::MemoryLow`:
/// "the system allows only N MiB more memory"): not a fault, the job waits.
pub(crate) fn is_memory_refusal(error: &str) -> bool {
    error.starts_with("the system allows only")
}

/// Whether an offline separation may start again after a memory refusal.
/// `refused_with` is what the system allowed when it refused (`None`: no
/// refusal holds); a retry waits until the system allows clearly more.
pub(crate) fn separation_may_retry(refused_with: Option<u64>, available: Option<u64>) -> bool {
    match (refused_with, available) {
        (None, _) | (_, None) => true,
        (Some(then), Some(now)) => now >= then.saturating_add(RETRY_GAIN),
    }
}

/// Whether a file of `bytes` that states `seconds` (when it does) is too
/// long to decode whole.
pub(crate) fn is_too_long(seconds: Option<f64>, bytes: u64) -> bool {
    seconds.map_or(bytes > MAX_UNSTATED_BYTES, |s| s > MAX_ANALYSED_SECONDS)
}

/// Why the track at `path` is not decoded whole for analysis, on iOS only.
pub(crate) fn skip_reason(path: &Path) -> Option<String> {
    if !cfg!(target_os = "ios") {
        return None;
    }
    let seconds = fades_decode::stated_duration_s(path);
    let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    is_too_long(seconds, bytes).then(|| {
        let text = format!(
            "too long to analyse on this device ({})",
            seconds.map_or_else(
                || format!("{} MiB, length not stated", bytes / MIB),
                |s| format!("{:.0} min", s / 60.0)
            )
        );
        log::warn!("analysis: skipping {}: {text}", path.display());
        text
    })
}

/// The bytes the system still allows this app (`None` off iOS).
pub(crate) fn available() -> Option<u64> {
    fades_separate::probe::available()
}

/// Whether the device stops the app by its footprint and has little memory
/// (iOS under 12 GiB): live stems are then spared (`realtime_stems::holds_start`).
pub(crate) fn limited() -> bool {
    let physical = physical();
    available().is_some() && physical != 0 && physical < FEW_WORKERS_BELOW
}

/// The device's physical memory in bytes, 0 where unknown.
pub(crate) fn physical() -> u64 {
    fades_separate::probe::physical_memory()
}

/// Waits until a new analysis may start; `false` when `cancelled` said to stop.
pub(crate) fn wait_for_room(cancelled: impl Fn() -> bool) -> bool {
    let mut told = false;
    while !may_start(available()) {
        if cancelled() {
            return false;
        }
        if !std::mem::replace(&mut told, true) {
            log::info!(
                "analysis: waiting, the system allows {} MiB more",
                available().unwrap_or(0) / MIB
            );
        }
        std::thread::sleep(WAIT);
    }
    !cancelled()
}

/// How many decks are loading a track (set once a frame).
static DECKS_LOADING: AtomicUsize = AtomicUsize::new(0);

/// Whether background work that is not urgent may start: the system allows
/// enough and no deck is loading a track (`loading` decks), whose decode and
/// analysis hold the most memory the app has at one time.
pub(crate) fn may_start_quietly(available: Option<u64>, loading: usize) -> bool {
    loading == 0 && may_start(available)
}

/// Waits until `may_start_quietly`; `false` when `cancelled` said to stop.
pub(crate) fn wait_for_quiet(cancelled: impl Fn() -> bool) -> bool {
    let mut told = false;
    while !may_start_quietly(available(), DECKS_LOADING.load(Ordering::Relaxed)) {
        if cancelled() {
            return false;
        }
        if !std::mem::replace(&mut told, true) {
            log::info!(
                "background work: waiting, a deck loads or the system allows {} MiB more",
                available().unwrap_or(0) / MIB
            );
        }
        std::thread::sleep(QUIET_POLL);
    }
    !cancelled()
}

/// How long background work waits before it looks at the decks again.
const QUIET_POLL: Duration = Duration::from_millis(500);

/// Parts of the app to turn off for a memory measurement.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one independent switch per part of the app"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    /// No analysis queue (tempo, key, grid, cues, overview).
    pub no_analysis: bool,
    /// No background measures and sound vectors for matching.
    pub no_measures: bool,
    /// No rescan of the library's files.
    pub no_rescan: bool,
    /// No cover pictures loaded.
    pub no_covers: bool,
    /// No listing of the MIDI inputs.
    pub no_midi_scan: bool,
    /// No stem separation jobs, offline or realtime.
    pub no_stems: bool,
    /// The analysis workers of before: half the threads, at least two.
    pub old_workers: bool,
    /// The channel workers join no work interval
    /// (`fades_engine::set_audio_workgroup`), to compare runs with and
    /// without it.
    pub no_workgroup: bool,
}

impl Flags {
    /// The switches the lines of `text` name; blank lines and `#` comments are
    /// ignored, and an unknown word is returned in the second place.
    #[cfg(any(target_os = "ios", test))]
    pub(crate) fn parse(text: &str) -> (Self, Vec<String>) {
        let mut flags = Self::default();
        let mut unknown = Vec::new();
        for line in text.lines().map(str::trim) {
            match line {
                "" => {}
                _ if line.starts_with('#') => {}
                "no_analysis" => flags.no_analysis = true,
                "no_measures" => flags.no_measures = true,
                "no_rescan" => flags.no_rescan = true,
                "no_covers" => flags.no_covers = true,
                "no_midi_scan" => flags.no_midi_scan = true,
                "no_stems" => flags.no_stems = true,
                "old_workers" => flags.old_workers = true,
                "no_workgroup" => flags.no_workgroup = true,
                other => unknown.push(other.to_owned()),
            }
        }
        (flags, unknown)
    }

    #[cfg(any(target_os = "ios", test))]
    fn names(self) -> String {
        let all = [
            (self.no_analysis, "no_analysis"),
            (self.no_measures, "no_measures"),
            (self.no_rescan, "no_rescan"),
            (self.no_covers, "no_covers"),
            (self.no_midi_scan, "no_midi_scan"),
            (self.no_stems, "no_stems"),
            (self.old_workers, "old_workers"),
            (self.no_workgroup, "no_workgroup"),
        ];
        let on: Vec<&str> = all.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
        if on.is_empty() {
            "none".to_owned()
        } else {
            on.join(" ")
        }
    }
}

static FLAGS: OnceLock<Flags> = OnceLock::new();

/// The switches in force: none unless `read_flags` found a marker (iOS only).
pub(crate) fn flags() -> Flags {
    FLAGS.get().copied().unwrap_or_default()
}

/// Reads `Documents/mem-flags.txt` once, on iOS, and logs what it found.
/// The file stays, so each launch uses it until it is replaced or removed.
#[cfg(target_os = "ios")]
pub(crate) fn read_flags() {
    let marker = crate::dirs::home().join("Documents/mem-flags.txt");
    let (flags, unknown) = match std::fs::read_to_string(&marker) {
        Ok(text) => Flags::parse(&text),
        Err(_) => (Flags::default(), Vec::new()),
    };
    if FLAGS.set(flags).is_err() {
        log::warn!("memory: the flags were read already");
    }
    // Read before the engine starts its workers.
    if flags.no_workgroup {
        fades_engine::set_audio_workgroup(false);
    }
    log::info!("memory: flags {}", flags.names());
    if !unknown.is_empty() {
        log::warn!("memory: unknown flags {}", unknown.join(" "));
    }
}

/// The footprint at the start of a stretch of work, for `Phase::end` (nothing
/// off iOS, where the log is not kept).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Phase(Option<u64>);

/// Notes the footprint now: the start of a phase of work.
pub(crate) fn phase() -> Phase {
    if !cfg!(target_os = "ios") {
        return Phase(None);
    }
    Phase(fades_separate::probe::footprint().map(|f| f.current))
}

impl Phase {
    /// Logs what the footprint did since `phase()`: `memory: phase <name>
    /// +X MiB (now Y MiB, peak Z)`. The footprint is the whole process's, so
    /// work running at the same time shows in it too; the line says when the
    /// phase ended, and the lines before and after tell what else ran.
    pub(crate) fn end(self, name: &str) {
        let (Some(start), Some(now)) = (self.0, fades_separate::probe::footprint()) else {
            return;
        };
        log::info!("{}", phase_line(name, start, now.current, now.peak));
    }
}

/// The text of a phase's log line (bytes in).
fn phase_line(name: &str, start: u64, now: u64, peak: u64) -> String {
    let change = (i128::from(now) - i128::from(start)) / i128::from(MIB);
    format!(
        "memory: phase {name} {change:+} MiB (now {} MiB, peak {} MiB)",
        now / MIB,
        peak / MIB
    )
}

/// What the app tells the log about its own work, set once a frame.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Counters {
    pub analysis_workers: usize,
    pub analysis_queued: usize,
    pub measures_queued: usize,
    pub decks_loaded: usize,
    /// Decks that are loading a track now.
    pub decks_loading: usize,
    pub deck_audio_bytes: u64,
    pub stem_jobs: usize,
    pub covers: usize,
}

static WORKERS: AtomicUsize = AtomicUsize::new(0);
static QUEUED: AtomicUsize = AtomicUsize::new(0);
static MEASURES: AtomicUsize = AtomicUsize::new(0);
static DECKS: AtomicUsize = AtomicUsize::new(0);
static DECK_BYTES: AtomicU64 = AtomicU64::new(0);
static STEMS: AtomicUsize = AtomicUsize::new(0);
static COVERS: AtomicUsize = AtomicUsize::new(0);

/// Publishes the counters for the log line.
pub(crate) fn publish(c: Counters) {
    WORKERS.store(c.analysis_workers, Ordering::Relaxed);
    QUEUED.store(c.analysis_queued, Ordering::Relaxed);
    MEASURES.store(c.measures_queued, Ordering::Relaxed);
    DECKS.store(c.decks_loaded, Ordering::Relaxed);
    DECKS_LOADING.store(c.decks_loading, Ordering::Relaxed);
    DECK_BYTES.store(c.deck_audio_bytes, Ordering::Relaxed);
    STEMS.store(c.stem_jobs, Ordering::Relaxed);
    COVERS.store(c.covers, Ordering::Relaxed);
}

#[cfg(any(target_os = "ios", test))]
/// The line the log gets: the footprint as the system's limit counts it,
/// what the system still allows, and the counters.
pub(crate) fn line() -> String {
    let mib = |bytes: u64| bytes / MIB;
    let (footprint, peak, resident) = fades_separate::probe::footprint().map_or((0, 0, 0), |f| {
        (mib(f.current), mib(f.peak), mib(f.resident))
    });
    let allows = available().map_or_else(|| "?".to_owned(), |b| mib(b).to_string());
    let streams = fades_engine::streamed::counters();
    let streaming = if streams.files > 0 || streams.written_bytes > 0 {
        format!("; {}", crate::streaming::log_text(&streams))
    } else {
        String::new()
    };
    format!(
        "memory: footprint {footprint} MiB (peak {peak}), resident {resident}, allows {allows} more; \
         analysis workers {}, queued {} (measures {}); decks loaded {} ({} MiB, {} loading); stem jobs {}; covers {}{streaming}",
        WORKERS.load(Ordering::Relaxed),
        QUEUED.load(Ordering::Relaxed),
        MEASURES.load(Ordering::Relaxed),
        DECKS.load(Ordering::Relaxed),
        mib(DECK_BYTES.load(Ordering::Relaxed)),
        DECKS_LOADING.load(Ordering::Relaxed),
        STEMS.load(Ordering::Relaxed),
        COVERS.load(Ordering::Relaxed),
    )
}

#[cfg(any(target_os = "ios", test))]
/// When the next line is due, `seconds` after the start: every 2 s for the
/// first minute, then every 30 s.
pub(crate) fn next_line_after(seconds: u64) -> Duration {
    Duration::from_secs(if seconds < 60 { 2 } else { 30 })
}

/// Whether the memory log is silent: the app sleeps (`idle_sleep`).
#[cfg(target_os = "ios")]
static LOG_QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Silences the memory log while the app sleeps, and brings it back.
#[cfg(target_os = "ios")]
pub(crate) fn set_log_quiet(quiet: bool) {
    LOG_QUIET.store(quiet, Ordering::Relaxed);
}

/// Logs `line()` on a thread of its own, from the start on (iOS only).
#[cfg(target_os = "ios")]
pub(crate) fn start_log() {
    let spawned = std::thread::Builder::new()
        .name("memory-log".into())
        .spawn(|| {
            let start = std::time::Instant::now();
            loop {
                if !LOG_QUIET.load(Ordering::Relaxed) {
                    log::info!("{} [+{} s]", line(), start.elapsed().as_secs());
                    log::logger().flush();
                }
                std::thread::sleep(next_line_after(start.elapsed().as_secs()));
            }
        });
    if let Err(e) = spawned {
        log::warn!("memory: the log thread did not start: {e}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_separation_waits_until_the_system_allows_more() {
        let mib = |n: u64| Some(n * super::MIB);
        let text = fades_separate::Error::MemoryLow(300 << 20).to_string();
        assert!(super::is_memory_refusal(&text));
        assert!(!super::is_memory_refusal("cancelled"));
        assert!(super::separation_may_retry(None, mib(100)), "no refusal");
        assert!(!super::separation_may_retry(mib(1800), mib(1800)));
        assert!(!super::separation_may_retry(mib(1800), mib(2000)));
        assert!(super::separation_may_retry(mib(1800), mib(2056)));
        assert!(super::separation_may_retry(mib(1800), None), "unknown");
    }

    use super::*;

    #[test]
    fn a_device_with_less_than_12_gib_analyses_one_track_at_a_time() {
        assert_eq!(analysis_workers(6, 8 * GIB), 1, "iPhone 16 Pro");
        assert_eq!(analysis_workers(6, 4 * GIB), 1, "4 GB iPad");
        assert_eq!(analysis_workers(6, 12 * GIB), 3);
        assert_eq!(analysis_workers(16, 64 * GIB), 8);
        assert_eq!(analysis_workers(2, 0), 2, "memory not known: as before");
    }

    #[test]
    fn a_new_analysis_waits_below_one_and_a_half_gib() {
        assert!(may_start(None));
        assert!(may_start(Some(1536 * MIB)));
        assert!(!may_start(Some(868 * MIB)));
    }

    #[test]
    fn long_files_and_big_files_of_unknown_length_are_too_long() {
        assert!(!is_too_long(Some(675.0), 10 * MIB));
        assert!(is_too_long(Some(3600.0), 80 * MIB));
        assert!(!is_too_long(None, 20 * MIB));
        assert!(is_too_long(None, 60 * MIB));
    }

    #[test]
    fn the_marker_names_the_switches_and_reports_what_it_does_not_know() {
        let (flags, unknown) = Flags::parse(
            "# a run\nno_analysis\n  no_covers \n\nno_midi_scan\nno_such\nno_workgroup\n",
        );
        assert_eq!(
            flags,
            Flags {
                no_analysis: true,
                no_covers: true,
                no_midi_scan: true,
                no_workgroup: true,
                ..Flags::default()
            }
        );
        assert_eq!(unknown, ["no_such"]);
        assert_eq!(
            flags.names(),
            "no_analysis no_covers no_midi_scan no_workgroup"
        );
        assert_eq!(Flags::default().names(), "none");
    }

    #[test]
    fn a_phase_line_gives_the_change_the_footprint_and_the_peak() {
        assert_eq!(
            phase_line("decode", 200 * MIB, 700 * MIB, 900 * MIB),
            "memory: phase decode +500 MiB (now 700 MiB, peak 900 MiB)"
        );
        assert_eq!(
            phase_line("free", 700 * MIB, 650 * MIB, 900 * MIB),
            "memory: phase free -50 MiB (now 650 MiB, peak 900 MiB)"
        );
    }

    #[test]
    fn background_work_waits_for_the_decks_to_finish_loading() {
        assert!(may_start_quietly(None, 0));
        assert!(may_start_quietly(Some(2 * GIB), 0));
        assert!(!may_start_quietly(Some(2 * GIB), 1), "a deck loads");
        assert!(!may_start_quietly(Some(GIB), 0), "the system is short");
        assert!(!may_start_quietly(None, 2));
    }

    #[test]
    fn the_log_runs_every_two_seconds_for_a_minute_then_every_half_minute() {
        assert_eq!(next_line_after(0), Duration::from_secs(2));
        assert_eq!(next_line_after(59), Duration::from_secs(2));
        assert_eq!(next_line_after(60), Duration::from_secs(30));
    }

    #[test]
    fn the_line_names_every_counter() {
        publish(Counters {
            analysis_workers: 1,
            analysis_queued: 134,
            decks_loaded: 2,
            deck_audio_bytes: 300 * MIB,
            ..Counters::default()
        });
        let text = line();
        assert!(text.contains("footprint"), "{text}");
        assert!(
            text.contains(
                "analysis workers 1, queued 134 (measures 0); decks loaded 2 (300 MiB, 0 loading)"
            ),
            "{text}"
        );
    }

    /// What the engine and a whole app hold at start, in bytes, from the
    /// kernel's footprint. Run with `--nocapture` to see the numbers.
    #[test]
    #[cfg(target_vendor = "apple")]
    fn the_engine_and_the_app_at_start_are_measured() {
        let Some(before) = fades_separate::probe::footprint() else {
            return;
        };
        let (renderer, controller) = fades_engine::channel(48_000);
        let engine = fades_separate::probe::footprint().unwrap().current;
        let (app, _renderer) = crate::App::offline();
        let whole = fades_separate::probe::footprint().unwrap().current;
        println!(
            "engine at start: {} MiB; App::offline on top: {} MiB",
            engine.saturating_sub(before.current) / MIB,
            whole.saturating_sub(engine) / MIB
        );
        drop((renderer, controller, app));
    }
}

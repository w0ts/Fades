//! Evidence for dropouts and freezes, written to the log: the xruns and
//! overruns the engine counted since the last frame, frames that took long
//! (and where the time went), and a watchdog thread that notices a frame
//! that does not end. Everything here runs on the UI thread or on the
//! watchdog's own thread, never on the audio thread.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use fades_engine::StatsSnapshot;

/// A frame that takes longer is logged.
pub(crate) const SLOW_FRAME: Duration = Duration::from_millis(40);
/// A frame still running after this is logged by the watchdog thread.
const STALL: Duration = Duration::from_secs(1);
/// At most one line of a kind per this.
const LINE_GAP: Duration = Duration::from_secs(1);
/// How often the watchdog thread looks.
const WATCH_EVERY: Duration = Duration::from_millis(250);
/// How often it looks while the app sleeps (`idle_sleep`): no frame runs
/// then, and the one that wakes it is looked at in time.
const WATCH_SLEEPING: Duration = Duration::from_secs(30);

/// The parts of a frame, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    /// The decks' events, opening files and tracks.
    Decks,
    /// Keys, mappings, the engine's garbage and state.
    Input,
    /// Controllers, undo, pad modes.
    Controls,
    /// What the devices' syncs changed, and the audio they share.
    Sync,
    /// Dialogs and housekeeping windows.
    Dialogs,
    /// The top and status bars and the layout.
    Panels,
    /// The library browser, its pages and actions.
    Browser,
    /// The decks and the mixer.
    Centre,
    /// Loads, analysis and stem jobs finishing.
    Background,
    /// Preferences, add-on windows, prompts, toasts.
    Windows,
}

const PHASES: [Phase; 11] = [
    Phase::Idle,
    Phase::Decks,
    Phase::Input,
    Phase::Controls,
    Phase::Sync,
    Phase::Dialogs,
    Phase::Panels,
    Phase::Browser,
    Phase::Centre,
    Phase::Background,
    Phase::Windows,
];

impl Phase {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Idle => "between frames",
            Self::Decks => "decks",
            Self::Input => "input",
            Self::Controls => "controls",
            Self::Sync => "sync",
            Self::Dialogs => "dialogs",
            Self::Panels => "panels",
            Self::Browser => "browser",
            Self::Centre => "decks and mixer",
            Self::Background => "background work",
            Self::Windows => "windows",
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    fn from_index(i: u8) -> Self {
        PHASES.get(usize::from(i)).copied().unwrap_or(Self::Idle)
    }
}

/// One line at most per `gap`; the lines held back are counted.
#[derive(Debug)]
pub(crate) struct RateLimit {
    gap: Duration,
    last: Option<Instant>,
    held: u32,
}

impl RateLimit {
    pub(crate) fn new(gap: Duration) -> Self {
        Self {
            gap,
            last: None,
            held: 0,
        }
    }

    /// `Some(n)`: a line may go out at `now`, `n` were held back before it.
    pub(crate) fn allow(&mut self, now: Instant) -> Option<u32> {
        match self.last {
            Some(last) if now.saturating_duration_since(last) < self.gap => {
                self.held = self.held.saturating_add(1);
                None
            }
            _ => {
                self.last = Some(now);
                Some(std::mem::take(&mut self.held))
            }
        }
    }
}

/// Dropouts counted since the last line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dropouts {
    pub xruns: u64,
    pub overruns: u64,
}

/// Follows the engine's dropout counters from frame to frame.
#[derive(Debug)]
pub(crate) struct XrunWatch {
    last: Option<(u64, u64)>,
    pending: Dropouts,
    limit: RateLimit,
}

impl Default for XrunWatch {
    fn default() -> Self {
        Self {
            last: None,
            pending: Dropouts {
                xruns: 0,
                overruns: 0,
            },
            limit: RateLimit::new(LINE_GAP),
        }
    }
}

impl XrunWatch {
    /// The counters now; the dropouts to log, if any. The first reading
    /// only sets the start; counters that went down (a new engine) count
    /// from zero. Dropouts held back by the rate limit come with the next
    /// line.
    pub(crate) fn observe(&mut self, xruns: u64, overruns: u64, now: Instant) -> Option<Dropouts> {
        let since = |now: u64, before: u64| if now < before { now } else { now - before };
        if let Some((x, o)) = self.last.replace((xruns, overruns)) {
            self.pending.xruns += since(xruns, x);
            self.pending.overruns += since(overruns, o);
        }
        if self.pending.xruns + self.pending.overruns == 0 {
            return None;
        }
        self.limit.allow(now)?;
        Some(std::mem::replace(
            &mut self.pending,
            Dropouts {
                xruns: 0,
                overruns: 0,
            },
        ))
    }

    #[cfg(test)]
    pub(crate) fn started(&self) -> bool {
        self.last.is_some()
    }
}

/// The log line for dropouts: what the engine and the decks were doing.
pub(crate) fn dropout_line(
    d: Dropouts,
    stats: &StatsSnapshot,
    buffer_frames: Option<u32>,
    playing: &[bool],
) -> String {
    let decks: Vec<String> = playing
        .iter()
        .enumerate()
        .filter(|(_, p)| **p)
        .map(|(i, _)| char::from(b'A' + u8::try_from(i).unwrap_or(25)).to_string())
        .collect();
    let decks = if decks.is_empty() {
        "none".to_owned()
    } else {
        decks.join(", ")
    };
    let buffer = buffer_frames.map_or_else(|| "?".to_owned(), |f| f.to_string());
    format!(
        "audio dropout: +{} xruns, +{} overruns (total {} / {}); load {:.1} %, worst callback {:.2} ms, output latency {:.2} ms, buffer {buffer} frames; playing decks: {decks}",
        d.xruns,
        d.overruns,
        stats.xruns,
        stats.overruns,
        stats.load_permille as f64 / 10.0,
        stats.max_callback.as_secs_f64() * 1e3,
        stats.output_latency.as_secs_f64() * 1e3,
    )
}

/// What the UI thread is doing, for the watchdog thread.
#[derive(Debug)]
pub(crate) struct Heartbeat {
    epoch: Instant,
    /// Milliseconds from `epoch` to the start of the running frame, plus
    /// one; 0 between frames.
    entered: AtomicU64,
    phase: AtomicU8,
    frames: AtomicU64,
    /// The app sleeps: the watchdog thread looks rarely.
    asleep: AtomicBool,
}

/// The heartbeat read at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pulse {
    /// Frames begun so far.
    pub frame: u64,
    /// How long the running frame has run; `None` between frames.
    pub running: Option<Duration>,
    pub phase: Phase,
}

impl Heartbeat {
    fn new() -> Self {
        Self {
            epoch: Instant::now(),
            entered: AtomicU64::new(0),
            phase: AtomicU8::new(Phase::Idle as u8),
            frames: AtomicU64::new(0),
            asleep: AtomicBool::new(false),
        }
    }

    /// The app sleeps, or wakes.
    pub(crate) fn set_asleep(&self, asleep: bool) {
        self.asleep.store(asleep, Ordering::Relaxed);
    }

    /// How long the watchdog thread waits before it looks again.
    fn look_after(&self) -> Duration {
        if self.asleep.load(Ordering::Relaxed) {
            WATCH_SLEEPING
        } else {
            WATCH_EVERY
        }
    }

    fn millis(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.epoch).as_millis()).unwrap_or(u64::MAX - 1)
    }

    fn begin(&self, now: Instant) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.entered.store(self.millis(now) + 1, Ordering::Relaxed);
    }

    fn set_phase(&self, phase: Phase) {
        self.phase.store(phase as u8, Ordering::Relaxed);
    }

    fn end(&self) {
        self.entered.store(0, Ordering::Relaxed);
        self.set_phase(Phase::Idle);
    }

    pub(crate) fn pulse(&self, now: Instant) -> Pulse {
        let entered = self.entered.load(Ordering::Relaxed);
        Pulse {
            frame: self.frames.load(Ordering::Relaxed),
            running: (entered > 0)
                .then(|| Duration::from_millis(self.millis(now).saturating_sub(entered - 1))),
            phase: Phase::from_index(self.phase.load(Ordering::Relaxed)),
        }
    }
}

/// A frame that took long, and its longest parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SlowFrame {
    pub total: Duration,
    pub parts: Vec<(Phase, Duration)>,
    /// Slow frames not logged before this one (rate limit).
    pub held: u32,
}

impl fmt::Display for SlowFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "slow UI frame: {} ms (", self.total.as_millis())?;
        for (i, (phase, spent)) in self.parts.iter().enumerate() {
            let sep = if i == 0 { "" } else { ", " };
            write!(f, "{sep}{} {} ms", phase.label(), spent.as_millis())?;
        }
        write!(f, ")")?;
        if self.held > 0 {
            write!(f, ", {} more slow frames before it not logged", self.held)?;
        }
        Ok(())
    }
}

/// Times a frame's phases and says when the frame was slow.
#[derive(Debug)]
pub(crate) struct FrameWatch {
    beat: Arc<Heartbeat>,
    started: Option<Instant>,
    phase: Phase,
    since: Instant,
    spent: [Duration; PHASES.len()],
    limit: RateLimit,
}

impl Default for FrameWatch {
    fn default() -> Self {
        Self {
            beat: Arc::new(Heartbeat::new()),
            started: None,
            phase: Phase::Idle,
            since: Instant::now(),
            spent: [Duration::ZERO; PHASES.len()],
            limit: RateLimit::new(LINE_GAP),
        }
    }
}

impl FrameWatch {
    pub(crate) fn heartbeat(&self) -> &Arc<Heartbeat> {
        &self.beat
    }

    pub(crate) fn begin(&mut self, now: Instant) {
        self.started = Some(now);
        self.spent = [Duration::ZERO; PHASES.len()];
        self.beat.begin(now);
        self.phase = Phase::Idle;
        self.since = now;
        self.enter(Phase::Decks, now);
    }

    /// The frame moves on to `phase`.
    pub(crate) fn enter(&mut self, phase: Phase, now: Instant) {
        self.spent[self.phase.index()] += now.saturating_duration_since(self.since);
        self.phase = phase;
        self.since = now;
        self.beat.set_phase(phase);
    }

    /// What the last frame spent in each phase, by label (the measures).
    #[cfg(test)]
    pub(crate) fn spent(&self) -> Vec<(&'static str, Duration)> {
        PHASES
            .iter()
            .map(|&p| (p.label(), self.spent[p.index()]))
            .collect()
    }

    /// The frame ends; a slow one comes back to be logged (rate limited).
    pub(crate) fn end(&mut self, now: Instant) -> Option<SlowFrame> {
        self.enter(Phase::Idle, now);
        self.beat.end();
        let total = now.saturating_duration_since(self.started.take()?);
        if total < SLOW_FRAME {
            return None;
        }
        let held = self.limit.allow(now)?;
        let mut parts: Vec<(Phase, Duration)> = PHASES
            .iter()
            .map(|&p| (p, self.spent[p.index()]))
            .filter(|(p, d)| *p != Phase::Idle && d.as_millis() > 0)
            .collect();
        parts.sort_by_key(|p| std::cmp::Reverse(p.1));
        parts.truncate(3);
        Some(SlowFrame { total, parts, held })
    }
}

/// Reports a frame that has not ended: once past `STALL`, then each time
/// its running time doubles.
#[derive(Debug)]
pub(crate) struct StallWatch {
    frame: u64,
    next: Duration,
}

impl Default for StallWatch {
    fn default() -> Self {
        Self {
            frame: 0,
            next: STALL,
        }
    }
}

impl StallWatch {
    /// How long the running frame has been stuck, when that is news.
    pub(crate) fn check(&mut self, pulse: Pulse) -> Option<Duration> {
        let Some(running) = pulse.running else {
            self.next = STALL;
            return None;
        };
        if pulse.frame != self.frame {
            self.frame = pulse.frame;
            self.next = STALL;
        }
        if running < self.next {
            return None;
        }
        while self.next <= running {
            self.next *= 2;
        }
        Some(running)
    }
}

/// A frame stuck this long also names the last device calls.
const NAME_CALLS_AFTER: Duration = Duration::from_secs(10);

/// ", last device calls: ..." for a frame stuck long enough that a device
/// call is the likely cause; nothing before.
fn device_calls(stuck: Duration, now: Instant) -> String {
    if stuck < NAME_CALLS_AFTER {
        return String::new();
    }
    format!(", last device calls: {}", crate::audio_watch::recent(now))
}

/// Starts the thread that logs a UI frame that does not end. It stops once
/// the heartbeat is gone.
pub(crate) fn spawn_watchdog(beat: &Arc<Heartbeat>) {
    let beat: Weak<Heartbeat> = Arc::downgrade(beat);
    let spawned = std::thread::Builder::new()
        .name("fades-ui-watchdog".to_owned())
        .spawn(move || {
            let mut stalls = StallWatch::default();
            loop {
                let Some(wait) = beat.upgrade().map(|beat| beat.look_after()) else {
                    return;
                };
                std::thread::sleep(wait);
                let Some(beat) = beat.upgrade() else {
                    return;
                };
                let pulse = beat.pulse(Instant::now());
                if let Some(stuck) = stalls.check(pulse) {
                    log::warn!(
                        "UI thread stuck: frame {} has run {:.1} s so far, in {}{}",
                        pulse.frame,
                        stuck.as_secs_f64(),
                        pulse.phase.label(),
                        device_calls(stuck, Instant::now())
                    );
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("no UI watchdog: {e}");
    }
}

/// The app's watches.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    pub frame: FrameWatch,
    pub gap: crate::frame_gap::GapWatch,
    pub stalls: crate::frame_gap::StallWatch,
    pub audio: XrunWatch,
    /// The audio's recent load, for the separation's governor.
    pub load: crate::stem_jobs::LoadWatch,
}

impl Watch {
    /// With `thread`, a watchdog thread looks for frames that do not end.
    pub(crate) fn new(thread: bool) -> Self {
        let watch = Self::default();
        if thread {
            spawn_watchdog(watch.frame.heartbeat());
        }
        watch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_rate_limit_lets_one_line_a_gap_through_and_counts_the_rest() {
        let t = Instant::now();
        let mut limit = RateLimit::new(ms(1000));
        assert_eq!(limit.allow(t), Some(0));
        assert_eq!(limit.allow(t + ms(10)), None);
        assert_eq!(limit.allow(t + ms(999)), None);
        assert_eq!(limit.allow(t + ms(1000)), Some(2));
        assert_eq!(limit.allow(t + ms(3000)), Some(0));
    }

    #[test]
    fn dropouts_are_the_counters_growth_and_wait_out_the_rate_limit() {
        let t = Instant::now();
        let mut watch = XrunWatch::default();
        assert_eq!(
            watch.observe(5, 2, t),
            None,
            "the first reading is the start"
        );
        assert_eq!(watch.observe(5, 2, t + ms(16)), None);
        let first = watch.observe(7, 2, t + ms(32));
        assert_eq!(
            first,
            Some(Dropouts {
                xruns: 2,
                overruns: 0
            })
        );
        // Within the gap: kept, then told with the next line.
        assert_eq!(watch.observe(8, 3, t + ms(48)), None);
        assert_eq!(watch.observe(8, 4, t + ms(64)), None);
        let merged = watch.observe(8, 4, t + ms(1100));
        assert_eq!(
            merged,
            Some(Dropouts {
                xruns: 1,
                overruns: 2
            })
        );
        assert_eq!(watch.observe(8, 4, t + ms(2200)), None);
    }

    #[test]
    fn counters_of_a_new_engine_count_from_zero() {
        let t = Instant::now();
        let mut watch = XrunWatch::default();
        watch.observe(40, 9, t);
        let after_restart = watch.observe(1, 0, t + ms(16));
        assert_eq!(
            after_restart,
            Some(Dropouts {
                xruns: 1,
                overruns: 0
            })
        );
    }

    #[test]
    fn the_dropout_line_tells_the_engine_and_the_playing_decks() {
        let stats = StatsSnapshot {
            callbacks: 100,
            xruns: 3,
            overruns: 1,
            max_callback: Duration::from_micros(4500),
            output_latency: Duration::from_micros(8250),
            load_permille: 734,
            stalls: 0,
            last_stall: Duration::ZERO,
        };
        let line = dropout_line(
            Dropouts {
                xruns: 2,
                overruns: 1,
            },
            &stats,
            Some(192),
            &[true, false, true, false],
        );
        assert_eq!(
            line,
            "audio dropout: +2 xruns, +1 overruns (total 3 / 1); load 73.4 %, worst callback 4.50 ms, output latency 8.25 ms, buffer 192 frames; playing decks: A, C"
        );
        let idle = dropout_line(
            Dropouts {
                xruns: 1,
                overruns: 0,
            },
            &stats,
            None,
            &[false; 4],
        );
        assert!(
            idle.ends_with("buffer ? frames; playing decks: none"),
            "{idle}"
        );
    }

    #[test]
    fn a_slow_frame_tells_its_longest_parts() {
        let t = Instant::now();
        let mut watch = FrameWatch::default();
        watch.begin(t);
        watch.enter(Phase::Input, t + ms(5));
        watch.enter(Phase::Browser, t + ms(10));
        watch.enter(Phase::Centre, t + ms(250));
        watch.enter(Phase::Background, t + ms(270));
        watch.enter(Phase::Windows, t + ms(300));
        let slow = watch.end(t + ms(302)).expect("slow");
        assert_eq!(slow.total, ms(302));
        assert_eq!(
            slow.parts,
            vec![
                (Phase::Browser, ms(240)),
                (Phase::Background, ms(30)),
                (Phase::Centre, ms(20)),
            ]
        );
        assert_eq!(
            slow.to_string(),
            "slow UI frame: 302 ms (browser 240 ms, background work 30 ms, decks and mixer 20 ms)"
        );
    }

    #[test]
    fn quick_frames_are_not_told_and_slow_ones_are_rate_limited() {
        let t = Instant::now();
        let mut watch = FrameWatch::default();
        watch.begin(t);
        assert_eq!(watch.end(t + ms(16)), None);
        watch.begin(t + ms(20));
        assert!(watch.end(t + ms(200)).is_some());
        watch.begin(t + ms(210));
        assert_eq!(watch.end(t + ms(400)), None, "within the gap");
        watch.begin(t + ms(1300));
        let next = watch.end(t + ms(1500)).expect("after the gap");
        assert_eq!(next.held, 1);
        assert!(
            next.to_string()
                .ends_with(", 1 more slow frames before it not logged")
        );
    }

    #[test]
    fn the_heartbeat_tells_a_running_frame_and_its_phase() {
        let mut watch = FrameWatch::default();
        let t = Instant::now();
        let idle = watch.heartbeat().pulse(t);
        assert_eq!(
            (idle.frame, idle.running, idle.phase),
            (0, None, Phase::Idle)
        );
        watch.begin(t);
        watch.enter(Phase::Browser, t);
        let pulse = watch.heartbeat().pulse(t + ms(1500));
        assert_eq!(pulse.frame, 1);
        assert_eq!(pulse.phase, Phase::Browser);
        let running = pulse.running.expect("in a frame");
        assert!(running >= ms(1400) && running <= ms(1600), "{running:?}");
        watch.end(t + ms(1600));
        assert_eq!(watch.heartbeat().pulse(t + ms(1700)).running, None);
    }

    #[test]
    fn a_long_stall_names_the_last_device_calls() {
        let now = Instant::now();
        assert_eq!(device_calls(Duration::from_secs(4), now), "");
        crate::audio_watch::note("listing the audio devices");
        let said = device_calls(Duration::from_secs(16), now);
        assert!(said.starts_with(", last device calls: "), "{said}");
    }

    #[test]
    fn a_stuck_frame_is_told_past_a_second_then_as_it_doubles() {
        let pulse = |frame, running: Option<u64>| Pulse {
            frame,
            running: running.map(ms),
            phase: Phase::Browser,
        };
        let mut stalls = StallWatch::default();
        assert_eq!(stalls.check(pulse(1, Some(250))), None);
        assert_eq!(stalls.check(pulse(1, Some(1000))), Some(ms(1000)));
        assert_eq!(stalls.check(pulse(1, Some(1250))), None);
        assert_eq!(stalls.check(pulse(1, Some(2000))), Some(ms(2000)));
        assert_eq!(stalls.check(pulse(1, Some(3500))), None);
        assert_eq!(stalls.check(pulse(1, Some(4100))), Some(ms(4100)));
        // A new frame starts over.
        assert_eq!(stalls.check(pulse(2, Some(1200))), Some(ms(1200)));
        assert_eq!(stalls.check(pulse(2, None)), None);
        assert_eq!(stalls.check(pulse(3, Some(1100))), Some(ms(1100)));
    }
}

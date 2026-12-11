//! Hitches between frames, and stalls of the audio device. While the app
//! wants a frame right after the last (decks playing), a long time from
//! one frame's start to the next is a freeze the user sees, even when the
//! frames' own work was short (the time went to drawing, presenting, or
//! the event loop not waking).

use std::fmt;
use std::time::{Duration, Instant};

use crate::watchdog::{RateLimit, SLOW_FRAME};

/// Time outside the frames' own work that makes a gap worth telling
/// (a frame waits up to one display refresh to be shown).
const OUTSIDE: Duration = Duration::from_millis(20);
/// At most one line per this.
const LINE_GAP: Duration = Duration::from_secs(1);

/// A long time between two frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameGap {
    /// From the first frame's start to the next one's.
    pub gap: Duration,
    /// The first frame's own work.
    pub own: Duration,
    /// From one frame's start to the next as the app asked for it (zero:
    /// at the next refresh).
    pub planned: Duration,
    /// Gaps not logged before this one (rate limit).
    pub held: u32,
}

impl fmt::Display for FrameGap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "UI frame gap: {} ms from one frame to the next",
            self.gap.as_millis()
        )?;
        if !self.planned.is_zero() {
            write!(f, " ({} ms planned)", self.planned.as_millis())?;
        }
        write!(
            f,
            ", the frame's own work {} ms, {} ms outside it (drawing, presenting or waiting for events)",
            self.own.as_millis(),
            self.gap.saturating_sub(self.own).as_millis()
        )?;
        if self.held > 0 {
            write!(f, ", {} more gaps before it not logged", self.held)?;
        }
        Ok(())
    }
}

/// Times frames from start to start.
#[derive(Debug)]
pub(crate) struct GapWatch {
    started: Option<Instant>,
    /// The last frame's start, own work and the time it planned to the
    /// next frame's start, when it wanted the next frame soon.
    last: Option<(Instant, Duration, Duration)>,
    limit: RateLimit,
}

impl Default for GapWatch {
    fn default() -> Self {
        Self {
            started: None,
            last: None,
            limit: RateLimit::new(LINE_GAP),
        }
    }
}

impl GapWatch {
    /// A frame starts; a long gap since the last comes back to be logged.
    pub(crate) fn begin(&mut self, now: Instant) -> Option<FrameGap> {
        self.started = Some(now);
        let (start, own, planned) = self.last.take()?;
        let gap = now.saturating_duration_since(start);
        if !is_hitch(gap, own, planned) {
            return None;
        }
        let held = self.limit.allow(now)?;
        Some(FrameGap {
            gap,
            own,
            planned,
            held,
        })
    }

    /// The frame ends; `next`: it asked for the next frame this long after
    /// its own start (zero: at once; the window shown), so a longer gap is
    /// a hitch. `None`: no frame wanted soon.
    pub(crate) fn end(&mut self, now: Instant, next: Option<Duration>) {
        let Some(start) = self.started.take() else {
            return;
        };
        self.last = next.map(|planned| (start, now.saturating_duration_since(start), planned));
    }

    /// The app sleeps (`idle_sleep`): the time until the next frame is not
    /// a hitch.
    pub(crate) fn rest(&mut self) {
        self.started = None;
        self.last = None;
    }

    /// Whether the last frame waits for the next one at once.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> bool {
        self.last.is_some()
    }
}

/// Whether `gap` from one frame's start to the next is a hitch, after a
/// frame of `own` work that planned the next `planned` after its start:
/// long, and late by more than a frame waits to be shown.
fn is_hitch(gap: Duration, own: Duration, planned: Duration) -> bool {
    gap >= SLOW_FRAME && gap.saturating_sub(own.max(planned)) >= OUTSIDE
}

/// Stalls of the audio device (`fades_engine::StatsSnapshot::stalls`):
/// stretches with no callback, as when a device stops and restarts its
/// stream. The audio is silent meanwhile.
#[derive(Debug)]
pub(crate) struct StallWatch {
    seen: Option<u64>,
    pending: u64,
    limit: RateLimit,
}

impl Default for StallWatch {
    fn default() -> Self {
        Self {
            seen: None,
            pending: 0,
            limit: RateLimit::new(LINE_GAP),
        }
    }
}

impl StallWatch {
    /// The engine counted `stalls`, the latest `last` long; the line to log
    /// when there are new ones (rate limited).
    pub(crate) fn observe(&mut self, stalls: u64, last: Duration, now: Instant) -> Option<String> {
        if let Some(seen) = self.seen.replace(stalls) {
            // A new engine counts from zero.
            self.pending += if stalls < seen { stalls } else { stalls - seen };
        }
        if self.pending == 0 {
            return None;
        }
        self.limit.allow(now)?;
        let count = std::mem::take(&mut self.pending);
        Some(stall_line(count, last))
    }

    #[cfg(test)]
    pub(crate) fn started(&self) -> bool {
        self.seen.is_some()
    }
}

fn stall_line(count: u64, last: Duration) -> String {
    format!(
        "audio stalled: the device did not ask for audio for {} ms ({count} stall{} since the last line); the output was silent meanwhile",
        last.as_millis(),
        if count == 1 { "" } else { "s" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The next frame wanted at once.
    const NOW: Option<Duration> = Some(Duration::ZERO);

    #[test]
    fn a_frame_planned_later_is_late_only_past_its_plan() {
        // While stems separate, frames start 30 ms apart.
        assert!(
            !is_hitch(ms(40), ms(5), ms(30)),
            "on plan, shown a refresh later"
        );
        assert!(!is_hitch(ms(48), ms(5), ms(30)));
        assert!(is_hitch(ms(82), ms(5), ms(30)), "a real hitch");
        // A long frame's own work is not counted as a gap (it is a slow frame).
        assert!(!is_hitch(ms(60), ms(45), ms(30)));
        // At the screen's refresh, as before.
        assert!(is_hitch(ms(40), ms(5), ms(0)));
        assert!(!is_hitch(ms(30), ms(5), ms(0)), "shorter than a slow frame");
    }

    #[test]
    fn a_planned_gap_tells_its_plan() {
        let t = Instant::now();
        let mut watch = GapWatch::default();
        watch.begin(t);
        watch.end(t + ms(5), Some(ms(30)));
        assert_eq!(watch.begin(t + ms(45)), None, "on plan");
        watch.end(t + ms(50), Some(ms(30)));
        let gap = watch.begin(t + ms(45 + 82)).expect("a hitch");
        assert_eq!(
            gap.to_string(),
            "UI frame gap: 82 ms from one frame to the next (30 ms planned), the frame's own work 5 ms, 77 ms outside it (drawing, presenting or waiting for events)"
        );
    }

    #[test]
    fn device_stalls_are_told_once_a_second_with_the_latest_length() {
        let t = Instant::now();
        let mut watch = StallWatch::default();
        assert_eq!(watch.observe(0, ms(0), t), None, "the first look");
        assert_eq!(
            watch.observe(1, ms(250), t + ms(10)).as_deref(),
            Some(
                "audio stalled: the device did not ask for audio for 250 ms (1 stall since the last line); the output was silent meanwhile"
            )
        );
        assert_eq!(watch.observe(3, ms(240), t + ms(500)), None, "rate limited");
        let line = watch
            .observe(3, ms(240), t + ms(1100))
            .expect("after the gap");
        assert!(line.contains("240 ms (2 stalls"), "{line}");
        assert_eq!(watch.observe(0, ms(0), t + ms(3000)), None, "a new engine");
    }

    #[test]
    fn a_hitch_between_quick_frames_is_told_with_the_frame_s_own_work() {
        let t = Instant::now();
        let mut watch = GapWatch::default();
        assert_eq!(watch.begin(t), None, "the first frame has no gap");
        watch.end(t + ms(5), NOW);
        assert_eq!(watch.begin(t + ms(16)), None, "a display refresh");
        watch.end(t + ms(22), NOW);
        let gap = watch.begin(t + ms(16 + 70)).expect("a hitch");
        assert_eq!((gap.gap, gap.own, gap.held), (ms(70), ms(6), 0));
        assert_eq!(gap.planned, ms(0));
        assert_eq!(
            gap.to_string(),
            "UI frame gap: 70 ms from one frame to the next, the frame's own work 6 ms, 64 ms outside it (drawing, presenting or waiting for events)"
        );
    }

    #[test]
    fn idle_frames_long_frames_and_repeats_are_not_told() {
        let t = Instant::now();
        let mut watch = GapWatch::default();
        watch.begin(t);
        watch.end(t + ms(5), None);
        assert_eq!(watch.begin(t + ms(500)), None, "idle: no frame wanted");
        // The frame itself was long (logged as a slow frame): the time
        // outside it was a refresh.
        watch.end(t + ms(560), NOW);
        assert_eq!(watch.begin(t + ms(570)), None);
        watch.end(t + ms(575), NOW);
        assert!(watch.begin(t + ms(700)).is_some());
        watch.end(t + ms(705), NOW);
        assert_eq!(watch.begin(t + ms(800)), None, "within the line gap");
        watch.end(t + ms(805), NOW);
        let next = watch.begin(t + ms(1800)).expect("after the line gap");
        assert_eq!(next.held, 1);
    }
}

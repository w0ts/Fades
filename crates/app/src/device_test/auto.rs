//! The automatic Performance test: started with `FADES_RUN_PERFORMANCE=1`
//! (a computer launches the app on a device with it, waits and copies the
//! log and the spike files off), or `long` / `long:<seconds>` for the long
//! row instead of the grid (`matrix::long`). The Diagnose recorder is on for the run
//! without changing the saved switch; the test starts once, as the page's
//! Test button does, when the app is ready, and the log says how it ended.
//! Pure rules with tests; the app's side is `app::auto_performance`.

use std::time::{Duration, Instant};

use super::Refusal;
use super::matrix::long::LongRow;

/// The variable that asks for the automatic run.
pub const FLAG: &str = "FADES_RUN_PERFORMANCE";

/// What the automatic run plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The usual grid, as the Test button runs it (`1`).
    Grid,
    /// The long row (`long`, or `long:<seconds>` of play).
    Long(LongRow),
}

impl Row {
    /// From the variable's value: `1`, `long` or `long:<seconds>` (more
    /// than zero); anything else asks for nothing.
    pub fn from_value(value: &str) -> Option<Self> {
        match value.trim() {
            "1" => Some(Self::Grid),
            "long" => Some(Self::Long(LongRow::default())),
            other => {
                let secs = other.strip_prefix("long:")?.trim().parse().ok()?;
                LongRow::playing(secs).map(Self::Long)
            }
        }
    }
}

/// Frames the app is up before the run may start (the first-launch page
/// waits as long).
pub const SETTLE_FRAMES: u32 = 45;

/// How long a refused run is tried again before it gives up.
pub const RETRY_FOR: Duration = Duration::from_secs(60);

/// Why the automatic run does not start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The audio did not start: there is no stream to measure in.
    NoAudio,
    /// What the Test button would say (`guard::may_start`).
    Refused(Refusal),
    /// The page did not take the start (a download running).
    PageBusy,
}

impl Why {
    /// The reason, for the log.
    pub fn message(self) -> String {
        match self {
            Self::NoAudio => "the audio did not start".to_owned(),
            Self::Refused(r) => r.message(),
            Self::PageBusy => "the Performance page is busy".to_owned(),
        }
    }

    /// The reason without its figures: a low memory that moves by a MiB
    /// is the same reason.
    fn kind(self) -> &'static str {
        match self {
            Self::NoAudio => "no audio",
            Self::Refused(r) => r.text(),
            Self::PageBusy => "page busy",
        }
    }
}

/// What the app is like now, for the automatic run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    /// Just started: the first frames go by first.
    Settling,
    /// The scenario rows are on the Performance page: it opens first.
    OpenPage,
    Go,
    Not(Why),
}

/// Whether the automatic run may start: after the first `SETTLE_FRAMES`,
/// with the Performance page open (`page`), the audio running (`audio`)
/// and the Test button's own rule passing (`start`).
pub fn readiness(frames: u32, page: bool, audio: bool, start: Result<(), Refusal>) -> Ready {
    if frames < SETTLE_FRAMES {
        Ready::Settling
    } else if !audio {
        Ready::Not(Why::NoAudio)
    } else if let Err(why) = start {
        Ready::Not(Why::Refused(why))
    } else if !page {
        Ready::OpenPage
    } else {
        Ready::Go
    }
}

/// What the app does this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Nothing,
    OpenPage,
    Start,
    /// Refused for a new reason: said once, tried again.
    Waits(Why),
    /// Refused for `RETRY_FOR`: the run is given up.
    GiveUp(Why),
}

/// Where the automatic run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoRun {
    /// Not asked for.
    #[default]
    Off,
    /// Asked for, not started: refused first at `since`, last for `last`;
    /// it plays `row`.
    Waiting {
        since: Option<Instant>,
        last: Option<Why>,
        row: Row,
    },
    Running,
    /// Ended or given up: never again in this launch.
    Done,
}

impl AutoRun {
    /// From the variable's value (`Row::from_value`).
    pub fn from_value(value: Option<&str>) -> Self {
        value
            .and_then(Row::from_value)
            .map_or(Self::Off, |row| Self::Waiting {
                since: None,
                last: None,
                row,
            })
    }

    /// From the environment.
    pub fn from_env() -> Self {
        let value = fades_formats::env::var(FLAG);
        let auto = Self::from_value(value.as_deref());
        match (auto.waiting(), value.as_deref().map(str::trim)) {
            (true, Some(v)) => log::info!("performance test: automatic run asked ({FLAG}={v})"),
            (false, Some(v)) if !v.is_empty() => log::warn!(
                "performance test: {FLAG}={v} not understood (1, long or long:<seconds>), no automatic run"
            ),
            _ => {}
        }
        auto
    }

    /// The long row, when that is what a run still waiting plays.
    pub fn long_row(self) -> Option<LongRow> {
        match self {
            Self::Waiting {
                row: Row::Long(long),
                ..
            } => Some(long),
            _ => None,
        }
    }

    /// Whether the run was asked for: the Diagnose recorder is on for the
    /// whole launch, before, during and after the test.
    pub fn diagnose(self) -> bool {
        self != Self::Off
    }

    /// Whether the run still waits to start.
    pub fn waiting(self) -> bool {
        matches!(self, Self::Waiting { .. })
    }

    /// One frame of a waiting run, with what the app is like at `now`.
    pub fn step(&mut self, ready: Ready, now: Instant) -> Step {
        let Self::Waiting { since, last, .. } = self else {
            return Step::Nothing;
        };
        match ready {
            Ready::Settling => Step::Nothing,
            Ready::OpenPage => Step::OpenPage,
            Ready::Go => Step::Start,
            Ready::Not(why) => {
                let first = *since.get_or_insert(now);
                if now.duration_since(first) >= RETRY_FOR {
                    *self = Self::Done;
                    Step::GiveUp(why)
                } else if last.is_some_and(|l| l.kind() == why.kind()) {
                    Step::Nothing
                } else {
                    *last = Some(why);
                    Step::Waits(why)
                }
            }
        }
    }

    /// The test started.
    pub fn started(&mut self) {
        if self.waiting() {
            *self = Self::Running;
        }
    }

    /// A test ended; whether it was the automatic one.
    pub fn ended(&mut self) -> bool {
        let was = *self == Self::Running;
        if was {
            *self = Self::Done;
        }
        was
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOW: Refusal = Refusal::LibraryBusy;

    #[test]
    fn only_one_asks_for_the_run() {
        assert!(AutoRun::from_value(Some("1")).waiting());
        assert!(AutoRun::from_value(Some(" 1\n")).waiting());
        for no in [None, Some(""), Some("0"), Some("yes"), Some("true")] {
            assert_eq!(AutoRun::from_value(no), AutoRun::Off, "{no:?}");
        }
        assert!(!AutoRun::Off.diagnose());
        assert!(AutoRun::from_value(Some("1")).diagnose());
        assert!(AutoRun::Running.diagnose() && AutoRun::Done.diagnose());
    }

    #[test]
    fn long_asks_for_the_long_row_and_its_seconds_may_be_given() {
        use std::time::Duration;
        assert_eq!(Row::from_value("1"), Some(Row::Grid));
        assert_eq!(
            Row::from_value(" long\n"),
            Some(Row::Long(LongRow::default()))
        );
        let ten = Row::from_value("long:600").and_then(|r| match r {
            Row::Long(l) => Some(l.play),
            Row::Grid => None,
        });
        assert_eq!(ten, Some(Duration::from_secs(600)));
        for no in [
            "long:", "long:0", "long:abc", "long:-5", "longer", "LONG", "2",
        ] {
            assert_eq!(Row::from_value(no), None, "{no:?}");
            assert_eq!(AutoRun::from_value(Some(no)), AutoRun::Off, "{no:?}");
        }
        let long = AutoRun::from_value(Some("long"));
        assert!(long.waiting() && long.diagnose());
        assert_eq!(long.long_row(), Some(LongRow::default()));
        assert_eq!(AutoRun::from_value(Some("1")).long_row(), None, "the grid");
        let mut started = long;
        started.started();
        assert_eq!(started.long_row(), None, "only a run still waiting");
    }

    #[test]
    fn ready_after_the_first_frames_with_audio_the_rule_passing_and_the_page_open() {
        assert_eq!(readiness(0, true, true, Ok(())), Ready::Settling);
        assert_eq!(
            readiness(SETTLE_FRAMES - 1, true, true, Ok(())),
            Ready::Settling
        );
        assert_eq!(
            readiness(SETTLE_FRAMES, true, false, Ok(())),
            Ready::Not(Why::NoAudio)
        );
        assert_eq!(
            readiness(SETTLE_FRAMES, true, true, Err(LOW)),
            Ready::Not(Why::Refused(LOW))
        );
        assert_eq!(
            readiness(SETTLE_FRAMES, false, true, Err(LOW)),
            Ready::Not(Why::Refused(LOW)),
            "the page opens only when the test could start"
        );
        assert_eq!(
            readiness(SETTLE_FRAMES, false, true, Ok(())),
            Ready::OpenPage
        );
        assert_eq!(readiness(SETTLE_FRAMES, true, true, Ok(())), Ready::Go);
    }

    #[test]
    fn a_run_not_asked_for_does_nothing() {
        let mut auto = AutoRun::Off;
        assert_eq!(auto.step(Ready::Go, Instant::now()), Step::Nothing);
        auto.started();
        assert_eq!(auto, AutoRun::Off);
        assert!(
            !auto.ended(),
            "a test from the page is not the automatic one"
        );
    }

    #[test]
    fn it_starts_once_and_says_when_its_own_test_ended() {
        let mut auto = AutoRun::from_value(Some("1"));
        let now = Instant::now();
        assert_eq!(auto.step(Ready::Settling, now), Step::Nothing);
        assert_eq!(auto.step(Ready::OpenPage, now), Step::OpenPage);
        assert_eq!(auto.step(Ready::Go, now), Step::Start);
        auto.started();
        assert_eq!(auto, AutoRun::Running);
        assert_eq!(auto.step(Ready::Go, now), Step::Nothing, "running");
        assert!(auto.ended());
        assert_eq!(auto, AutoRun::Done);
        assert!(!auto.ended(), "said once");
        assert_eq!(auto.step(Ready::Go, now), Step::Nothing, "never again");
    }

    #[test]
    fn a_refusal_is_said_once_per_reason_and_given_up_after_a_minute() {
        let mut auto = AutoRun::from_value(Some("1"));
        let t0 = Instant::now();
        let busy = Why::Refused(LOW);
        assert_eq!(auto.step(Ready::Not(busy), t0), Step::Waits(busy));
        let later = t0 + Duration::from_secs(10);
        assert_eq!(auto.step(Ready::Not(busy), later), Step::Nothing);
        let next = t0 + Duration::from_secs(20);
        assert_eq!(
            auto.step(Ready::Not(Why::NoAudio), next),
            Step::Waits(Why::NoAudio)
        );
        let end = t0 + RETRY_FOR;
        assert_eq!(
            auto.step(Ready::Not(Why::NoAudio), end),
            Step::GiveUp(Why::NoAudio)
        );
        assert_eq!(auto, AutoRun::Done);
        assert_eq!(auto.step(Ready::Go, end), Step::Nothing);
    }

    #[test]
    fn a_low_memory_that_moves_is_said_once() {
        let mut auto = AutoRun::from_value(Some("1"));
        let t0 = Instant::now();
        let low = |available_mib| {
            Ready::Not(Why::Refused(Refusal::MemoryLow {
                available_mib,
                needed_mib: 1122,
            }))
        };
        assert!(matches!(auto.step(low(900), t0), Step::Waits(_)));
        assert_eq!(auto.step(low(901), t0), Step::Nothing);
    }

    #[test]
    fn a_refusal_that_clears_in_time_starts_the_run() {
        let mut auto = AutoRun::from_value(Some("1"));
        let t0 = Instant::now();
        auto.step(Ready::Not(Why::Refused(LOW)), t0);
        let soon = t0 + Duration::from_secs(30);
        assert_eq!(auto.step(Ready::Go, soon), Step::Start);
    }
}

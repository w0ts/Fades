//! The long row: instead of the grid, one scenario played for minutes, to
//! see where the stem model's time settles under sustained load (on some
//! devices it slows as the graphics processor warms). The bench runs first
//! (it loads the model the row separates with), then the test rests with
//! nothing playing and nothing separated so the device cools, then four
//! decks play with live stems on the Light keylock for [`LongRow::play`].
//! Every [`SPAN`] one log line gives that span's numbers; the usual
//! end-of-row line follows. Its result is only logged: it is never saved,
//! so it never changes the device's tier.
//!
//! [`execute_long`] is the schedule against [`Lab`]; the span bookkeeping
//! and its log line are pure.

use std::ops::Range;
use std::time::Duration;

use fades_capability::{
    Env, KeylockQuality, Scenario, ScenarioResult, StemMode, Verdict, scenario_passes, verdict,
};

use super::live::WindowTime;
use super::measure::SoFar;
use super::{BenchOutcome, Lab, Update, note_run, result_of};
use crate::device_test::Abort;

/// The span each log line of the long row covers.
pub const SPAN: Duration = Duration::from_secs(30);

/// Counted past the row's play time, so the last span ends inside the count
/// and is logged with the others.
pub const SLACK: Duration = Duration::from_secs(1);

/// The scenario the long row plays.
pub const SCENARIO: Scenario = Scenario {
    decks: 4,
    stems: StemMode::Realtime,
    keylock: KeylockQuality::Light,
};

/// How long the long row rests and plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongRow {
    /// Nothing plays and nothing is separated: the device cools.
    pub rest: Duration,
    /// The scenario plays (counted), after its usual settle.
    pub play: Duration,
}

impl LongRow {
    pub const REST: Duration = Duration::from_secs(60);
    pub const PLAY: Duration = Duration::from_secs(300);

    /// The row playing for `play_s` seconds (none for zero).
    pub fn playing(play_s: u64) -> Option<Self> {
        (play_s > 0).then(|| Self {
            rest: Self::REST,
            play: Duration::from_secs(play_s),
        })
    }

    /// The time it counts: its play time and [`SLACK`].
    pub fn count(self) -> Duration {
        self.play + SLACK
    }
}

impl Default for LongRow {
    fn default() -> Self {
        Self {
            rest: Self::REST,
            play: Self::PLAY,
        }
    }
}

/// When the spans of a row end, and which windows each holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Spans {
    every_s: f32,
    from_s: f32,
    windows_from: usize,
}

/// One span that ended: from when to when (seconds since the decks began
/// to play) and the indices of its windows.
#[derive(Debug, Clone, PartialEq)]
pub struct SpanEnd {
    pub from_s: f32,
    pub to_s: f32,
    pub windows: Range<usize>,
}

impl Spans {
    /// Spans of `every`, the first from `start_s` (the count's start).
    pub fn new(every: Duration, start_s: f32) -> Self {
        Self {
            every_s: every.as_secs_f32(),
            from_s: start_s,
            windows_from: 0,
        }
    }

    /// At `now_s`, with `windows` windows run so far: the span that ends
    /// now, if one is due. The windows before the first span's start (the
    /// settle's) count in the first.
    pub fn due(&mut self, now_s: f32, windows: usize) -> Option<SpanEnd> {
        if now_s - self.from_s < self.every_s {
            return None;
        }
        let end = SpanEnd {
            from_s: self.from_s,
            to_s: now_s,
            windows: self.windows_from..windows.max(self.windows_from),
        };
        self.from_s = now_s;
        self.windows_from = end.windows.end;
        Some(end)
    }
}

/// What one span's log line says.
#[derive(Debug, Clone, PartialEq)]
pub struct SpanFigures<'a> {
    pub from_s: f32,
    pub to_s: f32,
    /// The windows the separator ran in the span.
    pub windows: &'a [WindowTime],
    /// The least stem buffer any deck had in the span, by the row's rules.
    pub least_buffer_s: Option<f32>,
    /// The callbacks of the span, read as a run's numbers so far are.
    pub audio: Option<SoFar>,
    /// The thermal state's number, where the system tells.
    pub thermal: Option<i64>,
    pub footprint_mib: Option<u64>,
}

/// The mean and the largest of `xs`; none when empty.
fn mean_max(xs: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
    let (n, sum, max) = xs.fold((0u32, 0.0f32, f32::MIN), |(n, s, m), x| {
        (n + 1, s + x, m.max(x))
    });
    (n > 0).then_some((sum / n as f32, max))
}

fn secs(mean_max: Option<(f32, f32)>) -> String {
    mean_max.map_or_else(
        || "none".to_owned(),
        |(mean, max)| format!("mean {mean:.3} s, max {max:.3} s"),
    )
}

/// The thermal state's name, where the system tells.
pub fn thermal_text(thermal: Option<i64>) -> &'static str {
    thermal.map_or("not told", crate::spikes::system::thermal_name)
}

/// The log line of one span.
pub fn span_line(f: &SpanFigures<'_>) -> String {
    let model = mean_max(f.windows.iter().map(|w| w.model_s));
    let cycle = mean_max(f.windows.iter().map(|w| w.cycle_s));
    let audio = f.audio.map_or_else(
        || "no callbacks counted".to_owned(),
        |a| {
            format!(
                "{} drops, avg load {:.0} %, p99 load {:.0} %, max load {:.0} %",
                a.dropouts, a.avg_load_pct, a.p99_load_pct, a.max_load_pct
            )
        },
    );
    format!(
        "long row {:.0}-{:.0} s: {} windows, model {}, cycle {}, min stem buffer {}, {audio}, thermal {}, footprint {}",
        f.from_s,
        f.to_s,
        f.windows.len(),
        secs(model),
        secs(cycle),
        f.least_buffer_s
            .map_or_else(|| "none".to_owned(), |b| format!("{b:.2} s")),
        thermal_text(f.thermal),
        f.footprint_mib
            .map_or_else(|| "not told".to_owned(), |m| format!("{m} MiB")),
    )
}

/// The long row: the bench (its model separates the row), the rest, then
/// the one scenario for `row.play`. Its result is the row's; none when this
/// device has no live stems (no bench, or stems are off).
pub fn execute_long(
    lab: &mut dyn Lab,
    row: LongRow,
    with_stems: bool,
    env: Env,
    sink: &mut dyn FnMut(Update),
) -> Result<Option<ScenarioResult>, Abort> {
    if !with_stems {
        log::warn!("performance test: long row: stems are off, no live stems to play");
        return Ok(None);
    }
    sink(Update::BenchStarted);
    match lab.bench()? {
        BenchOutcome::Done { report, .. } => sink(Update::BenchDone(report)),
        BenchOutcome::Skipped(why) => {
            log::warn!("performance test: long row: no live stems here: {why:?}");
            sink(Update::BenchSkipped(why));
            return Ok(None);
        }
    }
    log::info!(
        "performance test: long row: resting {} s (nothing plays, nothing is separated)",
        row.rest.as_secs()
    );
    lab.rest(row.rest)?;
    let s = SCENARIO;
    log::info!(
        "performance test: long row: {} decks, {:?} stems, {:?} keylock for {} s, a line every {} s",
        s.decks,
        s.stems,
        s.keylock,
        row.play.as_secs(),
        SPAN.as_secs()
    );
    sink(Update::Started(s));
    let mut progress = |f: f32, n: Option<SoFar>| sink(Update::Progress(s, f, n));
    let m = lab.run_long(s, row.count(), &mut progress)?;
    let judged = scenario_passes(&m, &env);
    note_run(s, &m, &judged, &lab.prepare_note(), &lab.streaming_note());
    let passed = verdict(&judged, None) == Verdict::Pass;
    let result = result_of(s, &m, passed, false);
    sink(Update::Done {
        result,
        fail: judged.err(),
    });
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use fades_capability::{Backend, BenchBackend, Measured, Skipped, StemBench, StemModel};

    use super::*;
    use crate::device_test::matrix::bench::BenchReport;

    fn w(cycle_s: f32, model_s: f32) -> WindowTime {
        WindowTime { cycle_s, model_s }
    }

    #[test]
    fn the_row_plays_five_minutes_after_a_minute_of_rest_unless_told() {
        let row = LongRow::default();
        assert_eq!(row.rest, Duration::from_secs(60));
        assert_eq!(row.play, Duration::from_secs(300));
        assert_eq!(row.count(), Duration::from_secs(301));
        assert_eq!(
            LongRow::playing(600).map(|r| (r.rest, r.play)),
            Some((Duration::from_secs(60), Duration::from_secs(600)))
        );
        assert_eq!(LongRow::playing(0), None);
        assert_eq!(
            (SCENARIO.decks, SCENARIO.stems, SCENARIO.keylock),
            (4, StemMode::Realtime, KeylockQuality::Light)
        );
    }

    #[test]
    fn a_span_ends_every_thirty_seconds_with_its_own_windows() {
        let mut spans = Spans::new(SPAN, 2.0);
        assert_eq!(spans.due(31.9, 5), None);
        assert_eq!(
            spans.due(32.0, 5),
            Some(SpanEnd {
                from_s: 2.0,
                to_s: 32.0,
                windows: 0..5,
            }),
            "the settle's windows count in the first span"
        );
        assert_eq!(spans.due(50.0, 9), None);
        assert_eq!(
            spans.due(62.1, 11),
            Some(SpanEnd {
                from_s: 32.0,
                to_s: 62.1,
                windows: 5..11,
            })
        );
        let empty = spans.due(92.2, 11).expect("due");
        assert!(empty.windows.is_empty(), "no window in that span");
    }

    #[test]
    fn a_span_line_has_the_model_cycle_buffer_audio_thermal_and_footprint() {
        let windows = [w(0.50, 0.47), w(0.70, 0.65), w(0.60, 0.48)];
        let line = span_line(&SpanFigures {
            from_s: 32.0,
            to_s: 62.0,
            windows: &windows,
            least_buffer_s: Some(4.25),
            audio: Some(SoFar {
                dropouts: 1,
                avg_load_pct: 31.4,
                p99_load_pct: 52.0,
                max_load_pct: 88.6,
            }),
            thermal: Some(2),
            footprint_mib: Some(1234),
        });
        assert_eq!(
            line,
            "long row 32-62 s: 3 windows, model mean 0.533 s, max 0.650 s, cycle mean 0.600 s, max 0.700 s, min stem buffer 4.25 s, 1 drops, avg load 31 %, p99 load 52 %, max load 89 %, thermal serious, footprint 1234 MiB"
        );
    }

    #[test]
    fn a_span_with_nothing_measured_says_so() {
        let line = span_line(&SpanFigures {
            from_s: 0.0,
            to_s: 30.0,
            windows: &[],
            least_buffer_s: None,
            audio: None,
            thermal: None,
            footprint_mib: None,
        });
        assert_eq!(
            line,
            "long row 0-30 s: 0 windows, model none, cycle none, min stem buffer none, no callbacks counted, thermal not told, footprint not told"
        );
    }

    fn bench() -> StemBench {
        StemBench {
            backend: BenchBackend::Gpu,
            model: StemModel::Short,
            window_s: 0.5,
            hop_s: 2.9,
            gpu_valid_db: Some(40.0),
            cpu_window_s: None,
        }
    }

    /// A lab that says what it was asked.
    struct Fake {
        bench: Option<Skipped>,
        did: RefCell<Vec<String>>,
    }

    impl Lab for Fake {
        fn bench(&mut self) -> Result<BenchOutcome, Abort> {
            self.did.borrow_mut().push("bench".to_owned());
            Ok(match self.bench.clone() {
                Some(why) => BenchOutcome::Skipped(why),
                None => BenchOutcome::Done {
                    bench: bench(),
                    backend: Backend::CoreMl,
                    report: BenchReport {
                        best: Err(Skipped::NoModel),
                        fast: Ok(bench()),
                    },
                },
            })
        }
        fn run(
            &mut self,
            s: Scenario,
            _: &mut dyn FnMut(f32, Option<SoFar>),
        ) -> Result<Measured, Abort> {
            self.did.borrow_mut().push(format!("run {}", s.decks));
            Err(Abort::Busy)
        }
        fn rest(&mut self, time: Duration) -> Result<(), Abort> {
            self.did
                .borrow_mut()
                .push(format!("rest {}", time.as_secs()));
            Ok(())
        }
        fn run_long(
            &mut self,
            s: Scenario,
            count: Duration,
            progress: &mut dyn FnMut(f32, Option<SoFar>),
        ) -> Result<Measured, Abort> {
            self.did
                .borrow_mut()
                .push(format!("long {} decks {} s", s.decks, count.as_secs()));
            progress(1.0, None);
            Ok(Measured {
                decks: s.decks,
                stems: s.stems,
                headroom_p99_pct: 60.0,
                worst_ms: 2.0,
                period_ms: 10.0,
                window_s: Some(0.6),
                min_stem_buffer_s: Some(4.0),
                first_stems_s: Some(1.4),
                hop_s: 2.9,
                ..Measured::default()
            })
        }
    }

    #[test]
    fn the_long_row_benches_rests_and_plays_its_one_scenario_only() {
        let mut lab = Fake {
            bench: None,
            did: RefCell::new(Vec::new()),
        };
        let mut said = Vec::new();
        let row = LongRow::playing(120).expect("a row");
        let result = execute_long(&mut lab, row, true, Env::default(), &mut |u| said.push(u))
            .expect("it ran")
            .expect("a result");
        assert_eq!(
            lab.did.into_inner(),
            ["bench", "rest 60", "long 4 decks 121 s"],
            "nothing of the grid runs"
        );
        assert_eq!(result.scenario(), SCENARIO);
        assert!(result.passed);
        assert!(matches!(said[0], Update::BenchStarted));
        assert!(matches!(said[1], Update::BenchDone(_)));
        assert_eq!(said[2], Update::Started(SCENARIO));
        assert!(matches!(said.last(), Some(Update::Done { fail: None, .. })));
    }

    #[test]
    fn without_live_stems_the_long_row_does_not_play() {
        let mut lab = Fake {
            bench: Some(Skipped::NoModel),
            did: RefCell::new(Vec::new()),
        };
        let row = LongRow::default();
        let none = execute_long(&mut lab, row, true, Env::default(), &mut |_| {});
        assert_eq!(none, Ok(None));
        assert_eq!(lab.did.into_inner(), ["bench"], "no rest, no row");
        let mut off = Fake {
            bench: None,
            did: RefCell::new(Vec::new()),
        };
        assert_eq!(
            execute_long(&mut off, row, false, Env::default(), &mut |_| {}),
            Ok(None)
        );
        assert!(off.did.into_inner().is_empty(), "stems off: nothing runs");
    }
}

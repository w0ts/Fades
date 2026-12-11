//! The performance test as a grid of scenarios: (2 or 4 decks) x (no
//! stems, stem files, live stems) x (fast or fine keylock). Each scenario
//! runs as one thing: the decks playing with pitch shift, sync, EQ, filter
//! and effects, and where relevant the stem layers or the live separation of
//! one track a deck, for the number of decks playing. The stem bench runs
//! first: one backend (the graphics processor whenever it validated), one
//! track, both models (Best, then Fast) one after the other.
//!
//! - [`execute`] is the schedule, written against [`Lab`] so it is tested
//!   with made-up measurements: it runs the scenarios `plan_next` asks for,
//!   repeats a failure once (`verdict`), and says what it does as [`Update`]s.
//! - [`lab`] is the real [`Lab`] on the audio engine; [`live`] drives the live
//!   separation of the realtime scenarios; [`bench`] is the stem bench;
//!   [`measure`] and [`timing`] are pure.

pub(crate) mod bench;
mod buffer;
pub(crate) mod lab;
mod live;
pub(crate) mod long;
pub(crate) mod measure;
pub(crate) mod timing;

use fades_capability::grid::status;
use fades_capability::model::{load_pct, max_load_pct};
use fades_capability::{
    Backend, Env, Fail, Measured, Scenario, ScenarioResult, Skipped, StemBench, StemMode, Verdict,
    cost_order, plan_next, scenario_passes, verdict,
};

use super::Abort;
use bench::BenchReport;
pub use measure::SoFar;

/// What the runner says while it works: the page's rows follow it.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    BenchStarted,
    /// Both models' benches (a number, or why there is none), and which one
    /// is in use.
    BenchDone(BenchReport),
    /// The bench could not run: no live stems on this device.
    BenchSkipped(Skipped),
    Started(Scenario),
    /// How far the running scenario is, 0 to 1, and its counted numbers so
    /// far (none while it settles).
    Progress(Scenario, f32, Option<SoFar>),
    /// The first run failed: it runs once more.
    Retrying(Scenario),
    /// The scenario has its result; `fail` is the first rule it broke.
    Done {
        result: ScenarioResult,
        fail: Option<Fail>,
    },
    /// Not run: `Some(passes)` when the others settle it, `None` when it
    /// could not run on this device (no model).
    Skipped(Scenario, Option<bool>),
}

/// What the bench came to.
#[derive(Debug, Clone, PartialEq)]
pub enum BenchOutcome {
    /// `bench` and `backend` are the model in use's; `report` has both.
    Done {
        bench: StemBench,
        backend: Backend,
        report: BenchReport,
    },
    Skipped(Skipped),
}

/// What the schedule asks of the audio engine.
pub trait Lab {
    /// The stem bench (the live scenarios then separate with its model).
    fn bench(&mut self) -> Result<BenchOutcome, Abort>;
    /// Plays one scenario and measures it; `progress` is told 0 to 1 and the
    /// numbers counted so far.
    fn run(
        &mut self,
        s: Scenario,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort>;
    /// The last run's keylock preparer: its start times and leads.
    fn prepare_note(&self) -> String {
        String::new()
    }
    /// What streaming did in the last run, for its log line: the counters
    /// now, unless the lab kept them while the run played.
    fn streaming_note(&self) -> String {
        crate::streaming::log_text(&fades_engine::streamed::counters())
    }
    /// Waits `time` with nothing playing and nothing separated (the long
    /// row's rest), watching as a run does.
    fn rest(&mut self, _time: std::time::Duration) -> Result<(), Abort> {
        Ok(())
    }
    /// Plays `s` as [`Lab::run`] does, counted for `count` (the long row).
    fn run_long(
        &mut self,
        s: Scenario,
        _count: std::time::Duration,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort> {
        self.run(s, progress)
    }
}

/// What a whole schedule gave.
#[derive(Debug, Clone, PartialEq)]
pub struct Executed {
    pub bench: Option<(StemBench, Backend)>,
    /// Every model that was measured (the one in use too).
    pub benches: Vec<StemBench>,
    pub results: Vec<ScenarioResult>,
}

/// The scenarios a run considers, the dearest first: all the stem modes with
/// stems, only the plain ones without; no live ones when the bench could not
/// run.
pub fn order(with_stems: bool, live_possible: bool) -> Vec<Scenario> {
    cost_order()
        .into_iter()
        .filter(|s| match s.stems {
            StemMode::None => true,
            StemMode::Offline => with_stems,
            StemMode::Realtime => with_stems && live_possible,
        })
        .collect()
}

/// The result of `s` from its measurement; `retried` when the first run
/// failed.
fn result_of(s: Scenario, m: &Measured, passed: bool, retried: bool) -> ScenarioResult {
    ScenarioResult {
        decks: s.decks,
        stems: s.stems,
        keylock: s.keylock,
        passed,
        headroom_pct: m.headroom_p99_pct,
        avg_load_pct: Some(m.avg_load_pct),
        max_load_pct: Some(max_load_pct(m.worst_ms, m.period_ms)),
        dropouts: m.dropouts,
        worst_ms: m.worst_ms,
        window_s: m.window_s,
        min_stem_buffer_s: m.min_stem_buffer_s,
        first_stems_s: m.first_stems_s,
        footprint_mib: m.footprint_peak_mib,
        retried,
    }
}

/// The log line of one run: what was measured and which rule it broke, so a
/// failed row can be read back (a starved row shows its buffer here).
fn note_run(s: Scenario, m: &Measured, judged: &Result<(), Fail>, prepare: &str, streaming: &str) {
    log::info!(
        "performance test: {} decks, {:?} stems, {:?} keylock: {} drops, avg load {:.0} %, p99 load {:.0} %, worst {:.1} ms, window {:?} s, min stem buffer {:?} s, first stems after {:?} s, footprint peak {:?} MiB, {}; {}; {prepare}",
        s.decks,
        s.stems,
        s.keylock,
        m.dropouts,
        m.avg_load_pct,
        load_pct(m.headroom_p99_pct),
        m.worst_ms,
        m.window_s,
        m.min_stem_buffer_s,
        m.first_stems_s,
        m.footprint_peak_mib,
        judged
            .as_ref()
            .map_or_else(|f| format!("{f:?}"), |()| "pass".to_owned()),
        streaming,
    );
}

/// One scenario: run, and once more when it failed. A pass at either run
/// passes; the second run's numbers are the ones kept.
fn settle_one(
    lab: &mut dyn Lab,
    s: Scenario,
    env: Env,
    sink: &mut dyn FnMut(Update),
) -> Result<(ScenarioResult, Option<Fail>), Abort> {
    let mut progress = |f: f32, n: Option<SoFar>| sink(Update::Progress(s, f, n));
    let first_m = lab.run(s, &mut progress)?;
    let first = scenario_passes(&first_m, &env);
    note_run(
        s,
        &first_m,
        &first,
        &lab.prepare_note(),
        &lab.streaming_note(),
    );
    if verdict(&first, None) == Verdict::Pass {
        return Ok((result_of(s, &first_m, true, false), None));
    }
    sink(Update::Retrying(s));
    let mut progress = |f: f32, n: Option<SoFar>| sink(Update::Progress(s, f, n));
    let second_m = lab.run(s, &mut progress)?;
    let second = scenario_passes(&second_m, &env);
    note_run(
        s,
        &second_m,
        &second,
        &lab.prepare_note(),
        &lab.streaming_note(),
    );
    let passed = verdict(&first, Some(&second)) == Verdict::Pass;
    Ok((
        result_of(s, &second_m, passed, true),
        second.err().or(first.err()).filter(|_| !passed),
    ))
}

/// Runs the whole test: the bench (with stems), then the scenarios
/// `plan_next` chooses, one at a time, until each is known; then says the
/// ones that were not run. `Err` is an abort (a deck started, Cancel, ...).
pub fn execute(
    lab: &mut dyn Lab,
    with_stems: bool,
    env: Env,
    sink: &mut dyn FnMut(Update),
) -> Result<Executed, Abort> {
    let mut bench = None;
    let mut benches = Vec::new();
    if with_stems {
        sink(Update::BenchStarted);
        match lab.bench()? {
            BenchOutcome::Done {
                bench: b,
                backend,
                report,
            } => {
                benches = report.measured();
                sink(Update::BenchDone(report));
                bench = Some((b, backend));
            }
            BenchOutcome::Skipped(why) => sink(Update::BenchSkipped(why)),
        }
    }
    let planned = order(with_stems, bench.is_some());
    let mut results: Vec<ScenarioResult> = Vec::new();
    while let Some(s) = plan_next(&results, &planned) {
        sink(Update::Started(s));
        let (result, fail) = settle_one(lab, s, env, sink)?;
        results.push(result);
        sink(Update::Done { result, fail });
    }
    for s in cost_order() {
        if results.iter().all(|r| r.scenario() != s) {
            let known = planned.contains(&s).then(|| status(&results, s)).flatten();
            sink(Update::Skipped(s, known));
        }
    }
    Ok(Executed {
        bench,
        benches,
        results,
    })
}

#[cfg(test)]
mod row_memory;
#[cfg(test)]
mod tests;

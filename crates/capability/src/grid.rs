//! The performance test's scenario grid: what one scenario is, when it
//! passes, which scenario to run next, and what the stem bench picks. Pure:
//! the runner measures, these rules decide.
//!
//! A scenario is decks (2 or 4) x stem mode x keylock. "Passes" is a
//! down-set under the cost order (fewer decks < more; none < offline <
//! realtime; Fast < Fine): what passes, everything cheaper passes too, and
//! what fails, everything dearer fails too. The planner uses that to skip.

use crate::model::{BenchBackend, ScenarioResult, StemMode};
use crate::score::{
    Env, KeylockQuality, MIN_HEADROOM_PCT, MIN_STEM_BUFFER_S, RESERVE_MIB, STEMS_SHARE, StemModel,
};

/// The deck counts the grid tests. One deck is not tested: a device is
/// assumed to run one (see `derive`); a saved result for one deck still
/// reads.
pub const DECK_TIERS: [u8; 2] = [2, 4];

/// One cell of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scenario {
    pub decks: u8,
    pub stems: StemMode,
    /// `Light` is the engine the interface calls Fast.
    pub keylock: KeylockQuality,
}

impl Scenario {
    /// Whether this scenario costs no more than `other` in every part: what
    /// passes at `other` then passes here.
    pub fn at_most(self, other: Self) -> bool {
        self.decks <= other.decks && self.stems <= other.stems && self.keylock <= other.keylock
    }
}

impl ScenarioResult {
    /// The scenario this result is for.
    pub fn scenario(&self) -> Scenario {
        Scenario {
            decks: self.decks,
            stems: self.stems,
            keylock: self.keylock,
        }
    }
}

/// The scenarios the planner considers (3 stem modes x 2 deck counts x 2
/// keylocks: 12) in the page's order: live stems, then stem files, then no
/// stems; inside each 4 decks Fine, 4 Fast, 2 Fine, 2 Fast. It is also the
/// order the planner runs them.
pub fn cost_order() -> Vec<Scenario> {
    let mut all = Vec::new();
    for stems in [StemMode::Realtime, StemMode::Offline, StemMode::None] {
        for decks in DECK_TIERS.into_iter().rev() {
            for keylock in [KeylockQuality::Fine, KeylockQuality::Light] {
                all.push(Scenario {
                    decks,
                    stems,
                    keylock,
                });
            }
        }
    }
    all
}

/// What the runner measured in one scenario run.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measured {
    pub decks: u8,
    pub stems: StemMode,
    /// Callbacks over their period, plus the stream's own errors.
    pub dropouts: u32,
    /// Stalls of the stream or of the stem worker.
    pub stalls: u32,
    /// The headroom at the 99th slowest callback, in percent.
    pub headroom_p99_pct: f32,
    /// The mean load of the callbacks, in percent of their time.
    pub avg_load_pct: f32,
    pub worst_ms: f32,
    pub period_ms: f32,
    /// The app's highest footprint during the run (MiB); `None`: not told.
    pub footprint_peak_mib: Option<u32>,
    /// What the platform lets the app use (MiB); `None`: not told.
    pub memory_ceiling_mib: Option<u32>,
    /// Seconds one window of one deck took (realtime).
    pub window_s: Option<f32>,
    /// The seconds one window of the model has (its hop).
    pub hop_s: f32,
    /// The least seconds of ready stems any deck had ahead of its playhead
    /// once the stems had started (realtime); `None`: not measured.
    pub min_stem_buffer_s: Option<f32>,
    /// How long the slowest deck waited from play to its first stems
    /// (realtime): for information, not judged; `None`: not measured.
    pub first_stems_s: Option<f32>,
}

/// Why a scenario failed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fail {
    Dropouts(u32),
    Stalls(u32),
    Headroom(f32),
    /// The slowest callback took longer than its period.
    WorstCallback {
        worst_ms: f32,
        period_ms: f32,
    },
    Memory {
        footprint_mib: u32,
        ceiling_mib: u32,
    },
    /// A realtime run without a stem buffer measured.
    NoBuffer,
    /// The stems came closer to the playhead than [`MIN_STEM_BUFFER_S`]
    /// (the least buffer, in seconds).
    StemsStarved(f32),
}

/// Whether a measured scenario passes: no dropouts and no stalls; the 99th
/// slowest callback leaves [`MIN_HEADROOM_PCT`]; the slowest callback is
/// inside its period; on a memory-limited platform the footprint plus
/// [`RESERVE_MIB`] is under the ceiling; and for realtime stems the least
/// buffer of ready stems ahead of any playhead was measured and stayed at
/// [`MIN_STEM_BUFFER_S`] or more. The first failing rule is returned.
pub fn scenario_passes(m: &Measured, env: &Env) -> Result<(), Fail> {
    if m.dropouts > 0 {
        return Err(Fail::Dropouts(m.dropouts));
    }
    if m.stalls > 0 {
        return Err(Fail::Stalls(m.stalls));
    }
    if m.headroom_p99_pct < MIN_HEADROOM_PCT {
        return Err(Fail::Headroom(m.headroom_p99_pct));
    }
    if m.worst_ms >= m.period_ms {
        return Err(Fail::WorstCallback {
            worst_ms: m.worst_ms,
            period_ms: m.period_ms,
        });
    }
    memory_holds(m, *env)?;
    if m.stems == StemMode::Realtime {
        realtime_holds(m)?;
    }
    Ok(())
}

fn memory_holds(m: &Measured, env: Env) -> Result<(), Fail> {
    if !env.limited_memory {
        return Ok(());
    }
    match (m.footprint_peak_mib, m.memory_ceiling_mib) {
        (Some(peak), Some(ceiling)) if peak.saturating_add(RESERVE_MIB) >= ceiling => {
            Err(Fail::Memory {
                footprint_mib: peak,
                ceiling_mib: ceiling,
            })
        }
        _ => Ok(()),
    }
}

fn realtime_holds(m: &Measured) -> Result<(), Fail> {
    match m.min_stem_buffer_s {
        None => Err(Fail::NoBuffer),
        Some(b) if b < MIN_STEM_BUFFER_S => Err(Fail::StemsStarved(b)),
        Some(_) => Ok(()),
    }
}

/// What the runner does after a scenario run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    /// The first run failed and there is no second yet: run it again.
    Retry,
    /// Failed twice: it counts.
    Fail,
}

/// The verdict from the first run and, once it was made, the second. A pass
/// at either run passes (a stray dropout is not a verdict); only a second
/// failure counts.
pub fn verdict(first: &Result<(), Fail>, second: Option<&Result<(), Fail>>) -> Verdict {
    match (first, second) {
        (Ok(()), _) | (Err(_), Some(Ok(()))) => Verdict::Pass,
        (Err(_), None) => Verdict::Retry,
        (Err(_), Some(Err(_))) => Verdict::Fail,
    }
}

/// What the results so far say about `s`: its own result when it was run
/// (the last one); else `Some(true)` when a dearer scenario passed, else
/// `Some(false)` when a cheaper one failed; else `None`: not known.
pub fn status(results: &[ScenarioResult], s: Scenario) -> Option<bool> {
    if let Some(own) = results.iter().rev().find(|r| r.scenario() == s) {
        Some(own.passed)
    } else if results.iter().any(|r| r.passed && s.at_most(r.scenario())) {
        Some(true)
    } else if results.iter().any(|r| !r.passed && r.scenario().at_most(s)) {
        Some(false)
    } else {
        None
    }
}

/// The next scenario to run, from the results so far and the scenarios to
/// consider (`order`: [`cost_order`], the order the page lists them and the
/// runner runs them); `None` when every one is known. It is the first one in
/// that order whose outcome the results do not settle yet (a pass settles all
/// the cheaper ones, a failure all the dearer ones). Once a Fast pass has a
/// Fine failure ([`fine_ruled_out`]) only Fast scenarios are planned.
pub fn plan_next(results: &[ScenarioResult], order: &[Scenario]) -> Option<Scenario> {
    let fine_out = fine_ruled_out(results, order);
    order
        .iter()
        .copied()
        .find(|s| status(results, *s).is_none() && !(fine_out && s.keylock == KeylockQuality::Fine))
}

/// Whether Fine is already out for good: some scenario passes on Fast and
/// fails on Fine, so the choice is Fast and more Fine runs would only fill in
/// what the person could set by hand (those stay unknown, which counts as not
/// passed).
pub fn fine_ruled_out(results: &[ScenarioResult], order: &[Scenario]) -> bool {
    order.iter().any(|s| {
        let fine = Scenario {
            keylock: KeylockQuality::Fine,
            ..*s
        };
        s.keylock == KeylockQuality::Light
            && status(results, *s) == Some(true)
            && status(results, fine) == Some(false)
    })
}

/// Where the stems run: the graphics processor whenever it validated (its
/// match against the reference, in dB, at or above `bar`), even when it is not
/// faster; else the processor. `bar` is `fades_separate`'s `MIN_MATCH_DB`.
pub fn choose_backend(gpu: Option<f32>, bar: f32) -> BenchBackend {
    match gpu {
        Some(db) if db >= bar => BenchBackend::Gpu,
        _ => BenchBackend::Cpu,
    }
}

/// The model to bench second: the Long model is benched first; the Short one
/// only when Long's window is over [`STEMS_SHARE`] of its `hop_s`. Returns the
/// model to use from the Long model's window.
pub fn choose_model(long_window_s: f32, hop_s: f32) -> StemModel {
    if long_window_s > STEMS_SHARE * hop_s {
        StemModel::Short
    } else {
        StemModel::Long
    }
}

#[cfg(test)]
pub(crate) mod tests;

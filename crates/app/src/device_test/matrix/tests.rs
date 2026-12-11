//! The schedule against a made-up lab: which scenarios run, in what order,
//! when one runs again, and what is said.

use std::cell::RefCell;

use fades_capability::{
    Backend, BenchBackend, KeylockQuality, Measured, Scenario, Skipped, StemBench, StemMode,
    StemModel,
};

use super::*;

fn s(decks: u8, stems: StemMode, keylock: KeylockQuality) -> Scenario {
    Scenario {
        decks,
        stems,
        keylock,
    }
}

const FINE: KeylockQuality = KeylockQuality::Fine;
const FAST: KeylockQuality = KeylockQuality::Light;

fn good(s: Scenario) -> Measured {
    Measured {
        decks: s.decks,
        stems: s.stems,
        headroom_p99_pct: 60.0,
        worst_ms: 2.0,
        period_ms: 10.0,
        window_s: (s.stems == StemMode::Realtime).then_some(1.0),
        min_stem_buffer_s: (s.stems == StemMode::Realtime).then_some(4.0),
        first_stems_s: (s.stems == StemMode::Realtime).then_some(1.4),
        hop_s: 7.8,
        ..Measured::default()
    }
}

fn dropping(s: Scenario) -> Measured {
    Measured {
        dropouts: 3,
        ..good(s)
    }
}

fn bench() -> StemBench {
    StemBench {
        backend: BenchBackend::Gpu,
        model: StemModel::Long,
        window_s: 1.0,
        hop_s: 7.8,
        gpu_valid_db: Some(40.0),
        cpu_window_s: None,
    }
}

/// A lab whose scenario `plays(s, attempt)` decides what is measured.
struct Script {
    bench: BenchOutcome,
    plays: Box<dyn Fn(Scenario, usize) -> Result<Measured, Abort>>,
    ran: RefCell<Vec<Scenario>>,
}

impl Script {
    fn new(plays: impl Fn(Scenario, usize) -> Result<Measured, Abort> + 'static) -> Self {
        Self {
            bench: BenchOutcome::Done {
                bench: bench(),
                backend: Backend::CoreMl,
                report: BenchReport {
                    best: Ok(bench()),
                    fast: Ok(StemBench {
                        model: StemModel::Short,
                        hop_s: 3.9,
                        ..bench()
                    }),
                },
            },
            plays: Box::new(plays),
            ran: RefCell::new(Vec::new()),
        }
    }

    fn runs_of(&self, s: Scenario) -> usize {
        self.ran.borrow().iter().filter(|r| **r == s).count()
    }
}

impl Lab for Script {
    fn bench(&mut self) -> Result<BenchOutcome, Abort> {
        Ok(self.bench.clone())
    }

    fn run(
        &mut self,
        s: Scenario,
        progress: &mut dyn FnMut(f32, Option<SoFar>),
    ) -> Result<Measured, Abort> {
        let attempt = self.runs_of(s);
        self.ran.borrow_mut().push(s);
        progress(0.5, None);
        (self.plays)(s, attempt)
    }
}

fn go(lab: &mut Script, with_stems: bool) -> (Result<Executed, Abort>, Vec<Update>) {
    let mut said = Vec::new();
    let env = Env {
        limited_memory: false,
    };
    let result = execute(lab, with_stems, env, &mut |u| said.push(u));
    (result, said)
}

#[test]
fn the_considered_scenarios_are_all_twelve_with_stems_and_four_plain_ones_without() {
    assert_eq!(order(true, true).len(), 12);
    assert_eq!(order(true, false).len(), 8, "no live ones without a bench");
    let plain = order(false, true);
    assert_eq!(plain.len(), 4);
    assert!(plain.iter().all(|s| s.stems == StemMode::None));
    assert_eq!(
        order(true, true)[0],
        s(4, StemMode::Realtime, FINE),
        "the dearest first"
    );
}

#[test]
fn a_device_that_passes_the_dearest_runs_one_scenario_and_the_rest_are_settled_by_it() {
    let mut lab = Script::new(|s, _| Ok(good(s)));
    let (result, said) = go(&mut lab, true);
    let done = result.unwrap();
    assert_eq!(lab.ran.borrow().len(), 1);
    assert_eq!(done.results.len(), 1);
    assert_eq!(done.benches.len(), 2, "both models are kept");
    assert!(done.results[0].passed && !done.results[0].retried);
    assert_eq!(
        done.bench.as_ref().map(|b| b.1.clone()),
        Some(Backend::CoreMl)
    );
    let skipped: Vec<_> = said
        .iter()
        .filter_map(|u| match u {
            Update::Skipped(s, known) => Some((*s, *known)),
            _ => None,
        })
        .collect();
    assert_eq!(skipped.len(), 11, "the other eleven of the twelve");
    assert!(skipped.iter().all(|(_, known)| *known == Some(true)));
    assert_eq!(said.first(), Some(&Update::BenchStarted));
    assert!(
        matches!(&said[1], Update::BenchDone(r) if r.chosen() == Some(StemModel::Long)),
        "the page hears both"
    );
}

#[test]
fn the_search_walks_down_the_failing_frontier_one_stem_mode_at_a_time() {
    // Live stems hold on no tested deck count; the rest holds everywhere.
    let mut lab = Script::new(|s, _| {
        if s.stems == StemMode::Realtime {
            Ok(dropping(s))
        } else {
            Ok(good(s))
        }
    });
    let (result, _) = go(&mut lab, true);
    let done = result.unwrap();
    let passing = |s: Scenario| {
        done.results
            .iter()
            .find(|r| r.scenario() == s)
            .map(|r| r.passed)
    };
    assert_eq!(passing(s(4, StemMode::Realtime, FINE)), Some(false));
    assert_eq!(passing(s(2, StemMode::Realtime, FAST)), Some(false));
    assert_eq!(
        passing(s(1, StemMode::Realtime, FAST)),
        None,
        "one deck is never run"
    );
    // Offline and plain stems pass at the top, which settles the others.
    assert_eq!(passing(s(4, StemMode::Offline, FINE)), Some(true));
    assert_eq!(
        passing(s(4, StemMode::None, FINE)),
        None,
        "settled, not run"
    );
    assert_eq!(
        fades_capability::grid::status(&done.results, s(4, StemMode::None, FINE)),
        Some(true)
    );
    assert_eq!(lab.runs_of(s(2, StemMode::Offline, FAST)), 0);
}

#[test]
fn a_failure_is_run_once_more_and_a_pass_at_the_second_counts() {
    let top = s(4, StemMode::Realtime, FINE);
    let mut lab = Script::new(move |s, attempt| {
        if s == top && attempt == 0 {
            Ok(dropping(s))
        } else {
            Ok(good(s))
        }
    });
    let (result, said) = go(&mut lab, true);
    assert_eq!(lab.runs_of(top), 2);
    let r = result.unwrap().results[0];
    assert!(r.passed && r.retried, "{r:?}");
    assert_eq!(r.dropouts, 0, "the second run's numbers are kept");
    assert!(said.contains(&Update::Retrying(top)));
}

#[test]
fn a_second_failure_counts_with_the_rule_it_broke() {
    let top = s(4, StemMode::Realtime, FINE);
    let mut lab = Script::new(move |s, _| {
        if s == top {
            Ok(dropping(s))
        } else {
            Ok(good(s))
        }
    });
    let (result, said) = go(&mut lab, true);
    assert_eq!(lab.runs_of(top), 2, "never a third");
    let first = result.unwrap().results[0];
    assert!(!first.passed && first.retried);
    let fail = said.iter().find_map(|u| match u {
        Update::Done { result, fail } if result.scenario() == top => Some(*fail),
        _ => None,
    });
    assert_eq!(fail, Some(Some(Fail::Dropouts(3))));
}

#[test]
fn a_pass_the_first_time_is_not_run_again_and_says_started_then_done() {
    let mut lab = Script::new(|s, _| Ok(good(s)));
    let (_, said) = go(&mut lab, false);
    let kinds: Vec<_> = said
        .iter()
        .map(|u| match u {
            Update::Started(_) => "started",
            Update::Progress(..) => "progress",
            Update::Done { .. } => "done",
            Update::Skipped(..) => "skipped",
            _ => "other",
        })
        .collect();
    assert_eq!(&kinds[..3], ["started", "progress", "done"]);
    assert!(!said.iter().any(|u| matches!(u, Update::BenchStarted)));
}

#[test]
fn without_stems_only_the_plain_scenarios_run_and_the_others_have_no_say() {
    let mut lab = Script::new(|s, _| Ok(good(s)));
    let (result, said) = go(&mut lab, false);
    assert!(result.unwrap().bench.is_none());
    assert!(lab.ran.borrow().iter().all(|r| r.stems == StemMode::None));
    let unknown = said
        .iter()
        .filter(|u| matches!(u, Update::Skipped(s, None) if s.stems != StemMode::None))
        .count();
    assert_eq!(unknown, 8);
}

#[test]
fn with_no_bench_the_live_scenarios_are_skipped_but_the_stem_files_run() {
    let mut lab = Script::new(|s, _| Ok(good(s)));
    lab.bench = BenchOutcome::Skipped(Skipped::NoModel);
    let (result, said) = go(&mut lab, true);
    let done = result.unwrap();
    assert!(done.bench.is_none());
    assert!(said.contains(&Update::BenchSkipped(Skipped::NoModel)));
    assert!(
        lab.ran
            .borrow()
            .iter()
            .all(|r| r.stems != StemMode::Realtime)
    );
    assert!(done.results.iter().any(|r| r.stems == StemMode::Offline));
    let live_unknown = said
        .iter()
        .filter(|u| matches!(u, Update::Skipped(s, None) if s.stems == StemMode::Realtime))
        .count();
    assert_eq!(live_unknown, 4, "they could not run: no verdict either way");
}

#[test]
fn an_abort_ends_the_whole_schedule_with_what_stopped_it() {
    let mut lab = Script::new(|s, _| {
        if s.stems == StemMode::Offline {
            Err(Abort::DeckStarted)
        } else {
            Ok(dropping(s))
        }
    });
    let (result, _) = go(&mut lab, true);
    assert_eq!(result.unwrap_err(), Abort::DeckStarted);
}

#[test]
fn stems_that_run_dry_fail_the_scenario_on_the_least_buffer() {
    let mut lab = Script::new(|s, _| {
        let mut m = good(s);
        if s.stems == StemMode::Realtime && s.decks == 4 {
            // The stems came within half a second of the playhead.
            m.min_stem_buffer_s = Some(0.5);
        }
        Ok(m)
    });
    let (result, said) = go(&mut lab, true);
    let done = result.unwrap();
    let top = s(4, StemMode::Realtime, FINE);
    let kept = done.results.iter().find(|r| r.scenario() == top).unwrap();
    assert!(!kept.passed);
    assert_eq!(kept.min_stem_buffer_s, Some(0.5));
    assert_eq!(
        kept.first_stems_s,
        Some(1.4),
        "the wait is kept, not judged"
    );
    assert!(kept.avg_load_pct.is_some());
    assert!(said.iter().any(|u| matches!(
        u,
        Update::Done {
            fail: Some(Fail::StemsStarved(_)),
            ..
        }
    )));
    // Two decks hold: their stems stay ahead.
    assert!(
        done.results
            .iter()
            .any(|r| r.stems == StemMode::Realtime && r.decks == 2 && r.passed)
    );
}

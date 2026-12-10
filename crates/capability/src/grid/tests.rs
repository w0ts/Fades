use super::*;

pub(crate) fn measured(decks: u8, stems: StemMode) -> Measured {
    Measured {
        decks,
        stems,
        headroom_p99_pct: 60.0,
        worst_ms: 3.0,
        period_ms: 5.0,
        hop_s: 2.925,
        window_s: (stems == StemMode::Realtime).then_some(0.5),
        min_stem_buffer_s: (stems == StemMode::Realtime).then_some(5.0),
        ..Measured::default()
    }
}

const LIMITED: Env = Env {
    limited_memory: true,
};

/// The result a runner would record for `s`, from `passed`.
pub(crate) fn recorded(s: Scenario, passed: bool, window_s: Option<f32>) -> ScenarioResult {
    ScenarioResult {
        decks: s.decks,
        stems: s.stems,
        keylock: s.keylock,
        passed,
        window_s,
        headroom_pct: 60.0,
        ..ScenarioResult::default()
    }
}

/// Runs the planner to the end against `oracle`; the results and the runs.
pub(crate) fn run_plan(
    oracle: &dyn Fn(Scenario) -> ScenarioResult,
) -> (Vec<ScenarioResult>, usize) {
    let order = cost_order();
    let mut results = Vec::new();
    while let Some(next) = plan_next(&results, &order) {
        assert!(results.len() < 13, "the planner must end");
        results.push(oracle(next));
    }
    (results.clone(), results.len())
}

#[test]
fn a_clean_run_passes_and_each_rule_fails_it_in_turn() {
    let env = Env::default();
    let ok = measured(4, StemMode::Realtime);
    assert_eq!(scenario_passes(&ok, &env), Ok(()));
    let m = |f: &dyn Fn(&mut Measured)| {
        let mut x = ok;
        f(&mut x);
        scenario_passes(&x, &env)
    };
    assert_eq!(m(&|x| x.dropouts = 1), Err(Fail::Dropouts(1)));
    assert_eq!(m(&|x| x.stalls = 2), Err(Fail::Stalls(2)));
    assert_eq!(m(&|x| x.headroom_p99_pct = 29.9), Err(Fail::Headroom(29.9)));
    assert_eq!(m(&|x| x.headroom_p99_pct = 30.0), Ok(()), "30 is enough");
    assert!(matches!(
        m(&|x| x.worst_ms = 5.0),
        Err(Fail::WorstCallback { .. })
    ));
    assert_eq!(m(&|x| x.min_stem_buffer_s = None), Err(Fail::NoBuffer));
}

#[test]
fn the_least_stem_buffer_must_stay_at_the_minimum_or_more() {
    let env = Env::default();
    let at = |buffer: Option<f32>| {
        let mut m = measured(4, StemMode::Realtime);
        m.min_stem_buffer_s = buffer;
        scenario_passes(&m, &env)
    };
    assert_eq!(at(Some(MIN_STEM_BUFFER_S)), Ok(()), "exactly the minimum");
    assert_eq!(at(Some(MIN_STEM_BUFFER_S + 0.01)), Ok(()));
    assert_eq!(at(Some(30.0)), Ok(()));
    assert_eq!(
        at(Some(MIN_STEM_BUFFER_S - 0.01)),
        Err(Fail::StemsStarved(MIN_STEM_BUFFER_S - 0.01))
    );
    assert_eq!(at(Some(0.0)), Err(Fail::StemsStarved(0.0)));
    assert_eq!(at(None), Err(Fail::NoBuffer));
    // Not realtime: the buffer is not looked at.
    let mut plain = measured(4, StemMode::Offline);
    plain.min_stem_buffer_s = Some(0.0);
    assert_eq!(scenario_passes(&plain, &env), Ok(()));
    // A slow window alone no longer fails a scenario.
    let mut slow = measured(4, StemMode::Realtime);
    slow.window_s = Some(9.0);
    assert_eq!(scenario_passes(&slow, &env), Ok(()));
}

#[test]
fn memory_counts_only_where_the_platform_is_limited() {
    let mut m = measured(2, StemMode::Offline);
    m.memory_ceiling_mib = Some(2_000);
    m.footprint_peak_mib = Some(1_499);
    assert_eq!(scenario_passes(&m, &LIMITED), Ok(()));
    m.footprint_peak_mib = Some(1_500);
    assert!(matches!(
        scenario_passes(&m, &LIMITED),
        Err(Fail::Memory {
            footprint_mib: 1_500,
            ceiling_mib: 2_000
        })
    ));
    assert_eq!(scenario_passes(&m, &Env::default()), Ok(()), "a computer");
    m.memory_ceiling_mib = None;
    assert_eq!(scenario_passes(&m, &LIMITED), Ok(()), "not told: no limit");
}

#[test]
fn only_a_second_failure_counts() {
    let bad: Result<(), Fail> = Err(Fail::Dropouts(1));
    let good: Result<(), Fail> = Ok(());
    assert_eq!(verdict(&good, None), Verdict::Pass);
    assert_eq!(verdict(&bad, None), Verdict::Retry);
    assert_eq!(verdict(&bad, Some(&good)), Verdict::Pass);
    assert_eq!(verdict(&bad, Some(&bad)), Verdict::Fail);
}

#[test]
fn the_backend_is_the_gpu_whenever_it_validates() {
    assert_eq!(choose_backend(Some(40.0), 40.0), BenchBackend::Gpu);
    assert_eq!(choose_backend(Some(71.0), 40.0), BenchBackend::Gpu);
    assert_eq!(choose_backend(Some(39.9), 40.0), BenchBackend::Cpu);
    assert_eq!(choose_backend(None, 40.0), BenchBackend::Cpu);
}

#[test]
fn the_short_model_is_benched_only_when_long_is_too_slow() {
    assert_eq!(choose_model(4.68, 5.85), StemModel::Long, "0.8 x hop is ok");
    assert_eq!(choose_model(4.69, 5.85), StemModel::Short);
    assert_eq!(choose_model(0.08, 5.85), StemModel::Long);
}

#[test]
fn the_cost_order_is_the_whole_grid_dearest_first() {
    let all = cost_order();
    assert_eq!(all.len(), 12);
    assert_eq!(
        all[0],
        Scenario {
            decks: 4,
            stems: StemMode::Realtime,
            keylock: KeylockQuality::Fine
        }
    );
    let a = Scenario {
        decks: 2,
        stems: StemMode::None,
        keylock: KeylockQuality::Light,
    };
    assert!(a.at_most(all[0]));
    assert!(!all[0].at_most(a));
}

/// Every down-set of the grid (the passing scenarios of a device that obeys
/// the cost order).
pub(crate) fn down_sets() -> Vec<Vec<bool>> {
    let all = cost_order();
    (0u32..1 << all.len())
        .map(|mask| {
            (0..all.len())
                .map(|i| mask >> i & 1 == 1)
                .collect::<Vec<_>>()
        })
        .filter(|pass| {
            all.iter().enumerate().all(|(i, a)| {
                !pass[i]
                    || all
                        .iter()
                        .enumerate()
                        .all(|(j, b)| !b.at_most(*a) || pass[j])
            })
        })
        .collect()
}

#[test]
fn the_planner_finds_every_down_set_and_skips_most_of_the_grid() {
    let all = cost_order();
    let mut worst = 0;
    let mut counts = std::collections::BTreeMap::new();
    for pass in down_sets() {
        let oracle = |s: Scenario| {
            let i = all.iter().position(|x| *x == s).unwrap();
            recorded(s, pass[i], None)
        };
        let (results, runs) = run_plan(&oracle);
        let fine_out = fine_ruled_out(&results, &all);
        for (i, s) in all.iter().enumerate() {
            match status(&results, *s) {
                Some(known) => assert_eq!(known, pass[i], "{s:?} of {pass:?}"),
                None => assert!(
                    fine_out && s.keylock == KeylockQuality::Fine,
                    "{s:?} left unknown of {pass:?}"
                ),
            }
        }
        worst = worst.max(runs);
        *counts.entry(runs).or_insert(0usize) += 1;
    }
    println!("runs -> number of devices: {counts:?}, worst {worst}");
    // The worst device (every cell unknown until run) runs all 12; typical
    // devices run about 6 or fewer.
    assert_eq!(worst, 12, "worst {worst}");
    let total: usize = counts.values().sum();
    let up_to_six: usize = counts.range(..=6).map(|(_, n)| n).sum();
    assert!(up_to_six * 2 >= total, "{counts:?}");
}

#[test]
fn a_device_that_passes_the_dearest_runs_once_and_one_that_fails_it_descends() {
    let (_, runs) = run_plan(&|s| recorded(s, true, None));
    assert_eq!(runs, 1, "4 / realtime / Fine passes: all pass");
    // Fails realtime from 4 decks on, everything else passes.
    let oracle = |s: Scenario| recorded(s, !(s.stems == StemMode::Realtime && s.decks == 4), None);
    let (results, runs) = run_plan(&oracle);
    assert_eq!(results[0].scenario(), cost_order()[0]);
    assert_eq!(results[1].keylock, KeylockQuality::Light, "Fast of 4 next");
    assert_eq!(results[1].decks, 4);
    // 4RT Fine, 4RT Fast, 2RT Fine, 2RT Fast; then Offline 4 Fine passes and
    // the rest is below it.
    assert!(runs <= 6, "{runs}");
    // 2 decks failing in realtime: one deck is never planned.
    let two = |s: Scenario| recorded(s, !(s.stems == StemMode::Realtime && s.decks >= 2), None);
    let (results, _) = run_plan(&two);
    assert!(results.iter().all(|r| r.decks >= 2));
}

#[test]
fn the_planner_runs_in_the_pages_order() {
    // Live stems, then stem files, then no stems; in each 4 Fine, 4 Fast,
    // 2 Fine, 2 Fast. Everything failing runs every cell in that order.
    let (results, runs) = run_plan(&|s| recorded(s, false, None));
    let order: Vec<Scenario> = results.iter().map(ScenarioResult::scenario).collect();
    assert_eq!(runs, 12);
    assert_eq!(order, cost_order());
    let labels: Vec<_> = order
        .iter()
        .take(5)
        .map(|s| (s.stems, s.decks, s.keylock))
        .collect();
    assert_eq!(labels[0], (StemMode::Realtime, 4, KeylockQuality::Fine));
    assert_eq!(labels[1], (StemMode::Realtime, 4, KeylockQuality::Light));
    assert_eq!(labels[2], (StemMode::Realtime, 2, KeylockQuality::Fine));
    assert_eq!(labels[3], (StemMode::Realtime, 2, KeylockQuality::Light));
    assert_eq!(labels[4], (StemMode::Offline, 4, KeylockQuality::Fine));
    assert_eq!(order[11].stems, StemMode::None);
}

#[test]
fn nothing_above_a_failure_or_below_a_pass_is_planned() {
    let order = cost_order();
    let fail = recorded(
        Scenario {
            decks: 2,
            stems: StemMode::Offline,
            keylock: KeylockQuality::Light,
        },
        false,
        None,
    );
    let pass = recorded(
        Scenario {
            decks: 2,
            stems: StemMode::Offline,
            keylock: KeylockQuality::Fine,
        },
        true,
        None,
    );
    let above = Scenario {
        decks: 4,
        stems: StemMode::Realtime,
        keylock: KeylockQuality::Fine,
    };
    assert_eq!(status(&[fail], above), Some(false));
    let below = Scenario {
        decks: 1,
        stems: StemMode::None,
        keylock: KeylockQuality::Light,
    };
    assert_eq!(status(&[pass], below), Some(true));
    assert_eq!(plan_next(&[], &[]), None);
    assert!(plan_next(&[], &order).is_some());
}

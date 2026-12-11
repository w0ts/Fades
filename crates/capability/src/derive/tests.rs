use super::*;
use crate::grid::tests::{down_sets, measured, recorded, run_plan};
use crate::grid::{DECK_TIERS, Measured, cost_order, scenario_passes};
use crate::model::{AudioResult, Backend, MemoryResult, StemsResult};
use crate::score::{Reason, limits, pick_keylock};

const LIMITED: Env = Env {
    limited_memory: true,
};

/// What a device does to the stem buffer: one worker makes the windows of
/// every deck in turn, so when they take more than their share of the hop
/// the stems fall behind the playhead (the buffer runs out); else it holds.
fn buffer_of(m: &Measured) -> Option<f32> {
    let w = m.window_s?;
    let fits = w * f32::from(m.decks.max(1)) <= crate::score::STEMS_SHARE * m.hop_s;
    Some(if fits { 5.0 } else { 0.0 })
}

/// A device that passes by `scenario_passes` from the numbers `f` gives.
fn device_run(f: &dyn Fn(Scenario) -> Measured, hop_s: f32) -> Capability {
    let oracle = |s: Scenario| {
        let m = Measured { hop_s, ..f(s) };
        let m = Measured {
            min_stem_buffer_s: buffer_of(&m),
            ..m
        };
        ScenarioResult {
            headroom_pct: m.headroom_p99_pct,
            ..recorded(s, scenario_passes(&m, &Env::default()).is_ok(), m.window_s)
        }
    };
    Capability {
        hop_s,
        quality: ModelWindow::Short,
        scenarios: run_plan(&oracle).0,
        ..Capability::default()
    }
}

/// The iPad: windows 0.71 s, hop 2.925 s; the audio itself is easy.
fn ipad(free_mib: Option<u32>) -> Capability {
    let mut c = device_run(
        &|s| Measured {
            window_s: (s.stems == StemMode::Realtime).then_some(0.71),
            ..measured(s.decks, s.stems)
        },
        2.925,
    );
    c.memory = MemoryResult {
        free_mib,
        ..MemoryResult::default()
    };
    c
}

#[test]
fn the_ipad_cannot_do_four_decks_of_live_stems_but_two_and_three() {
    let c = ipad(Some(1_808));
    let rt = |decks, keylock| {
        status(
            &c.scenarios,
            Scenario {
                decks,
                stems: StemMode::Realtime,
                keylock,
            },
        )
    };
    assert_eq!(rt(4, KeylockQuality::Fine), Some(false));
    assert_eq!(rt(4, KeylockQuality::Light), Some(false));
    assert_eq!(rt(2, KeylockQuality::Fine), Some(true));
    let l = limits(&c, LIMITED);
    assert_eq!(l.max_decks, 4);
    // 2 pass; 3 x 0.71 = 2.13 <= 2.34 and (1808 - 500) / 300 = 4 by memory.
    assert_eq!(l.live_stems_decks, 3, "{:?}", l.reasons);
    assert_eq!(l.stem_model, StemModel::Short);
    assert!(l.reasons.iter().any(|r| matches!(
        r,
        Reason::ScenarioFailed { scenario, .. } if scenario.decks == 4 && scenario.stems == StemMode::Realtime
    )));
    // Less memory: 800 spare is two decks.
    assert_eq!(limits(&ipad(Some(1_300)), LIMITED).live_stems_decks, 2);
    assert_eq!(limits(&ipad(Some(799)), LIMITED).live_stems_decks, 0);
    assert_eq!(limits(&ipad(None), LIMITED).live_stems_decks, 3);
    assert_eq!(offline_stems_decks(&ipad(Some(1_808)), LIMITED), 4);
    assert_eq!(offline_stems_decks(&ipad(Some(1_300)), LIMITED), 2);
}

#[test]
fn a_faster_gpu_run_gives_four_and_a_slow_one_gives_one_or_none() {
    let at = |w: f32| {
        let mut c = device_run(
            &|s| Measured {
                window_s: (s.stems == StemMode::Realtime).then_some(w),
                ..measured(s.decks, s.stems)
            },
            2.925,
        );
        // One deck has no scenario: the saved bench window decides it.
        c.stem_bench = Some(crate::model::StemBench {
            backend: crate::model::BenchBackend::Gpu,
            model: StemModel::Short,
            window_s: w,
            hop_s: 2.925,
            gpu_valid_db: None,
            cpu_window_s: None,
        });
        limits(&c, Env::default()).live_stems_decks
    };
    assert_eq!(at(0.3), 4);
    assert_eq!(at(0.9), 2, "3 x 0.9 is over the share");
    assert_eq!(at(1.5), 1);
    assert_eq!(at(2.4), 0);
}

/// The grid cell by cell: one device per (decks, stem mode) that passes up to
/// there; the limits are exactly its edge.
#[test]
fn each_cell_of_the_grid_sets_its_limit() {
    for (decks_ok, plain) in [(4u8, 4u8), (2, 2), (1, 1)] {
        let c = device_run(
            &|s| Measured {
                headroom_p99_pct: if s.decks > decks_ok { 10.0 } else { 60.0 },
                ..measured(s.decks, s.stems)
            },
            5.85,
        );
        assert_eq!(limits(&c, Env::default()).max_decks, plain);
    }
    // No tier passing: one deck is assumed for stem files; live stems have no
    // saved bench here, so none.
    for (offline_ok, expect, live) in [(4u8, 4u8, 4u8), (2, 2, 2), (1, 1, 0), (0, 1, 0)] {
        let c = device_run(
            &|s| Measured {
                headroom_p99_pct: if s.stems != StemMode::None
                    && (s.decks > offline_ok || offline_ok == 0)
                {
                    10.0
                } else {
                    60.0
                },
                ..measured(s.decks, s.stems)
            },
            5.85,
        );
        assert_eq!(
            offline_stems_decks(&c, Env::default()),
            expect,
            "offline {offline_ok}"
        );
        assert_eq!(
            limits(&c, Env::default()).live_stems_decks,
            live,
            "live {offline_ok}"
        );
    }
}

#[test]
fn with_no_tier_passing_one_deck_is_assumed_and_live_needs_the_bench() {
    let all_fail = |bench_window: Option<f32>| {
        let mut c = Capability {
            hop_s: 2.925,
            scenarios: cost_order()
                .into_iter()
                .map(|s| recorded(s, false, Some(0.5)))
                .collect(),
            ..Capability::default()
        };
        c.stem_bench = bench_window.map(|w| crate::model::StemBench {
            backend: crate::model::BenchBackend::Cpu,
            model: StemModel::Short,
            window_s: w,
            hop_s: 2.925,
            gpu_valid_db: None,
            cpu_window_s: Some(w),
        });
        c
    };
    for (bench, live) in [(None, 0), (Some(2.34), 1), (Some(2.35), 0)] {
        let c = all_fail(bench);
        let l = limits(&c, Env::default());
        assert_eq!((l.max_decks, l.live_stems_decks), (1, live), "{bench:?}");
        assert_eq!(offline_stems_decks(&c, Env::default()), 1);
        assert!(l.reasons.iter().any(|r| matches!(
            r,
            Reason::ScenarioFailed { scenario, .. } if scenario.decks == 2
        )));
    }
}

#[test]
fn a_saved_one_deck_result_still_counts() {
    let one = |stems, passed| {
        recorded(
            Scenario {
                decks: 1,
                stems,
                keylock: KeylockQuality::Light,
            },
            passed,
            Some(0.5),
        )
    };
    let c = Capability {
        scenarios: vec![one(StemMode::Offline, false), one(StemMode::None, true)],
        ..Capability::default()
    };
    assert_eq!(offline_stems_decks(&c, Env::default()), 0);
    assert_eq!(limits(&c, Env::default()).max_decks, 1);
}

#[test]
fn fine_is_picked_only_when_it_passes_all_that_fast_does() {
    let c = device_run(&|s| measured(s.decks, s.stems), 5.85);
    assert_eq!(pick_keylock(&c, Env::default()), Some(KeylockQuality::Fine));
    let tight = |s: Scenario| Measured {
        headroom_p99_pct: if s.keylock == KeylockQuality::Fine && s.decks == 4 {
            12.0
        } else {
            60.0
        },
        ..measured(s.decks, s.stems)
    };
    let c = device_run(&tight, 5.85);
    let l = limits(&c, Env::default());
    assert_eq!(l.keylock, Some(KeylockQuality::Light));
    assert_eq!(l.max_decks, 4, "what Fast allows");
    assert!(l.allowed(KeylockQuality::Fine).max_decks < 4);
    assert!(l.reasons.contains(&Reason::FineKeylockLess));
    // Nothing measured on Fine: no pick.
    let only_fast = Capability {
        scenarios: vec![recorded(cost_order()[1], true, Some(0.1))],
        ..Capability::default()
    };
    assert_eq!(pick_keylock(&only_fast, Env::default()), None);
}

#[test]
fn derived_limits_follow_the_cost_order_for_every_possible_device() {
    // Every device that obeys the cost order, with every result recorded.
    let all = cost_order();
    for pass in down_sets() {
        let c = Capability {
            scenarios: all
                .iter()
                .zip(&pass)
                .map(|(s, p)| recorded(*s, *p, Some(0.1)))
                .collect(),
            hop_s: 5.85,
            ..Capability::default()
        };
        let l = limits(&c, Env::default());
        let off = offline_stems_decks(&c, Env::default());
        // Live stems are never more than stem files playing.
        assert!(l.live_stems_decks <= off || (l.live_stems_decks == 3 && off >= 2));
        assert!(l.live_stems_decks <= 4 && off <= 4);
        // A passing scenario never has a failing lower neighbour in the grid
        // the limits are read from.
        for s in all
            .iter()
            .filter(|s| status(&c.scenarios, **s) == Some(true))
        {
            for lower in all.iter().filter(|x| x.at_most(*s)) {
                assert_eq!(
                    status(&c.scenarios, *lower),
                    Some(true),
                    "{lower:?} under {s:?}"
                );
            }
        }
        // The limit of a mode is where its passing cells end.
        let k = l.keylock.unwrap_or(KeylockQuality::Light);
        let top = |stems| {
            DECK_TIERS
                .into_iter()
                .rev()
                .find(|&d| {
                    status(
                        &c.scenarios,
                        Scenario {
                            decks: d,
                            stems,
                            keylock: k,
                        },
                    ) == Some(true)
                })
                .unwrap_or(0)
        };
        assert_eq!(l.max_decks, top(StemMode::None).max(1));
        assert_eq!(off, top(StemMode::Offline).max(1));
        assert!(top(StemMode::Realtime) <= top(StemMode::Offline));
    }
}

// ---- old files ----

fn audio(h2: f32, h4: f32, d4: u32) -> AudioResult {
    AudioResult {
        headroom_pct_2: Some(h2),
        headroom_pct_4: Some(h4),
        dropouts_4: d4,
        ..AudioResult::default()
    }
}

fn old(a: AudioResult, w: [Option<f32>; 3], hop_s: f32, free: Option<u32>) -> Capability {
    Capability {
        hop_s,
        quality: ModelWindow::Short,
        backend: Backend::Cpu { threads: 2 },
        audio: a,
        stems: StemsResult {
            window_s: w,
            ..StemsResult::default()
        },
        memory: MemoryResult {
            free_mib: free,
            ..MemoryResult::default()
        },
        ..Capability::default()
    }
}

fn case(h2: f32, h4: f32, h2s: f32, h4s: f32) -> CaseSet {
    CaseSet {
        headroom_pct_2: Some(h2),
        headroom_pct_4: Some(h4),
        headroom_pct_2s: Some(h2s),
        headroom_pct_4s: Some(h4s),
        ..CaseSet::default()
    }
}

fn old_files() -> Vec<Capability> {
    let mut v = Vec::new();
    let w = |a, b, c| [Some(a), Some(b), Some(c)];
    v.push(old(audio(80.0, 71.0, 0), w(0.08, 0.09, 0.10), 5.85, None));
    v.push(old(
        audio(60.0, 38.0, 0),
        [Some(5.5), None, None],
        2.925,
        Some(1808),
    ));
    v.push(old(
        audio(60.0, 60.0, 0),
        w(0.71, 0.71, 0.69),
        2.925,
        Some(1808),
    ));
    v.push(old(
        audio(60.0, 60.0, 0),
        w(0.71, 0.71, 0.69),
        2.925,
        Some(1300),
    ));
    v.push(old(audio(60.0, 60.0, 0), w(0.5, 0.5, 0.7), 2.925, None));
    v.push(old(audio(60.0, 60.0, 0), w(0.9, 0.9, 0.9), 2.925, None));
    v.push(old(audio(60.0, 60.0, 0), w(2.4, 2.4, 2.4), 2.925, None));
    v.push(old(
        audio(60.0, 60.0, 0),
        [Some(0.3), Some(0.3), None],
        2.925,
        None,
    ));
    v.push(old(audio(25.0, 10.0, 0), [None; 3], 5.85, None));
    v.push(old(audio(60.0, 29.9, 0), [None; 3], 5.85, None));
    v.push(old(audio(60.0, 80.0, 1), [None; 3], 5.85, None));
    let mut thermal = old(audio(80.0, 80.0, 0), w(0.1, 0.1, 0.1), 5.85, None);
    thermal.stems.thermal_ratio = Some(1.5);
    v.push(thermal.clone());
    thermal.audio.dropouts_while_separating = Some(3);
    v.push(thermal);
    let mut stray = old(audio(60.0, 60.0, 0), w(0.71, 0.71, 0.69), 2.925, Some(1808));
    stray.audio.dropouts_while_separating = Some(3);
    v.push(stray);
    let mut stems_tight = old(audio(80.0, 80.0, 0), w(0.1, 0.1, 0.1), 5.85, None);
    stems_tight.audio.headroom_pct_2s = Some(70.0);
    stems_tight.audio.headroom_pct_4s = Some(10.0);
    v.push(stems_tight);
    for (light, fine) in [
        (case(80.0, 71.0, 70.0, 60.0), case(70.0, 40.0, 50.0, 34.0)),
        (case(80.0, 71.0, 70.0, 60.0), case(70.0, 12.0, 50.0, 34.0)),
        (case(80.0, 71.0, 70.0, 60.0), case(70.0, 40.0, 50.0, 12.0)),
    ] {
        let a = AudioResult {
            fine,
            ..AudioResult::default().with_set(&light)
        };
        v.push(old(a, [None; 3], 5.85, None));
    }
    let mut skipped = old(audio(60.0, 60.0, 0), [None; 3], 5.85, Some(2_000));
    skipped.stems.skipped = Some(crate::model::Skipped::NotEnoughMemory);
    v.push(skipped);
    v
}

#[test]
fn an_old_file_converted_gives_the_limits_it_gives_today() {
    for (i, c) in old_files().into_iter().enumerate() {
        assert_eq!(c.scenarios, Vec::new());
        let converted = Capability {
            scenarios: legacy_to_grid(&c),
            ..c.clone()
        };
        for env in [Env::default(), LIMITED] {
            let (a, b) = (limits(&c, env), limits(&converted, env));
            assert_eq!(
                (a.max_decks, a.live_stems_decks, a.stem_model),
                (b.max_decks, b.live_stems_decks, b.stem_model),
                "file {i} env {env:?}: {:?} / {:?}",
                a.reasons,
                b.reasons
            );
            assert_eq!(a.keylock, b.keylock, "file {i} keylock");
            assert_eq!(a.light, b.light, "file {i} light");
            assert_eq!(a.fine, b.fine, "file {i} fine");
        }
    }
}

#[test]
fn an_old_file_with_no_scenarios_keeps_its_own_path() {
    // The old path is the one in use: the iPad's old result gives 3.
    let c = old(
        audio(60.0, 60.0, 0),
        [Some(0.71), Some(0.71), Some(0.69)],
        2.925,
        Some(1808),
    );
    assert_eq!(limits(&c, LIMITED).live_stems_decks, 3);
    assert_eq!(legacy_to_grid(&Capability::default()), Vec::new());
}

#[test]
fn json_old_new_unknown_and_missing_fields_all_read() {
    let old_json =
        r#"{"hop_s": 2.9, "audio": {"headroom_pct_4": 50.0, "dropouts_4": 0}, "future": 1}"#;
    let c: Capability = serde_json::from_str(old_json).unwrap();
    assert_eq!(c.scenarios, Vec::new());
    assert_eq!(c.stem_bench, None);
    let new = Capability {
        scenarios: vec![
            ScenarioResult {
                decks: 4,
                stems: StemMode::Realtime,
                keylock: KeylockQuality::Fine,
                passed: true,
                headroom_pct: 41.5,
                avg_load_pct: Some(18.0),
                max_load_pct: Some(61.0),
                dropouts: 0,
                worst_ms: 3.25,
                window_s: Some(0.71),
                min_stem_buffer_s: Some(3.2),
                first_stems_s: Some(2.9),
                footprint_mib: Some(900),
                retried: true,
            },
            ScenarioResult::default(),
        ],
        stem_bench: Some(crate::model::StemBench {
            backend: crate::model::BenchBackend::Gpu,
            model: StemModel::Short,
            window_s: 0.4,
            hop_s: 2.925,
            gpu_valid_db: Some(61.0),
            cpu_window_s: None,
        }),
        stem_benches: vec![
            crate::model::StemBench {
                model: StemModel::Long,
                window_s: 1.9,
                hop_s: 5.85,
                ..crate::model::StemBench::default()
            },
            crate::model::StemBench {
                model: StemModel::Short,
                window_s: 0.4,
                hop_s: 2.925,
                ..crate::model::StemBench::default()
            },
        ],
        ..c
    };
    let text = serde_json::to_string(&new).unwrap();
    let back: Capability = serde_json::from_str(&text).unwrap();
    assert_eq!(back, new);
    // Light keeps its stored name.
    assert!(text.contains(r#""keylock":"Fine""#));
    assert!(
        serde_json::to_string(&ScenarioResult::default())
            .unwrap()
            .contains("Light")
    );
}

#[test]
fn a_scenario_or_bench_that_does_not_read_is_dropped_not_the_result() {
    let text = r#"{"hop_s": 2.9, "scenarios": [
        {"decks": 2, "stems": "Realtime", "passed": true},
        {"decks": 2, "stems": "FromTheFuture"},
        {"keylock": "Fine"}],
      "stem_bench": {"backend": "Quantum"}}"#;
    let c: Capability = serde_json::from_str(text).unwrap();
    assert_eq!(c.scenarios.len(), 2);
    assert_eq!(c.scenarios[0].stems, StemMode::Realtime);
    assert!(c.scenarios[0].passed);
    assert_eq!(c.scenarios[1].keylock, KeylockQuality::Fine);
    assert_eq!(c.scenarios[1].decks, 1, "missing fields take their default");
    assert_eq!(c.stem_bench, None);
    let partial: ScenarioResult = serde_json::from_str(r#"{"decks": 4}"#).unwrap();
    assert_eq!(
        (partial.decks, partial.passed, partial.window_s),
        (4, false, None)
    );
    assert_eq!(
        (partial.avg_load_pct, partial.min_stem_buffer_s),
        (None, None),
        "a result saved before the buffer reads without it"
    );
}

#[test]
fn a_file_without_the_two_benches_reads_with_none_and_a_bad_entry_is_dropped() {
    let old = r#"{"hop_s": 5.85, "stem_bench": {"model": "Long", "window_s": 2.0, "hop_s": 5.85}}"#;
    let c: Capability = serde_json::from_str(old).unwrap();
    assert!(
        c.stem_benches.is_empty(),
        "the single bench is all there is"
    );
    assert_eq!(c.stem_bench.map(|b| b.window_s), Some(2.0));
    let new = r#"{"stem_benches": [{"model": "Long", "window_s": 2.0}, {"backend": "Quantum"}]}"#;
    let c: Capability = serde_json::from_str(new).unwrap();
    assert_eq!(c.stem_benches.len(), 1);
}

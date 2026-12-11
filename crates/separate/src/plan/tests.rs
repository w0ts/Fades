use super::*;
use crate::chunks::{LONG, SHORT};

/// A small window, so every frame of many plans can be checked.
const TINY: Geometry = Geometry { segment: 1_000 };

fn starts(plan: &Plan) -> Vec<usize> {
    (0..plan.len()).map(|k| plan.start(k)).collect()
}

/// The windows over `frame`, looked for one by one.
fn over(plan: &Plan, frame: usize) -> Vec<usize> {
    (0..plan.len())
        .filter(|&k| plan.window(k).contains(&frame))
        .collect()
}

/// Every frame of `plan` is under one window or two, `covering` names
/// them, and away from the track's two ends their weights add up to one.
fn check_weights(plan: &Plan, label: &str) {
    let (g, total) = (plan.geometry, plan.total);
    let last = plan.len() - 1;
    let tail = plan.start(last) + g.segment - g.overlap();
    let every = if g == TINY { 1 } else { 7 };
    for f in (0..total).step_by(every) {
        let ks = over(plan, f);
        assert!(
            (1..=2).contains(&ks.len()),
            "{label}: frame {f} under {ks:?}"
        );
        assert_eq!(plan.covering(f).collect::<Vec<_>>(), ks, "{label}: {f}");
        if f < g.overlap() || f >= tail {
            continue;
        }
        let sum: f32 = ks.iter().map(|&k| plan.weights(k)(f - plan.start(k))).sum();
        assert!((sum - 1.0).abs() < 1e-5, "{label}: frame {f} sums to {sum}");
    }
    for pair in starts(plan).windows(2) {
        let step = pair[1] - pair[0];
        assert!(
            (g.segment / 2..=Overlap::Reduced.stride(g)).contains(&step),
            "{label}: step {step}"
        );
    }
}

#[test]
fn on_the_fixed_grid_the_windows_and_weights_are_the_geometrys() {
    for g in [LONG, SHORT, TINY] {
        for total in [1, g.segment, g.segment + 1, 7 * g.stride() + 17] {
            let plan = Plan::new(g, total);
            let segs = g.segments(total);
            assert_eq!(plan.len(), segs.len());
            for (k, seg) in segs.iter().enumerate() {
                assert_eq!(plan.window(k), *seg);
                let w = plan.weights(k);
                let edges = [1, g.overlap() - 1, g.overlap(), g.segment - 1];
                for i in (0..g.segment).step_by(13).chain(edges) {
                    assert_eq!(w(i).to_bits(), g.weight(i).to_bits(), "{g:?} {k} {i}");
                }
            }
            let done: Vec<bool> = (0..segs.len()).map(|k| k % 3 != 1).collect();
            for f in [0, g.stride(), g.segment - 1, g.segment, 3 * g.stride() + 5] {
                assert_eq!(plan.covering(f), g.covering(f, segs.len()), "{g:?} {f}");
                assert_eq!(
                    plan.first_unready(&done, f),
                    g.first_unready(&done, f, total)
                );
                assert_eq!(
                    plan.next_window(&done, Some(f)),
                    g.next_window(&done, Some(f))
                );
                assert_eq!(plan.is_final(&done, f..f + 9), g.is_final(&done, f..f + 9));
            }
        }
    }
}

#[test]
fn the_weights_add_up_to_one_across_any_change_of_spacing() {
    let total = 40 * TINY.stride() + 123;
    let patterns: [&[(usize, Overlap)]; 5] = [
        &[(0, Overlap::Reduced)],
        &[(3, Overlap::Reduced), (7, Overlap::Normal)],
        &[
            (2, Overlap::Reduced),
            (3, Overlap::Normal),
            (4, Overlap::Reduced),
        ],
        &[
            (5, Overlap::Reduced),
            (11, Overlap::Normal),
            (12, Overlap::Reduced),
        ],
        &[
            (1, Overlap::Normal),
            (6, Overlap::Reduced),
            (20, Overlap::Normal),
        ],
    ];
    for pattern in patterns {
        let mut plan = Plan::new(TINY, total);
        for &(k, overlap) in pattern {
            plan.replan_after(k, overlap);
            check_weights(&plan, &format!("{pattern:?}"));
        }
    }
    let mut short = Plan::new(SHORT, 30 * SHORT.stride());
    short.replan_after(4, Overlap::Reduced);
    short.replan_after(9, Overlap::Normal);
    check_weights(&short, "short");
}

#[test]
fn a_change_of_spacing_moves_only_the_windows_after_the_first_free_one() {
    let total = 200 * TINY.stride();
    let mut plan = Plan::new(TINY, total);
    let before = starts(&plan);
    plan.replan_after(5, Overlap::Reduced);
    let after = starts(&plan);
    assert_eq!(after[..=5], before[..=5], "window 5 keeps its start");
    assert_eq!(after[6] - after[5], Overlap::Reduced.stride(TINY));
    assert!(
        after.len() < before.len() * 9 / 10,
        "{} windows instead of {}",
        after.len(),
        before.len()
    );
    assert!(
        after
            .last()
            .is_some_and(|&s| s < total && s + TINY.segment >= total)
    );
}

#[test]
fn back_to_the_quarter_the_windows_rejoin_the_fixed_grid_within_two() {
    let total = 60 * TINY.stride();
    let grid = starts(&Plan::new(TINY, total));
    for from_k in 0..12 {
        let mut plan = Plan::new(TINY, total);
        plan.replan_after(from_k, Overlap::Reduced);
        for back in from_k..from_k + 12 {
            let mut again = plan.clone();
            again.replan_after(back, Overlap::Normal);
            let got = starts(&again);
            let joined = (back + 1..got.len())
                .find(|&k| got[k].is_multiple_of(TINY.stride()))
                .expect("rejoins the grid");
            assert!(joined - back <= 3, "{from_k} {back}: joined at {joined}");
            let on = grid.iter().position(|&s| s == got[joined]).unwrap();
            assert_eq!(got[joined..], grid[on..], "{from_k} {back}: then the grid");
            check_weights(&again, "rejoin");
        }
    }
}

#[test]
fn the_reduced_spacing_shares_an_eighth() {
    assert_eq!(Overlap::Reduced.samples(SHORT), 21_498);
    assert_eq!(Overlap::Normal.samples(SHORT), SHORT.overlap());
    assert_eq!(Overlap::Normal.stride(SHORT), SHORT.stride());
    assert_eq!(Overlap::Reduced.stride(SHORT), 150_492);
    assert_eq!(Overlap::default(), Overlap::Normal);
}

//! How long the fitting takes on a six-minute track, after decoding:
//! `cargo test --release -p fades-analysis refit::tests::bench -- --ignored --nocapture`.

use std::time::Instant;

use fades_formats::tempo::TempoMap;

use super::super::signals::step;
use super::super::{Helper, HelperKind, Mode, refit, snap, tempo_changes};
use crate::tempo::{BpmRange, estimate, novelty};

#[test]
#[ignore = "a timing, for release builds"]
fn six_minutes_fit_in_time() {
    // 380 beats at 124 BPM, then 380 at 128: 6 min 4 s.
    let clicks = step(0.3, (124.0, 380), (128.0, 380));
    let mut t = Instant::now();
    let mut lap = |label: &str| {
        let s = t.elapsed().as_secs_f64();
        eprintln!("{label:<24} {:>7.1} ms", s * 1e3);
        t = Instant::now();
        s
    };
    let env = clicks.envelopes();
    lap("envelopes (reference)");
    let grid = estimate(&env, BpmRange::AUTOMATIC).expect("a grid");
    lap("estimate (reference)");
    let found = tempo_changes(&env, &grid);
    let auto = lap("tempo_changes");
    assert!(found.is_some());
    let n = novelty(&env);
    lap("novelty");
    let current = TempoMap::constant(grid.bpm, grid.anchor_s).unwrap();
    let helpers: Vec<Helper> = (0..clicks.lines.len())
        .step_by(96)
        .map(|k| Helper {
            time_s: snap(&n, clicks.lines[k]).unwrap(),
            kind: HelperKind::Bar(k as i64 / 4 + 1),
        })
        .collect();
    lap("snap ×8");
    refit(&n, &current, &helpers, Mode::Steady);
    let steady = lap("refit steady, 8 helpers");
    refit(&n, &current, &helpers, Mode::Follow);
    let follow = lap("refit follow, 8 helpers");
    let ends = [helpers[0], helpers[helpers.len() - 1]];
    refit(&n, &current, &ends, Mode::Follow);
    let long = lap("refit follow, 2 helpers");
    refit(&n, &current, &[], Mode::Follow);
    let whole = lap("refit follow, none");
    for s in [auto, steady, follow, long, whole] {
        assert!(s < 0.3, "{s} s");
    }
}

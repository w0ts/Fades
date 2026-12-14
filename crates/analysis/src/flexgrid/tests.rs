use fades_formats::tempo::{Beats, is_bar_one};

use super::*;

/// Beat times from `start_s` with beat lengths `period(k)` for beat `k`,
/// `n` beats.
fn beats(start_s: f64, n: usize, period: impl Fn(usize) -> f64) -> Vec<f64> {
    let mut t = start_s;
    (0..n)
        .map(|k| {
            let now = t;
            t += period(k);
            now
        })
        .collect()
}

/// A small, repeatable wobble of a few milliseconds, as found beats have.
fn jitter(times: &[f64], amount_s: f64) -> Vec<f64> {
    times
        .iter()
        .enumerate()
        .map(|(k, t)| t + amount_s * ((k as f64 * 2.399).sin()))
        .collect()
}

/// `times` numbered one by one.
fn numbered(times: &[f64]) -> Vec<Numbered> {
    times
        .iter()
        .enumerate()
        .map(|(k, &time_s)| Numbered {
            beat: k as i64,
            time_s,
        })
        .collect()
}

/// Every fourth beat from `first` as a downbeat.
fn downbeats(times: &[f64], first: usize) -> Vec<f64> {
    times.iter().skip(first).step_by(4).copied().collect()
}

/// How far the grid's nearest grid line is from each of `times` at worst.
fn worst_miss(grid: &FlexGrid, times: &[f64]) -> f64 {
    times
        .iter()
        .map(|&t| grid.map.offset_from_beat(t).abs())
        .fold(0.0, f64::max)
}

#[test]
fn steady_beats_give_one_tempo_on_the_downbeats() {
    let times = jitter(&beats(0.31, 600, |_| 60.0 / 124.0), 0.003);
    let grid = fit(&numbered(&times), &downbeats(&times, 2)).unwrap();
    assert_eq!(grid.segments, 1);
    assert!(grid.map.is_constant());
    assert!(
        (grid.map.bpm() - 124.0).abs() < 1e-9,
        "rounded to a whole tempo"
    );
    assert!(worst_miss(&grid, &times) < 0.005);
    // Bar one on the downbeats: beat 2, 6, 10…
    assert!(is_bar_one(grid.map.beat_at(times[2]).round()));
    assert!(is_bar_one(grid.map.beat_at(times[6]).round()));
    assert!(!is_bar_one(grid.map.beat_at(times[3]).round()));
    assert!((grid.downbeat_share - 1.0).abs() < 1e-12);
}

#[test]
fn a_tempo_that_is_not_whole_is_kept() {
    let times = beats(0.1, 800, |_| 60.0 / 127.93);
    let grid = fit(&numbered(&times), &downbeats(&times, 0)).unwrap();
    assert_eq!(grid.segments, 1);
    assert!((grid.map.bpm() - 127.93).abs() < 1e-6, "{}", grid.map.bpm());
    assert!(worst_miss(&grid, &times) < 0.001);
}

#[test]
fn a_tempo_step_gets_a_stretch_of_its_own_starting_on_a_bar() {
    // 64 bars at 120, then 64 bars at 128.
    let times = jitter(
        &beats(0.5, 512, |k| if k < 256 { 0.5 } else { 60.0 / 128.0 }),
        0.002,
    );
    let grid = fit(&numbered(&times), &downbeats(&times, 0)).unwrap();
    assert_eq!(grid.segments, 2, "{:?}", grid.map.anchors());
    let change = grid.map.anchors()[1];
    assert_eq!(change.beat % 4, 0);
    assert!((change.time_s - times[256]).abs() < 0.005, "{change:?}");
    assert!(worst_miss(&grid, &times) < 0.006);
}

#[test]
fn a_slow_drift_is_followed_with_few_stretches() {
    // A live band slowing from 100 to 97 BPM over six minutes.
    let n = 590;
    let times = jitter(
        &beats(0.2, n, |k| 60.0 / (100.0 - 3.0 * k as f64 / n as f64)),
        0.004,
    );
    let grid = fit(&numbered(&times), &downbeats(&times, 1)).unwrap();
    assert!(grid.segments > 1 && grid.segments < 12, "{}", grid.segments);
    assert!(
        grid.worst_bar_s <= TOLERANCE_S + 0.002,
        "{}",
        grid.worst_bar_s
    );
    assert!(worst_miss(&grid, &times) < 0.025);
}

#[test]
fn missed_and_stray_beats_change_nothing() {
    let clean = beats(0.4, 400, |_| 0.5);
    let mut counted = numbered(&clean);
    counted.retain(|b| !(60.0..75.0).contains(&b.time_s));
    // One beat heard far off its place.
    counted[150].time_s += 0.09;
    let grid = fit(&counted, &downbeats(&clean, 0)).unwrap();
    assert_eq!(grid.segments, 1);
    assert!((grid.map.bpm() - 120.0).abs() < 1e-9);
    assert!(worst_miss(&grid, &clean) < 0.001);
}

#[test]
fn too_few_beats_give_no_grid() {
    let times = beats(0.0, 10, |_| 0.5);
    assert!(fit(&numbered(&times), &[]).is_none());
    assert!(fit(&[], &[]).is_none());
}

use super::*;

const RATE: f64 = 1000.0;

/// An onset curve with a click at each of `times`.
fn clicks(times: &[f64]) -> Vec<f32> {
    let len = times.last().copied().unwrap_or(0.0) + 2.0;
    let mut v = vec![0.0f32; (len * RATE) as usize];
    for t in times {
        if let Some(x) = v.get_mut((t * RATE).round() as usize) {
            *x = 1.0;
        }
    }
    v
}

fn curve(values: &[f32]) -> Curve<'_> {
    Curve {
        values,
        start_s: 0.0,
        rate: RATE,
    }
}

/// Beats at `bpm` from `start` s, `count` of them.
fn steady_times(bpm: f64, start: f64, count: u32) -> Vec<f64> {
    (0..count)
        .map(|k| start + f64::from(k) * 60.0 / bpm)
        .collect()
}

/// The downbeats among `times`: every fourth from the `first`.
fn every_fourth(times: &[f64], first: usize) -> Vec<f64> {
    times.iter().skip(first).step_by(4).copied().collect()
}

#[test]
fn a_steady_track_gets_a_steady_grid_with_its_bar_one() {
    let times = steady_times(124.0, 0.31, 600);
    let v = clicks(&times);
    let downbeats = every_fourth(&times, 2);
    let choice = choose(
        &times,
        &downbeats,
        &curve(&v),
        None,
        BpmRange::AUTOMATIC_SHOWN,
    )
    .unwrap();
    assert_eq!(choice.source, Source::Steady);
    assert!((choice.map.bpm() - 124.0).abs() < 1e-9);
    assert!((choice.map.time_of(choice.map.beat_at(times[2]).round()) - times[2]).abs() < 1e-6);
    assert_eq!(choice.map.beat_at(times[2]).round().rem_euclid(4.0), 0.0);
}

#[test]
fn a_tempo_step_gets_a_grid_cut_at_the_step() {
    // 120 BPM for 256 beats, then 126.
    let mut times = steady_times(120.0, 0.5, 256);
    let from = times[255] + 0.5;
    times.extend(steady_times(126.0, from, 300).iter().skip(1).copied());
    let v = clicks(&times);
    let downbeats = every_fourth(&times, 0);
    let choice = choose(
        &times,
        &downbeats,
        &curve(&v),
        None,
        BpmRange::AUTOMATIC_SHOWN,
    )
    .unwrap();
    assert_eq!(choice.source, Source::Stretches, "{choice:?}");
    let steady = choice.steady.spread_s.unwrap();
    let cut = choice.stretches.unwrap().spread_s.unwrap();
    assert!(cut + GAIN_S <= steady, "{cut} vs {steady}");
    assert!((choice.map.local_bpm(60.0) - 120.0).abs() < 0.01);
    assert!((choice.map.local_bpm(200.0) - 126.0).abs() < 0.01);
}

#[test]
fn a_slow_tempo_drift_gets_the_flexible_grid() {
    // From 120 BPM to 123 over 640 beats: a drift, no jump.
    let mut times = vec![0.5];
    for k in 1..640 {
        let bpm = 120.0 + 3.0 * f64::from(k) / 640.0;
        times.push(times[k as usize - 1] + 60.0 / bpm);
    }
    let v = clicks(&times);
    let downbeats = every_fourth(&times, 0);
    let choice = choose(
        &times,
        &downbeats,
        &curve(&v),
        None,
        BpmRange::AUTOMATIC_SHOWN,
    )
    .unwrap();
    assert_eq!(choice.source, Source::Flexible, "{choice:?}");
    assert!(choice.stretches.is_none());
}

#[test]
fn the_track_keeps_a_grid_that_sits_better_moved_to_the_model_bar_one() {
    // The model hears the beats 20 ms early in every other bar: a steady
    // line through them sits unevenly on the clicks; the track's own grid
    // is right on them.
    let times = steady_times(126.0, 0.2, 500);
    let heard: Vec<f64> = times
        .iter()
        .enumerate()
        .map(|(k, t)| if (k / 4) % 2 == 1 { t - 0.020 } else { *t })
        .collect();
    let v = clicks(&times);
    let today = TempoMap::constant(126.0, 0.2).unwrap();
    let downbeats = every_fourth(&times, 1);
    let choice = choose(
        &heard,
        &downbeats,
        &curve(&v),
        Some(&today),
        BpmRange::AUTOMATIC_SHOWN,
    );
    let choice = choice.unwrap();
    if choice.source == Source::Today {
        assert_eq!(choice.map.beat_at(times[1]).round().rem_euclid(4.0), 0.0);
        assert!((choice.map.time_of(5.0) - today.time_of(4.0)).abs() < 1e-9);
    } else {
        // Or the steady grid at the track's tempo, as even as its own.
        assert!(choice.steady.spread_s.unwrap() <= choice.today_spread_s.unwrap() + KEEP_S);
    }
}

#[test]
fn twice_the_shown_tempo_is_folded() {
    let times = steady_times(172.0, 0.1, 800);
    let v = clicks(&times);
    let downbeats = every_fourth(&times, 0)
        .into_iter()
        .step_by(2)
        .collect::<Vec<_>>();
    let choice = choose(
        &times,
        &downbeats,
        &curve(&v),
        None,
        BpmRange::AUTOMATIC_SHOWN,
    )
    .unwrap();
    assert!(
        (choice.map.bpm() - 86.0).abs() < 1e-9,
        "{}",
        choice.map.bpm()
    );
}

#[test]
fn beats_that_keep_to_no_grid_give_none() {
    // Irregular hits: no steady grid comes within the broken limit.
    let times: Vec<f64> = (0..300)
        .map(|k| f64::from(k) * 0.5 + 0.13 * f64::from((k * 7) % 5))
        .collect();
    let v = clicks(&times);
    assert!(matches!(
        choose(&times, &[], &curve(&v), None, BpmRange::AUTOMATIC_SHOWN),
        Err(Kept::Loose { .. })
    ));
    assert_eq!(
        choose(
            &[1.0, 2.0],
            &[],
            &curve(&v),
            None,
            BpmRange::AUTOMATIC_SHOWN
        ),
        Err(Kept::TooFewBeats { found: 2 })
    );
}

#[test]
fn bar_one_moves_to_where_the_downbeats_are() {
    let map = TempoMap::constant(120.0, 1.0).unwrap();
    // Downbeats on beat 3 of each bar of the map (2 s a bar).
    let downbeats: Vec<f64> = (0..20).map(|k| 2.5 + 2.0 * f64::from(k)).collect();
    let moved = with_bar_one(&map, &downbeats);
    assert_eq!(moved.beat_at(downbeats[0]).round().rem_euclid(4.0), 0.0);
    assert!((moved.time_of(moved.beat_at(1.7)) - 1.7).abs() < 1e-9);
    assert_eq!(with_bar_one(&map, &[]), map);
}

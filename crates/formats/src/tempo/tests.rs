use super::*;

fn map(pins: &[(f64, i64)], bpm: f64) -> TempoMap {
    let anchors = pins
        .iter()
        .map(|&(time_s, beat)| Anchor { time_s, beat })
        .collect();
    TempoMap::new(anchors, bpm).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn a_constant_map_counts_beats_from_its_anchor() {
    let m = TempoMap::constant(120.0, 0.1).unwrap();
    assert!(m.is_constant());
    assert!(close(m.beat_at(1.1), 2.0));
    assert!(close(m.time_of(-1.0), -0.4));
    assert!(close(m.nearest_beat(1.32), 1.1));
    assert!(close(m.offset_from_beat(1.32), 0.22));
    assert_eq!(m.period_at(-50.0), 0.5);
    assert_eq!(m.local_bpm(1e6), 120.0);
    assert_eq!(m.first_bar_s(), 0.1);
    assert_eq!(m.span_s(3.0, 4.0), 4.0 * 0.5);
}

#[test]
fn unusable_maps_are_refused() {
    assert_eq!(TempoMap::constant(0.0, 0.0), None);
    assert_eq!(TempoMap::constant(f64::NAN, 0.0), None);
    assert_eq!(TempoMap::constant(120.0, f64::INFINITY), None);
    assert_eq!(TempoMap::new(Vec::new(), 120.0), None);
    let anchors = |b: i64| {
        vec![
            Anchor {
                time_s: 0.0,
                beat: 0,
            },
            Anchor {
                time_s: 1.0,
                beat: b,
            },
        ]
    };
    assert!(TempoMap::new(anchors(2), 120.0).is_some());
    assert_eq!(TempoMap::new(anchors(0), 120.0), None, "beats must rise");
    assert_eq!(TempoMap::from_legacy(-1.0, 0.0, &[]), None);
}

#[test]
fn a_tempo_step_holds_each_tempo_up_to_its_pin() {
    // 120 BPM for 16 beats, then 128 for 16 more, which goes on.
    let m = map(&[(0.0, 0), (8.0, 16), (15.5, 32)], 120.0);
    assert!(!m.is_constant());
    assert!(close(m.beat_at(4.0), 8.0));
    assert_eq!(m.beat_at(8.0), 16.0);
    assert!(close(m.beat_at(8.0 + 0.468_75), 17.0));
    assert!(close(m.time_of(24.0), 8.0 + 8.0 * 0.468_75));
    assert_eq!(m.time_of(32.0), 15.5);
    assert!(close(m.local_bpm(7.99), 120.0));
    assert!(close(m.local_bpm(8.0), 128.0));
    // After the last pin the last tempo goes on, before the first the first.
    assert!(close(m.local_bpm(300.0), 128.0));
    assert!(close(m.time_of(40.0), 15.5 + 8.0 * 0.468_75));
    assert!(close(m.beat_at(-1.0), -2.0));
    assert!(close(m.time_of(-4.0), -2.0));
    assert_eq!(m.anchor_index_at(-3.0), 0);
    assert_eq!(m.anchor_index_at(8.0), 1);
    assert_eq!(m.anchor_index_at(99.0), 2);
}

#[test]
fn a_ramp_of_many_pins_reads_back_both_ways() {
    // A tempo rising 0.5 BPM a bar from 120: 40 bars, a pin on each.
    let mut pins = vec![(0.25, 0)];
    let mut t = 0.25;
    for bar in 0..40 {
        t += 4.0 * 60.0 / (120.0 + 0.5 * f64::from(bar));
        pins.push((t, 4 * (i64::from(bar) + 1)));
    }
    let m = map(&pins, 120.0);
    for &(time_s, beat) in &pins {
        assert!(close(m.beat_at(time_s), beat as f64));
        assert!(close(m.time_of(beat as f64), time_s));
    }
    for k in -40..700 {
        let beat = f64::from(k) * 0.25;
        assert!(close(m.beat_at(m.time_of(beat)), beat), "beat {beat}");
    }
    assert!(close(m.local_bpm(pins[10].0 + 0.1), 125.0));
    assert!(m.is_variable(t + 10.0));
}

#[test]
fn negative_beats_count_back_from_beat_zero() {
    let m = map(&[(1.0, -8), (5.0, 0), (9.0, 8)], 120.0);
    assert!(close(m.beat_at(0.0), -10.0));
    assert!(close(m.time_of(-9.0), 0.5));
    assert!(close(m.first_bar_s(), 1.0), "beat -8 is a bar one");
    let odd = map(&[(1.0, -6), (5.0, 2)], 120.0);
    assert!(close(odd.first_bar_s(), 2.0), "beat -4");
    let bars: Vec<bool> = m.beats_in(0.0, 3.0).map(|(_, bar)| bar).collect();
    // Beats -10 to -5: -8 is a bar one.
    assert_eq!(bars, [false, false, true, false, false, false]);
}

#[test]
fn beats_in_a_window_mark_the_bars() {
    let m = TempoMap::constant(120.0, 0.25).unwrap();
    let beats: Vec<(f64, bool)> = m.beats_in(-1.0, 2.3).collect();
    assert_eq!(
        beats,
        [
            (0.25, true),
            (0.75, false),
            (1.25, false),
            (1.75, false),
            (2.25, true)
        ]
    );
    assert_eq!(m.beats_in(5.0, 5.0).count(), 0);
}

#[test]
fn a_span_of_beats_is_counted_where_the_beats_are() {
    let m = map(&[(0.0, 0), (8.0, 16), (15.5, 32)], 120.0);
    // Two beats at 120 and two at 128 from 7.0.
    assert!(close(m.span_s(7.0, 4.0), 1.0 + 2.0 * 0.468_75));
    assert!(close(
        m.span_s(9.0, -4.0),
        -(1.0 + (4.0 - 1.0 / 0.468_75) * 0.5)
    ));
}

#[test]
fn the_main_tempo_covers_the_most_playing_time() {
    let constant = TempoMap::constant(123.456, 0.3).unwrap();
    assert_eq!(constant.main_bpm(300.0).to_bits(), 123.456_f64.to_bits());
    assert!(!constant.is_variable(300.0));
    // 8 s at 120, then 128 to the end at 200 s.
    let m = map(&[(0.0, 0), (8.0, 16), (15.5, 32)], 120.0);
    assert!(close(m.main_bpm(200.0), 128.0));
    assert!(m.is_variable(200.0));
    // Ended just after the step, 120 covers more.
    assert!(close(m.main_bpm(15.6), 120.0));
    // A lead-in before the first pin counts with the first tempo.
    let late = map(&[(30.0, 0), (38.0, 16), (45.5, 32)], 120.0);
    assert!(close(late.main_bpm(60.0), 120.0));
}

#[test]
fn tempos_within_a_bin_are_one_tempo() {
    // Markers a hair off a steady 124: the stretches differ by under 0.1 %.
    let m = TempoMap::from_legacy(124.0, 0.1, &[31.06, 62.0]).unwrap();
    assert_eq!(m.anchors().len(), 3);
    assert!(!m.is_variable(200.0));
    let main = m.main_bpm(200.0);
    assert!((main / 124.0 - 1.0).abs() < BIN, "{main}");
}

#[test]
fn the_old_grid_rounds_each_stretch_to_whole_beats() {
    let m = TempoMap::from_legacy(120.0, 0.0, &[6.2, 4.1, f64::NAN, 4.100_000_1]).unwrap();
    let beats: Vec<i64> = m.anchors().iter().map(|a| a.beat).collect();
    assert_eq!(
        beats,
        [0, 8, 12],
        "the marker a hair after another is passed"
    );
    assert!(close(m.time_of(13.0), 6.725));
    assert!(
        close(m.time_of(-2.0), -1.025),
        "the first stretch goes back"
    );
    assert!(close(m.period_at(5.0), 0.525));
    assert_eq!(
        TempoMap::from_legacy(120.0, 0.0, &[]),
        TempoMap::constant(120.0, 0.0)
    );
    let many: Vec<f64> = (1..=12).map(|k| f64::from(k) * 4.0).collect();
    assert_eq!(
        TempoMap::from_legacy(120.0, 0.0, &many)
            .unwrap()
            .anchors()
            .len(),
        LEGACY_ANCHORS,
        "seven markers at most"
    );
}

#[test]
fn a_hint_finds_the_same_pin_as_a_search() {
    let m = map(&[(1.0, 0), (3.0, 4), (3.5, 5), (9.0, 16)], 120.0);
    let one = TempoMap::constant(128.0, 0.2).unwrap();
    for k in -20..=120 {
        let t = f64::from(k) * 0.1;
        for hint in 0..6 {
            assert_eq!(
                m.anchor_index_near(t, hint),
                m.anchor_index_at(t),
                "{t} {hint}"
            );
            assert_eq!(one.anchor_index_near(t, hint), 0);
        }
        let i = m.anchor_index_at(t);
        assert_eq!(m.beat_from(i, t).to_bits(), m.beat_at(t).to_bits());
    }
}

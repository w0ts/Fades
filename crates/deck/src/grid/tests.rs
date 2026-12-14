use fades_formats::tempo::Anchor;

use super::*;

#[test]
fn beat_arithmetic() {
    let g = Grid::new(120.0, 0.1);
    assert!((g.beat_at(1.1) - 2.0).abs() < 1e-12);
    assert!((g.time_of(-1.0) + 0.4).abs() < 1e-12);
    assert!((g.nearest_beat(1.32) - 1.1).abs() < 1e-12);
    assert!((g.offset_from_beat(1.32) - 0.22).abs() < 1e-12);
}

#[test]
fn beats_in_a_window_mark_the_bars() {
    let grid = Grid::new(120.0, 0.25);
    let beats: Vec<(f64, bool)> = grid.beats_in(-1.0, 2.3).collect();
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
    assert_eq!(grid.beats_in(5.0, 5.0).count(), 0);
}

#[test]
fn flexgrid_stretches_have_whole_beats() {
    let g = Grid::new(120.0, 0.0).with_markers(&[4.1, 6.2]);
    assert_eq!(g.map().map(|m| m.anchors().len()), Some(3));
    assert!((g.beat_at(4.1) - 8.0).abs() < 1e-12);
    assert!((g.beat_at(6.2) - 12.0).abs() < 1e-12);
    assert!((g.time_of(13.0) - 6.725).abs() < 1e-12);
    assert!(
        (g.time_of(-2.0) + 1.025).abs() < 1e-12,
        "first stretch before"
    );
    assert!((g.period_at(5.0) - 0.525).abs() < 1e-12);
    assert_eq!(
        Grid::new(120.0, 0.0).with_markers(&[]),
        Grid::new(120.0, 0.0)
    );
}

#[test]
fn wraps_phase() {
    assert!((wrap_phase(0.75) + 0.25).abs() < 1e-12);
    assert!((wrap_phase(-0.75) - 0.25).abs() < 1e-12);
    assert!((wrap_phase(3.1) - 0.1).abs() < 1e-9);
}

/// A stretch of the grid of earlier versions.
#[derive(Debug, Clone, Copy)]
struct Segment {
    t_s: f64,
    beat: f64,
    len_s: f64,
}

/// The grid of earlier versions (a tempo, an anchor, at most eight
/// stretches), kept as it was to check the tempo map against it.
struct Reference {
    bpm: f64,
    anchor_s: f64,
    segments: Vec<Segment>,
}

impl Reference {
    const MAX: usize = fades_formats::tempo::LEGACY_ANCHORS;

    fn with_markers(bpm: f64, anchor_s: f64, markers: &[f64]) -> Self {
        let mut times: Vec<f64> = markers
            .iter()
            .copied()
            .filter(|t| t.is_finite() && *t > anchor_s + 1e-6)
            .collect();
        times.sort_by(f64::total_cmp);
        let mut segments = Vec::new();
        let (mut t, mut beat, mut beat_len) = (anchor_s, 0.0, 60.0 / bpm);
        for next in times {
            if segments.len() + 1 >= Self::MAX {
                break;
            }
            let stretch = next - t;
            let beats = (stretch / beat_len).round();
            if beats < 1.0 {
                continue;
            }
            beat_len = stretch / beats;
            segments.push(Segment {
                t_s: t,
                beat,
                len_s: beat_len,
            });
            t = next;
            beat += beats;
        }
        if !segments.is_empty() {
            segments.push(Segment {
                t_s: t,
                beat,
                len_s: beat_len,
            });
        }
        Self {
            bpm,
            anchor_s,
            segments,
        }
    }

    fn period_s(&self) -> f64 {
        60.0 / self.bpm
    }

    fn segment_at_time(&self, t_s: f64) -> Option<&Segment> {
        let segs = &self.segments;
        segs.iter().rev().find(|s| s.t_s <= t_s).or(segs.first())
    }

    fn period_at(&self, t_s: f64) -> f64 {
        self.segment_at_time(t_s)
            .map_or(self.period_s(), |s| s.len_s)
    }

    fn beat_at(&self, t_s: f64) -> f64 {
        match self.segment_at_time(t_s) {
            Some(s) => s.beat + (t_s - s.t_s) / s.len_s,
            None => (t_s - self.anchor_s) / self.period_s(),
        }
    }

    fn time_of(&self, beat: f64) -> f64 {
        let segs = &self.segments;
        match segs.iter().rev().find(|s| s.beat <= beat).or(segs.first()) {
            Some(s) => s.t_s + (beat - s.beat) * s.len_s,
            None => self.anchor_s + beat * self.period_s(),
        }
    }
}

/// A small fixed random sequence, so the cases are the same every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }
}

/// Tempo, anchor and markers like a library holds: none, one, several,
/// eight and more; spaced oddly, out of order, a hair apart, before the
/// anchor, doubled, not a number.
fn legacy_cases() -> Vec<(f64, f64, Vec<f64>)> {
    let mut rng = Lcg(0x5eed);
    let mut cases = vec![
        (120.0, 0.0, vec![4.1, 6.2]),
        (128.0, 0.005_832_434, vec![]),
        (
            174.0,
            1.25,
            vec![0.5, 1.250_000_1, 1.26, f64::NAN, 3.0, 3.0],
        ),
        (
            123.456,
            0.333,
            (1..=12).map(|k| 0.333 + f64::from(k) * 15.7).collect(),
        ),
    ];
    for case in 0..400 {
        let bpm = rng.range(60.0, 200.0);
        let anchor = rng.range(-0.4, 6.0);
        let count = case % 14;
        let mut markers: Vec<f64> = (0..count)
            .map(|_| anchor + rng.range(-5.0, 420.0))
            .collect();
        if case % 3 == 0 {
            // Near a beat of the grid, as markers placed by ear are.
            markers = (1..=count)
                .map(|k| anchor + 60.0 / bpm * (16.0 * f64::from(k) + rng.range(-0.2, 0.2)))
                .collect();
        }
        if case % 7 == 0 {
            markers.push(anchor + rng.range(0.0, 1e-5));
            markers.push(f64::INFINITY);
        }
        cases.push((bpm, anchor, markers));
    }
    cases
}

/// The same number: equal bits, a zero of either sign.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a == 0.0 && b == 0.0)
}

#[test]
fn old_grids_give_the_same_beat_times_bit_for_bit() {
    let mut multi = 0;
    for (bpm, anchor, markers) in legacy_cases() {
        let old = Reference::with_markers(bpm, anchor, &markers);
        let map = TempoMap::from_legacy(bpm, anchor, &markers).unwrap();
        let grid = Grid::new(bpm, anchor).with_markers(&markers);
        let case = format!("{bpm} {anchor} {markers:?}");
        multi += usize::from(old.segments.len() > 2);
        for k in -400..=4400 {
            let t = f64::from(k) * 0.1 + 0.000_37;
            assert!(same(map.beat_at(t), old.beat_at(t)), "beat at {t}: {case}");
            assert!(same(grid.beat_at(t), old.beat_at(t)), "beat at {t}: {case}");
            assert!(
                same(map.period_at(t), old.period_at(t)),
                "period at {t}: {case}"
            );
            assert!(
                same(grid.period_at(t), old.period_at(t)),
                "period at {t}: {case}"
            );
            let beat = f64::from(k) * 0.25;
            assert!(
                same(map.time_of(beat), old.time_of(beat)),
                "beat {beat}: {case}"
            );
            assert!(
                same(grid.time_of(beat), old.time_of(beat)),
                "beat {beat}: {case}"
            );
        }
    }
    assert!(multi > 100, "the cases cover marker grids: {multi}");
}

#[test]
fn a_one_tempo_map_counts_as_the_grid_held_by_value() {
    for (bpm, anchor, _) in legacy_cases() {
        let fixed = Grid::new(bpm, anchor);
        let shared = Grid::shared(TempoMap::constant(bpm, anchor).unwrap());
        assert!(shared.is_constant() && fixed.is_constant());
        assert_eq!(shared.to_map(), fixed.to_map());
        for k in -400..=4400 {
            let t = f64::from(k) * 0.1 + 0.000_37;
            assert!(same(shared.beat_at(t), fixed.beat_at(t)), "{bpm} {t}");
            assert!(same(shared.period_at(t), fixed.period_at(t)), "{bpm} {t}");
            assert!(same(shared.local_bpm(t), fixed.local_bpm(t)), "{bpm} {t}");
            let beat = f64::from(k) * 0.25;
            assert!(same(shared.time_of(beat), fixed.time_of(beat)), "{beat}");
        }
    }
}

#[test]
fn a_map_of_many_pins_counts_every_one() {
    let anchors = (0..40)
        .map(|k| Anchor {
            time_s: f64::from(k) * (8.0 - 0.01 * f64::from(k)),
            beat: i64::from(k) * 16,
        })
        .collect();
    let map = TempoMap::new(anchors, 120.0).unwrap();
    let grid = Grid::shared(map.clone());
    for a in map.anchors() {
        assert!((grid.beat_at(a.time_s) - a.beat as f64).abs() < 1e-9);
    }
    assert_eq!(grid.to_map(), Some(map));
}

#[test]
fn lookups_from_a_hint_give_the_same_bits() {
    let grid = Grid::new(120.0, 0.0).with_markers(&[4.1, 6.2, 9.0, 30.0]);
    let fixed = Grid::new(127.3, 0.2);
    let mut hint = 0;
    for k in -50..=500 {
        let t = f64::from(k) * 0.07;
        for g in [&grid, &fixed] {
            for h in [0, 1, 3, 9, hint] {
                assert_eq!(g.beat_near(t, h).to_bits(), g.beat_at(t).to_bits());
                assert_eq!(g.period_near(t, h).to_bits(), g.period_at(t).to_bits());
            }
        }
        hint = grid.stretch_near(t, hint);
    }
}

#[test]
fn a_single_pin_off_beat_zero_is_a_stretch_of_its_own() {
    let map = TempoMap::new(
        vec![Anchor {
            time_s: 2.0,
            beat: 6,
        }],
        120.0,
    )
    .unwrap();
    let grid = Grid::shared(map.clone());
    assert!(grid.is_constant());
    assert_eq!(grid.local_bpm(50.0), 120.0);
    assert!((grid.beat_at(0.0) - 2.0).abs() < 1e-12);
    assert_eq!(grid.to_map(), Some(map));
}

#[test]
fn the_local_tempo_is_the_stretch_tempo() {
    let grid = Grid::new(120.0, 0.0).with_markers(&[4.1, 6.2]);
    assert!(!grid.is_constant());
    assert!((grid.local_bpm(5.0) - 60.0 / 0.525).abs() < 1e-9);
    assert_eq!(Grid::new(127.5, 0.3).local_bpm(99.0), 127.5);
    // One tempo: beats span whole periods, as before.
    let one = Grid::new(128.0, 0.1);
    assert_eq!(one.span_s(10.0, 3.0), 3.0 * one.period_s());
    assert!((grid.span_s(3.9, 2.0) - (4.1 - 3.9 + (2.0 - 0.2 / 0.5125) * 0.525)).abs() < 1e-12);
}

#[test]
fn a_grid_with_a_tempo_jump_counts_each_side_at_its_own_tempo() {
    // 120 BPM to 16 s, a bar joining, 90 BPM from 18 s: a jump as the
    // beat grid analysis gives one.
    let pin = |time_s, beat| Anchor { time_s, beat };
    let map = TempoMap::new(
        vec![
            pin(0.0, 0),
            pin(16.0, 32),
            pin(18.0, 36),
            pin(18.0 + 64.0 * 60.0 / 90.0, 100),
        ],
        120.0,
    )
    .unwrap();
    let grid = Grid::shared(map);
    assert!((grid.local_bpm(8.0) - 120.0).abs() < 1e-9);
    assert!((grid.local_bpm(30.0) - 90.0).abs() < 1e-9);
    assert!(
        (grid.local_bpm(200.0) - 90.0).abs() < 1e-9,
        "runs on after the last pin"
    );
    // A loop or a beat jump of four beats spans four beats of the stretch.
    assert!((grid.span_s(4.0, 4.0) - 2.0).abs() < 1e-9);
    assert!((grid.span_s(30.0, 4.0) - 4.0 * 60.0 / 90.0).abs() < 1e-9);
    // The new tempo starts on a bar one.
    assert!((grid.beat_at(18.0) - 36.0).abs() < 1e-9);
}

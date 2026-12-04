//! Edits of a tempo map. Each gives a new map (`None` when the edit cannot
//! apply); a map of one pin changes as the single-tempo grid always did.

use super::{Anchor, Beats, TempoMap};

impl TempoMap {
    fn with_anchors(&self, anchors: Vec<Anchor>) -> Option<Self> {
        self.keeping_helpers(Self::new(anchors, self.bpm))
    }

    /// The stretch around `t_s` as the pair of pins that bound it: before
    /// the first pin the first stretch, after the last the last one.
    fn stretch_at(&self, t_s: f64) -> usize {
        self.stretch_of(self.anchor_index_at(t_s))
    }

    /// The tempo at `t_s` set to `bpm`. A single pin takes it as its
    /// tempo. Otherwise the stretch there takes it: its first pin stays,
    /// and every later pin moves with its end.
    pub fn with_bpm_at(&self, t_s: f64, bpm: f64) -> Option<Self> {
        if !(bpm.is_finite() && bpm > 0.0) {
            return None;
        }
        if self.is_constant() {
            return self.keeping_helpers(Self::new(self.anchors.clone(), bpm));
        }
        let j = self.stretch_at(t_s);
        let (a, b) = (self.anchors[j], self.anchors[j + 1]);
        let end_s = a.time_s + (b.beat - a.beat) as f64 * 60.0 / bpm;
        let shift = end_s - b.time_s;
        let anchors = self
            .anchors
            .iter()
            .enumerate()
            .map(|(k, &p)| Anchor {
                time_s: if k > j { p.time_s + shift } else { p.time_s },
                ..p
            })
            .collect();
        self.with_anchors(anchors)
    }

    /// Every beat count from the first pin multiplied by `factor` (2 or ½),
    /// rounded to whole beats; a single pin's tempo multiplied.
    pub fn with_beats_scaled(&self, factor: f64) -> Option<Self> {
        if self.is_constant() {
            return self.keeping_helpers(Self::new(self.anchors.clone(), self.bpm * factor));
        }
        let first = self.anchors[0].beat;
        let anchors = self
            .anchors
            .iter()
            .map(|&a| Anchor {
                beat: first + ((a.beat - first) as f64 * factor).round() as i64,
                ..a
            })
            .collect();
        self.keeping_helpers(Self::new(anchors, self.bpm * factor))
    }

    /// Pin `index` moved to `time_s`, between its neighbours.
    pub fn with_anchor_moved(&self, index: usize, time_s: f64) -> Option<Self> {
        let mut anchors = self.anchors.clone();
        anchors.get_mut(index)?.time_s = time_s;
        self.with_anchors(anchors)
    }

    /// The stretch around `t_s` moved by `shift_s`, both its pins (a
    /// single pin: the whole map). Its neighbours stretch to follow.
    pub fn with_stretch_shifted(&self, t_s: f64, shift_s: f64) -> Option<Self> {
        if self.is_constant() {
            return self.with_anchor_moved(0, self.anchors[0].time_s + shift_s);
        }
        let j = self.stretch_at(t_s);
        let anchors = self
            .anchors
            .iter()
            .enumerate()
            .map(|(k, &a)| Anchor {
                time_s: if k == j || k == j + 1 {
                    a.time_s + shift_s
                } else {
                    a.time_s
                },
                ..a
            })
            .collect();
        self.with_anchors(anchors)
    }

    /// A new pin at `time_s` on the beat nearest it there; the tempo may
    /// change from it on. `None` when that beat already has a pin.
    pub fn with_marker_at(&self, time_s: f64) -> Option<Self> {
        let beat = self.beat_at(time_s).round() as i64;
        let mut anchors = self.anchors.clone();
        let at = anchors.partition_point(|a| a.time_s < time_s);
        anchors.insert(at, Anchor { time_s, beat });
        self.with_anchors(anchors)
    }

    /// Pin `index` taken away; the last one stays, with the tempo it had.
    pub fn without_anchor(&self, index: usize) -> Option<Self> {
        if self.is_constant() || index >= self.anchors.len() {
            return None;
        }
        let mut anchors = self.anchors.clone();
        anchors.remove(index);
        let bpm = if anchors.len() == 1 {
            60.0 / self.period_at(anchors[0].time_s)
        } else {
            self.bpm
        };
        self.keeping_helpers(Self::new(anchors, bpm))
    }

    /// A new tempo and first pin (beat 0), as an analysis gives them; the
    /// later pins stay as tempo markers, counted again on the new tempo as
    /// earlier versions counted them.
    pub fn retimed(&self, bpm: f64, anchor_s: f64) -> Option<Self> {
        let markers: Vec<f64> = self.anchors[1..].iter().map(|a| a.time_s).collect();
        self.keeping_helpers(Self::from_legacy(bpm, anchor_s, &markers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pins: &[(f64, i64)], bpm: f64) -> TempoMap {
        let anchors = pins
            .iter()
            .map(|&(time_s, beat)| Anchor { time_s, beat })
            .collect();
        TempoMap::new(anchors, bpm).unwrap()
    }

    /// 120 BPM for 16 beats, then 128.
    fn steps() -> TempoMap {
        map(&[(0.0, 0), (8.0, 16), (15.5, 32)], 120.0)
    }

    #[test]
    fn a_single_pin_takes_the_tempo_and_moves_as_the_old_grid() {
        let one = TempoMap::constant(128.0, 0.5).unwrap();
        let faster = one.with_bpm_at(30.0, 130.0).unwrap();
        assert_eq!((faster.bpm(), faster.anchors()[0].time_s), (130.0, 0.5));
        assert_eq!(one.with_beats_scaled(2.0).unwrap().bpm(), 256.0);
        assert_eq!(one.with_beats_scaled(0.5).unwrap().bpm(), 64.0);
        let moved = one.with_stretch_shifted(99.0, -0.02).unwrap();
        assert_eq!(moved.anchors()[0].time_s, 0.5 + -0.02);
        assert_eq!(one.with_bpm_at(0.0, 0.0), None);
        assert_eq!(one.without_anchor(0), None);
    }

    #[test]
    fn a_stretch_takes_a_tempo_and_the_pins_after_it_follow() {
        let m = steps().with_bpm_at(10.0, 125.0).unwrap();
        let p = m.anchors();
        assert_eq!(
            (p[0].time_s, p[1].time_s),
            (0.0, 8.0),
            "the stretch before stays"
        );
        assert!((p[2].time_s - (8.0 + 16.0 * 60.0 / 125.0)).abs() < 1e-12);
        assert!((m.local_bpm(10.0) - 125.0).abs() < 1e-9);
        assert!((m.local_bpm(4.0) - 120.0).abs() < 1e-9);
        // After the last pin the last stretch is the one that changes.
        let tail = steps().with_bpm_at(99.0, 130.0).unwrap();
        assert!((tail.local_bpm(99.0) - 130.0).abs() < 1e-9);
        assert_eq!(tail.anchors()[1].time_s, 8.0);
    }

    #[test]
    fn doubling_counts_twice_the_beats_between_the_pins() {
        let m = steps().with_beats_scaled(2.0).unwrap();
        let beats: Vec<i64> = m.anchors().iter().map(|a| a.beat).collect();
        assert_eq!(beats, [0, 32, 64]);
        assert!((m.local_bpm(4.0) - 240.0).abs() < 1e-9);
        let half = m.with_beats_scaled(0.5).unwrap();
        assert_eq!(half.anchors(), steps().anchors());
        // Pins one beat apart cannot be halved.
        let tight = map(&[(0.0, 0), (0.5, 1), (1.0, 2)], 120.0);
        assert_eq!(tight.with_beats_scaled(0.5), None);
    }

    #[test]
    fn a_stretch_shifts_with_both_its_pins() {
        let m = steps().with_stretch_shifted(10.0, 0.05).unwrap();
        let times: Vec<f64> = m.anchors().iter().map(|a| a.time_s).collect();
        assert_eq!(times, [0.0, 8.0 + 0.05, 15.5 + 0.05]);
        assert!((m.beat_at(10.05) - steps().beat_at(10.0)).abs() < 1e-12);
        // Before the first pin: the first stretch.
        let early = steps().with_stretch_shifted(-1.0, 0.01).unwrap();
        assert_eq!(early.anchors()[0].time_s, 0.01);
        assert_eq!(early.anchors()[2].time_s, 15.5);
        // Not past a neighbour.
        assert_eq!(steps().with_stretch_shifted(10.0, -8.5), None);
    }

    #[test]
    fn markers_go_on_the_nearest_beat_and_come_off() {
        let m = steps().with_marker_at(20.1).unwrap();
        assert_eq!(m.anchors().len(), 4);
        assert_eq!(
            m.anchors()[3],
            Anchor {
                time_s: 20.1,
                beat: 42
            }
        );
        assert_eq!(steps().with_marker_at(8.01), None, "beat 16 has its pin");
        let before = steps().with_marker_at(-1.0).unwrap();
        assert_eq!(before.anchors()[0].beat, -2);
        assert_eq!(m.without_anchor(3).unwrap(), steps());
        let one = map(&[(0.0, 0), (8.0, 16)], 99.0).without_anchor(1).unwrap();
        assert!(one.is_constant());
        assert!((one.bpm() - 120.0).abs() < 1e-12);
        assert!(m.with_anchor_moved(1, 7.9).is_some());
        assert_eq!(m.with_anchor_moved(1, 15.6), None, "past the next pin");
    }

    #[test]
    fn a_new_tempo_counts_the_markers_again() {
        let m = steps().retimed(121.0, 0.1).unwrap();
        assert_eq!(
            m.anchors()[0],
            Anchor {
                time_s: 0.1,
                beat: 0
            }
        );
        assert_eq!(m.anchors().len(), 3);
        assert_eq!(m, TempoMap::from_legacy(121.0, 0.1, &[8.0, 15.5]).unwrap());
        let one = TempoMap::constant(120.0, 0.3).unwrap();
        assert_eq!(one.retimed(126.0, 0.2), TempoMap::constant(126.0, 0.2));
    }
}

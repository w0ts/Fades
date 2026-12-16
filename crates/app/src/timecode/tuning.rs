//! How every DVS deck reads its record, as Preferences' DVS page sets it
//! and the settings keep it: how long a knock is bridged, how long without
//! the code is a lifted needle, how far a dropped needle must land to be
//! followed, and one Smoothing slider for the speed's averages. The
//! defaults are the engine's own (`fades_engine::timecode::Tuning`), so a
//! deck at the defaults behaves as before.

use fades_engine::timecode::Tuning;
use serde::{Deserialize, Serialize};

/// The knock tolerance's range, in seconds.
pub const KNOCK_HOLD_S: (f64, f64) = (0.0, 1.5);
/// The needle lift's range, in seconds.
pub const NEEDLE_LIFT_S: (f64, f64) = (0.1, 1.0);
/// The needle drop distance's range, in seconds of record.
pub const NEEDLE_MOVE_S: (f64, f64) = (0.5, 5.0);
/// At either end of the Smoothing slider the speed's averages take this
/// many times shorter (response) or longer (smoothing) than in the middle.
const SMOOTHING_SPAN: f64 = 3.0;

/// The tuning as saved: every deck's.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DvsTuning {
    /// How long a knock is bridged at the last speed, in seconds.
    pub knock_hold_s: f64,
    /// How long without the code counts as the needle lifted, in seconds.
    pub needle_lift_s: f64,
    /// How far (seconds of record) from the deck's place a lifted needle
    /// must land for the deck to jump there.
    pub needle_move_s: f64,
    /// 0: the quickest response; 1: the smoothest speed; 0.5: the default.
    pub smoothing: f64,
}

impl Default for DvsTuning {
    fn default() -> Self {
        let t = Tuning::default();
        Self {
            knock_hold_s: t.knock_hold_s,
            needle_lift_s: t.needle_lift_s,
            needle_move_s: t.needle_move_s,
            smoothing: 0.5,
        }
    }
}

/// `v` within `(lo, hi)`; not a number reads as `default`.
fn within(v: f64, (lo, hi): (f64, f64), default: f64) -> f64 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        default
    }
}

impl DvsTuning {
    /// What the engine's policy gets: each value within its range; the
    /// Smoothing slider scales both speed averages alike, by 1 in its
    /// middle (the defaults exactly), down to a third and up to three
    /// times at its ends.
    pub fn engine(&self) -> Tuning {
        let d = Self::default();
        let base = Tuning::default();
        let smoothing = within(self.smoothing, (0.0, 1.0), d.smoothing);
        let scale = SMOOTHING_SPAN.powf(2.0 * smoothing - 1.0);
        Tuning {
            knock_hold_s: within(self.knock_hold_s, KNOCK_HOLD_S, d.knock_hold_s),
            needle_lift_s: within(self.needle_lift_s, NEEDLE_LIFT_S, d.needle_lift_s),
            needle_move_s: within(self.needle_move_s, NEEDLE_MOVE_S, d.needle_move_s),
            slow_s: base.slow_s * scale,
            fast_s: base.fast_s * scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(t: &Tuning) -> [u64; 5] {
        [
            t.knock_hold_s.to_bits(),
            t.needle_lift_s.to_bits(),
            t.needle_move_s.to_bits(),
            t.slow_s.to_bits(),
            t.fast_s.to_bits(),
        ]
    }

    #[test]
    fn the_defaults_give_the_engine_s_own_times_bit_for_bit() {
        assert_eq!(
            bits(&DvsTuning::default().engine()),
            bits(&Tuning::default())
        );
    }

    #[test]
    fn smoothing_scales_both_averages_from_a_third_to_three_times() {
        let base = Tuning::default();
        let at = |smoothing| {
            DvsTuning {
                smoothing,
                ..DvsTuning::default()
            }
            .engine()
        };
        let quick = at(0.0);
        let smooth = at(1.0);
        assert!((quick.slow_s - base.slow_s / 3.0).abs() < 1e-12);
        assert!((quick.fast_s - base.fast_s / 3.0).abs() < 1e-12);
        assert!((smooth.slow_s - base.slow_s * 3.0).abs() < 1e-12);
        assert!((smooth.fast_s - base.fast_s * 3.0).abs() < 1e-12);
        assert!(at(0.25).slow_s < base.slow_s && at(0.75).slow_s > base.slow_s);
        // Out of range or not a number: the nearest end, or the default.
        assert_eq!(at(7.0).slow_s, smooth.slow_s);
        assert_eq!(bits(&at(f64::NAN)), bits(&base));
    }

    #[test]
    fn each_time_stays_within_its_range() {
        let t = DvsTuning {
            knock_hold_s: -1.0,
            needle_lift_s: 9.0,
            needle_move_s: f64::INFINITY,
            smoothing: 0.5,
        }
        .engine();
        assert_eq!(t.knock_hold_s, KNOCK_HOLD_S.0);
        assert_eq!(t.needle_lift_s, NEEDLE_LIFT_S.1);
        assert_eq!(t.needle_move_s, DvsTuning::default().needle_move_s);
    }

    #[test]
    fn the_tuning_reads_field_by_field() {
        let t: DvsTuning = super::super::tolerant(
            serde_json::from_str(r#"{"knock_hold_s": 0.8, "needle_lift_s": "long"}"#).unwrap(),
        );
        assert_eq!(t.knock_hold_s, 0.8);
        assert_eq!(t.needle_lift_s, DvsTuning::default().needle_lift_s);
    }
}

//! How every timecode deck reads its record: the times the policy
//! (`policy`) works with, one set for every deck. The defaults are the
//! policy's own constants, so a deck at the defaults behaves exactly as
//! before they could be tuned.

use super::policy::{FAST_S, NEEDLE_LIFT_S, NEEDLE_MOVE_S, SLOW_S};

/// How long a knock on the deck (the code shaken off for a moment while
/// the record plays on) is bridged at the last speed, by default.
pub const KNOCK_HOLD_S: f64 = 0.5;

/// The policy's tunable times.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// How long a knock is bridged at the last speed.
    pub knock_hold_s: f64,
    /// How long without the code counts as the needle lifted.
    pub needle_lift_s: f64,
    /// How far (seconds of record) a lifted needle must come down from
    /// where it left for the deck to follow it.
    pub needle_move_s: f64,
    /// The speed's slow average, which a steady platter is held to.
    pub slow_s: f64,
    /// The speed's fast average, which a hand's move is told from.
    pub fast_s: f64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            knock_hold_s: KNOCK_HOLD_S,
            needle_lift_s: NEEDLE_LIFT_S,
            needle_move_s: NEEDLE_MOVE_S,
            slow_s: SLOW_S,
            fast_s: FAST_S,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_policy_s_constants_bit_for_bit() {
        let t = Tuning::default();
        assert_eq!(t.needle_lift_s.to_bits(), 0.3f64.to_bits());
        assert_eq!(t.needle_move_s.to_bits(), 2.0f64.to_bits());
        assert_eq!(t.slow_s.to_bits(), 0.03f64.to_bits());
        assert_eq!(t.fast_s.to_bits(), 0.01f64.to_bits());
        assert_eq!(t.knock_hold_s.to_bits(), 0.5f64.to_bits());
    }
}

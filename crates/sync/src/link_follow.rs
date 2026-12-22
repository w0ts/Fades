//! How the clock follows the Link session's beat phase while no deck here
//! leads it.
//!
//! The session's phase is read at the time each block is heard, which
//! jitters with the audio callback, and the audio clock and the host clock
//! drift apart a little: the clock is now just behind the session, now
//! just ahead. The gap is always taken as the nearest one, −0.5 … 0.5 of a
//! beat, so a clock a hair ahead as the session's phase wraps never reads
//! as almost a whole beat behind. Behind, the clock steps forward onto the
//! session at once. Ahead, it gives back a share of the gap each pass: the
//! largest step back stays well under a beat's sixteenth, which a box
//! playing to the clock takes as a nudge within its run.

use fades_deck::wrap_phase;

/// Gaps this small (beats) leave the clock where it is.
const SAME: f64 = 1e-4;
/// The share of the gap a clock ahead of the session gives back on a pass.
const PULL_BACK: f64 = 1.0 / 16.0;

/// The beats the clock moves by to follow the session's `phase` (a
/// fraction of a beat) from `clock_beat`: the whole gap forward, a share
/// of it back; `None` while it is there.
pub fn link_step(clock_beat: f64, phase: f64) -> Option<f64> {
    // −0.5 … 0.5, half a beat counting as behind.
    let gap = -wrap_phase(clock_beat - phase);
    if gap > SAME {
        Some(gap)
    } else if gap < -SAME {
        Some(gap * PULL_BACK)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_behind_steps_forward_onto_the_session() {
        let step = |clock, phase| link_step(clock, phase).unwrap();
        assert!((step(0.0, 0.25) - 0.25).abs() < 1e-12);
        assert!((step(7.9, 0.95) - 0.05).abs() < 1e-9);
        assert!((step(3.0, 0.5) - 0.5).abs() < 1e-12, "half a beat: behind");
    }

    #[test]
    fn a_clock_a_hair_ahead_as_the_phase_wraps_is_ahead_not_a_beat_behind() {
        // The session at 0.9996, the clock at the next beat's 0.0000.
        let step = link_step(16.0, 0.9996).unwrap();
        assert!(step < 0.0 && step > -1e-4, "{step}");
    }

    #[test]
    fn a_clock_ahead_gives_back_a_share_never_more_than_a_nudge() {
        assert!((link_step(0.25, 0.2).unwrap() + 0.05 / 16.0).abs() < 1e-12);
        for k in 0..1_000 {
            let clock = f64::from(k) * 0.001_37;
            let step = link_step(clock, 0.6).unwrap_or(0.0);
            assert!(step > -1.0 / 16.0 && step <= 0.5, "{clock}: {step}");
        }
    }

    #[test]
    fn a_tiny_gap_leaves_the_clock_alone() {
        assert_eq!(link_step(2.0, 0.000_05), None);
        assert_eq!(link_step(2.000_05, 0.0), None);
    }
}

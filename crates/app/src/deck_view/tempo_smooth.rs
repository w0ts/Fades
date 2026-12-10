//! The tempo a DVS deck shows. The record's speed wobbles a little all the
//! time, so the readout follows it through a short lag: steady enough to
//! read, quick enough to follow a pitch move. Display only: the deck
//! itself plays at the true tempo.

/// The lag's time constant, in seconds: a step shows 63 % after this long.
pub(super) const LAG_S: f64 = 0.35;
/// A change this big (a new track, a drop of the needle) shows at once.
const SNAP: f64 = 0.15;

/// The tempo (1 is normal) to show now: `shown` moved towards `target` over
/// `dt` seconds. No earlier value, or a big change, shows `target`.
pub(super) fn follow(shown: Option<f64>, target: f64, dt: f64) -> f64 {
    match shown {
        Some(s) if (target - s).abs() <= SNAP => {
            s + (target - s) * (1.0 - (-dt.max(0.0) / LAG_S).exp())
        }
        _ => target,
    }
}

/// How a deck's tempo fader behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FaderRule {
    /// It shows the deck's tempo (set by sync or by a record), and the
    /// hand cannot move it.
    pub follows: bool,
    /// What it shows goes through the lag: a record's wobble is in it.
    pub smooth: bool,
}

/// The fader of a deck that follows the sync master (`follower`), whose
/// own record sets its tempo (`record`), or whose master is a DVS deck
/// (`master_dvs`).
pub(super) fn fader_rule(follower: bool, record: bool, master_dvs: bool) -> FaderRule {
    FaderRule {
        follows: follower || record,
        smooth: record || (follower && master_dvs),
    }
}

/// Whether the shown tempo still has to reach its target (the frame asks
/// for another one while it does).
pub(super) fn settling(shown: f64, target: f64) -> bool {
    (target - shown).abs() > 0.000_05
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_value_and_a_big_change_show_at_once() {
        assert_eq!(follow(None, 1.08, 0.016), 1.08);
        assert_eq!(follow(Some(1.0), 1.5, 0.016), 1.5, "a drop of the needle");
    }

    #[test]
    fn a_wobble_is_smoothed_to_a_fraction_of_its_size() {
        let mut shown = Some(1.0);
        let mut seen = Vec::new();
        for frame in 0..120 {
            let wobble = if frame % 2 == 0 { 0.01 } else { -0.01 };
            let now = follow(shown, 1.0 + wobble, 1.0 / 60.0);
            seen.push(now);
            shown = Some(now);
        }
        let spread = seen.iter().copied().fold(f64::MIN, f64::max)
            - seen.iter().copied().fold(f64::MAX, f64::min);
        assert!(spread < 0.003, "a 2 % wobble shows as {spread}");
    }

    #[test]
    fn a_pitch_move_is_followed_in_about_a_second() {
        let mut shown = Some(1.0);
        for _ in 0..60 {
            shown = Some(follow(shown, 1.05, 1.0 / 60.0));
        }
        let s = shown.expect("a value");
        assert!((s - 1.05).abs() < 0.003, "after a second: {s}");
        assert!(s < 1.05, "never past the target");
    }

    #[test]
    fn the_fader_follows_a_record_or_the_master_and_smooths_a_record_s_wobble() {
        let rule = |f, r, m| {
            let FaderRule { follows, smooth } = fader_rule(f, r, m);
            (follows, smooth)
        };
        assert_eq!(rule(false, false, false), (false, false), "the hand's");
        assert_eq!(
            rule(false, false, true),
            (false, false),
            "leads: the hand's"
        );
        assert_eq!(rule(true, false, false), (true, false), "a track master");
        assert_eq!(rule(true, false, true), (true, true), "a DVS master");
        assert_eq!(rule(false, true, false), (true, true), "its own record");
        assert_eq!(rule(true, true, true), (true, true));
    }

    #[test]
    fn it_settles_and_then_asks_for_no_more_frames() {
        assert!(settling(1.0, 1.01));
        assert!(!settling(1.01, 1.01));
    }

    #[test]
    fn a_slow_frame_does_not_overshoot() {
        let s = follow(Some(1.0), 1.1, 5.0);
        assert!(s <= 1.1 && s > 1.09, "{s}");
    }
}

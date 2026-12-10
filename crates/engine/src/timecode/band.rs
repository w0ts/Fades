//! The sync margin of a timecode deck: inside it the platter's wobble is
//! ignored and sync holds the deck on the clock; a deliberate push beyond
//! it bends the deck by the hand's amount; back inside, sync holds again
//! (the new phase kept). A pure function, one block at a time.
//!
//! - The **anchor** is the platter's own steady speed: set once the platter
//!   has been steady for half a second, then following the speed slowly
//!   while inside (so a slow wander never reaches the edge, while a push
//!   of tens of milliseconds is far faster than the follower).
//! - The speed compared is the decoder's pitch averaged over 50 ms.
//! - After a start the band is wider and narrows over the settle time.
//! - A new steady speed outside (the pitch fader moved) becomes the anchor
//!   after two seconds: the deck stays on the clock.

/// The margin's numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margin {
    /// Leaving the band: a share of the anchor.
    pub out: f64,
    /// Back inside: a share of the anchor (under `out`).
    pub inside: f64,
    /// The band right after a start.
    pub start: f64,
    /// How long the band takes to narrow from `start` to `out`, seconds.
    pub settle_s: f64,
}

impl Default for Margin {
    fn default() -> Self {
        // Measured on the User's turntable (recordings 02 and 03, both
        // sides of the record, 45 rpm, about 20 minutes of steady play;
        // tests/timecode_margin.rs): the 50 ms speed against the band's
        // anchor stays within 0.70 % and 0.79 % at the 99.9th percentile
        // (0.23 % at the 99th). `out` is 1.5 times the larger, `inside`
        // half of it. Not yet compared with deliberate moves (no recording
        // of them).
        Margin {
            out: 0.012,
            inside: 0.006,
            start: 0.03,
            settle_s: 3.0,
        }
    }
}

/// Averaging time of the speed the band compares, seconds.
const AVERAGE_S: f64 = 0.05;
/// The platter is steady for an anchor within this share...
const STEADY: f64 = 0.01;
/// ...for this long.
const STEADY_S: f64 = 0.5;
/// The anchor follows the speed inside the band with this time constant.
const ANCHOR_S: f64 = 10.0;
/// Outside for this long: follow.
const FOLLOW_AFTER_S: f64 = 0.02;
/// Back inside for this long: hold.
const HOLD_AFTER_S: f64 = 0.15;
/// Steady outside for this long: a new anchor.
const REANCHOR_S: f64 = 2.0;
/// The time constant of the slower average that tells a new steady speed.
const SETTLED_S: f64 = 0.5;

/// What the band says about the deck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Sync owns the deck: the clock's tempo and phase.
    Hold,
    /// The platter leads: the deck's tempo bent by this factor.
    Follow(f64),
}

/// The band's state between blocks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Band {
    started: bool,
    average: f64,
    settled: f64,
    anchor: Option<f64>,
    steady_s: f64,
    since_anchor_s: f64,
    outside_s: f64,
    inside_s: f64,
    settled_s: f64,
    following: bool,
}

impl Band {
    /// A deliberate move is being followed.
    pub fn following(&self) -> bool {
        self.following
    }

    /// The anchor, once set.
    pub fn anchor(&self) -> Option<f64> {
        self.anchor
    }

    /// How far the 50 ms speed is from the anchor, as a share of it.
    pub fn deviation(&self) -> Option<f64> {
        self.anchor.map(|a| self.average / a - 1.0)
    }
}

fn toward(value: f64, target: f64, dt: f64, tau: f64) -> f64 {
    value + (target - value) * (dt / (tau + dt))
}

/// The band after a block of `dt` seconds at `speed`.
#[must_use]
pub fn band(b: Band, speed: f64, dt: f64, m: &Margin) -> (Band, Verdict) {
    let mut b = b;
    if !b.started {
        (b.average, b.settled, b.started) = (speed, speed, true);
    }
    b.average = toward(b.average, speed, dt, AVERAGE_S);
    b.settled = toward(b.settled, b.average, dt, SETTLED_S);
    let Some(anchor) = b.anchor else {
        let steady = (speed / b.average - 1.0).abs() < STEADY;
        b.steady_s = if steady { b.steady_s + dt } else { 0.0 };
        if b.steady_s >= STEADY_S {
            b.anchor = Some(b.average);
            b.since_anchor_s = 0.0;
        }
        return (b, Verdict::Hold);
    };
    b.since_anchor_s += dt;
    let narrowing = (1.0 - b.since_anchor_s / m.settle_s.max(f64::EPSILON)).max(0.0);
    let out = m.out + (m.start - m.out).max(0.0) * narrowing;
    let deviation = (b.average / anchor - 1.0).abs();
    if b.following {
        b.inside_s = if deviation < m.inside {
            b.inside_s + dt
        } else {
            0.0
        };
        let settled = (b.average / b.settled - 1.0).abs() < m.inside;
        b.settled_s = if settled { b.settled_s + dt } else { 0.0 };
        if b.inside_s >= HOLD_AFTER_S {
            b.following = false;
        } else if b.settled_s >= REANCHOR_S {
            // Decision 4: the new speed is the anchor; the deck stays on
            // the clock.
            b.anchor = Some(b.average);
            b.following = false;
        }
    } else {
        b.outside_s = if deviation > out {
            b.outside_s + dt
        } else {
            0.0
        };
        if b.outside_s >= FOLLOW_AFTER_S {
            b.following = true;
            (b.inside_s, b.settled_s) = (0.0, 0.0);
        } else {
            b.anchor = Some(toward(anchor, b.average, dt, ANCHOR_S));
        }
    }
    let verdict = match b.anchor {
        Some(anchor) if b.following => Verdict::Follow(b.average / anchor),
        _ => Verdict::Hold,
    };
    if !b.following {
        b.outside_s = b.outside_s.min(FOLLOW_AFTER_S);
    }
    (b, verdict)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const DT: f64 = 256.0 / 48_000.0;

    /// A turntable at `base`, with wow (0.5 Hz, 0.1 %), flutter (8 Hz,
    /// 0.05 %) and a start transient of 2 % that dies in about a second.
    fn platter(base: f64, t: f64) -> f64 {
        let wow = 0.001 * (TAU * 0.5 * t).sin();
        let flutter = 0.0005 * (TAU * 8.0 * t).sin();
        let start = -0.02 * (-t / 0.3).exp();
        base * (1.0 + wow + flutter + start)
    }

    /// Runs `speed(t)` for `seconds`; the verdicts.
    fn run(b: &mut Band, from: f64, seconds: f64, speed: impl Fn(f64) -> f64) -> Vec<Verdict> {
        let m = Margin::default();
        let blocks = (seconds / DT) as usize;
        (0..blocks)
            .map(|i| {
                let t = from + i as f64 * DT;
                let verdict;
                (*b, verdict) = band(*b, speed(t), DT, &m);
                verdict
            })
            .collect()
    }

    #[test]
    fn wow_flutter_and_the_start_are_held() {
        let mut b = Band::default();
        let verdicts = run(&mut b, 0.0, 300.0, |t| platter(1.0, t));
        assert!(
            verdicts.iter().all(|v| *v == Verdict::Hold),
            "a push was seen"
        );
        assert!((b.anchor().unwrap() - 1.0).abs() < 0.002);
    }

    #[test]
    fn a_held_synced_deck_does_not_drift() {
        // Held: the deck plays at the clock's tempo, so its beat moves by
        // the clock alone; the drift is the time spent following.
        let mut b = Band::default();
        let verdicts = run(&mut b, 0.0, 300.0, |t| platter(1.0, t));
        let drift: f64 = verdicts
            .iter()
            .map(|v| match v {
                Verdict::Hold => 0.0,
                Verdict::Follow(bend) => (bend - 1.0) * DT,
            })
            .sum();
        assert!(drift.abs() < 0.001, "{drift} s");
    }

    #[test]
    fn a_push_is_followed_and_then_held_again() {
        let mut b = Band::default();
        run(&mut b, 0.0, 10.0, |t| platter(1.0, t));
        // +5 % for 0.8 s.
        let pushed = run(&mut b, 10.0, 0.8, |t| platter(1.05, t));
        let followed: f64 = pushed
            .iter()
            .map(|v| match v {
                Verdict::Follow(bend) => (bend - 1.0) * DT,
                Verdict::Hold => 0.0,
            })
            .sum();
        // The deck moved by most of the push (5 % of 0.8 s = 40 ms).
        assert!(followed > 0.03, "{followed}");
        let after = run(&mut b, 10.8, 1.0, |t| platter(1.0, t));
        assert_eq!(*after.last().unwrap(), Verdict::Hold);
        assert!((b.anchor().unwrap() - 1.0).abs() < 0.002);
    }

    #[test]
    fn a_new_steady_speed_becomes_the_anchor() {
        let mut b = Band::default();
        run(&mut b, 0.0, 10.0, |t| platter(1.0, t));
        // The pitch fader to +4 %, left there.
        let moved = run(&mut b, 10.0, 4.0, |t| platter(1.04, t));
        assert!(moved.iter().any(|v| matches!(v, Verdict::Follow(_))));
        assert_eq!(*moved.last().unwrap(), Verdict::Hold);
        assert!((b.anchor().unwrap() - 1.04).abs() < 0.003);
    }
}

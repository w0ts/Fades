//! The tempo a master deck driven by a record gives the clock: the tempo it
//! plays at, but not its slowing down when the record is stopped, which the
//! synced decks would follow and then stay at.

/// This far under its steady tempo, the record is being stopped.
const BRAKING: f64 = 0.04;
/// The steady tempo follows the played one with this time constant,
/// seconds: slow enough that a stopping motor's slide shows.
const STEADY_S: f64 = 1.0;
/// Back on a tempo (the old one or another pitch): within this share of its
/// own average...
const SETTLED: f64 = 0.01;
/// ...with this time constant...
const SETTLING_S: f64 = 0.1;
/// ...for this long.
const SETTLED_AFTER_S: f64 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RecordLead {
    /// The deck's tempo without a slide; `None` before it led.
    steady: Option<f64>,
    average: f64,
    settled_s: f64,
    /// The record is being stopped, or was and has not settled again.
    braking: bool,
}

impl RecordLead {
    pub fn braking(&self) -> bool {
        self.braking
    }

    /// The tempo the clock takes from a deck playing at `tempo`.
    pub fn clock_tempo(&self, tempo: f64) -> f64 {
        self.steady.filter(|_| self.braking).unwrap_or(tempo)
    }

    /// After `dt` seconds at `tempo`; `held`: the record is under the hand
    /// (or stopping), the tempo is not its speed.
    #[must_use]
    pub fn step(self, tempo: f64, held: bool, dt: f64) -> Self {
        let Some(steady) = self.steady else {
            return Self {
                steady: Some(tempo),
                average: tempo,
                ..Self::default()
            };
        };
        if held {
            return Self {
                braking: true,
                settled_s: 0.0,
                average: tempo,
                ..self
            };
        }
        let average = toward(self.average, tempo, dt, SETTLING_S);
        if !self.braking {
            return if tempo < steady * (1.0 - BRAKING) {
                Self {
                    braking: true,
                    settled_s: 0.0,
                    average,
                    ..self
                }
            } else {
                Self {
                    steady: Some(toward(steady, tempo, dt, STEADY_S)),
                    average,
                    ..self
                }
            };
        }
        let settled = (tempo / average - 1.0).abs() < SETTLED;
        let settled_s = if settled { self.settled_s + dt } else { 0.0 };
        if settled_s >= SETTLED_AFTER_S {
            return Self {
                steady: Some(tempo),
                average,
                ..Self::default()
            };
        }
        Self {
            average,
            settled_s,
            ..self
        }
    }
}

/// `value` moved toward `target` by a first-order step of `dt` with time
/// constant `tau`.
fn toward(value: f64, target: f64, dt: f64, tau: f64) -> f64 {
    value + (target - value) * (dt / (tau + dt))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.005;

    fn run(from: RecordLead, seconds: f64, tempo: impl Fn(f64) -> f64) -> RecordLead {
        let steps = (seconds / DT).round() as usize;
        (0..steps).fold(from, |lead, i| lead.step(tempo(i as f64 * DT), false, DT))
    }

    #[test]
    fn a_turntable_s_wobble_passes_through() {
        let mut lead = RecordLead::default();
        for i in 0..2000 {
            let tempo = 0.95 * (1.0 + 0.007 * (f64::from(i) * 0.05).sin());
            lead = lead.step(tempo, false, DT);
            assert!(!lead.braking());
            assert!((lead.clock_tempo(tempo) - tempo).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn a_stopping_record_leaves_the_clock_near_its_steady_tempo() {
        for stop_s in [0.3, 1.0, 3.0] {
            let steady = run(RecordLead::default(), 2.0, |_| 1.0);
            let slowed = run(steady, stop_s * 0.5, |t| 1.0 - t / stop_s);
            assert!(slowed.braking(), "{stop_s} s");
            let clock = slowed.clock_tempo(0.5);
            assert!((0.97..=1.0).contains(&clock), "{stop_s} s: {clock}");
        }
    }

    #[test]
    fn a_new_pitch_is_taken_once_it_is_steady() {
        let steady = run(RecordLead::default(), 2.0, |_| 1.0);
        let moved = run(steady, 1.0, |t| (1.0 - t / 2.5).max(0.92));
        assert!(!moved.braking());
        assert!((moved.clock_tempo(0.92) - 0.92).abs() < f64::EPSILON);
        // Pushed up: at once.
        let up = steady.step(1.06, false, DT);
        assert!((up.clock_tempo(1.06) - 1.06).abs() < f64::EPSILON);
    }

    #[test]
    fn a_record_under_the_hand_keeps_the_clock() {
        let steady = run(RecordLead::default(), 2.0, |_| 1.0);
        let held = steady.step(0.96, true, DT);
        assert!((held.clock_tempo(0.96) - 1.0).abs() < 1e-6);
    }
}

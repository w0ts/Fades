//! How steady a timecode record's speed is: the spread of the speed the
//! decoder reads over the last seconds, once a slow, even change (the
//! platter's pitch fader moving) is taken out. A steady turntable reads a
//! few hundredths of a percent; a worn belt or a warped record, tenths.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The span the spread is taken over.
pub(crate) const WINDOW: Duration = Duration::from_secs(2);
/// A spread (in percent of the speed) at or above this reads as not steady
/// at all.
pub(crate) const WOBBLE_BAD: f64 = 1.0;
/// Fewer readings than this say nothing yet.
const MIN_SAMPLES: usize = 10;
/// At or above this share, steady; at or above [`WOBBLY`], wobbly; under,
/// bad.
const STEADY: f64 = 0.9;
const WOBBLY: f64 = 0.6;

/// The record's steadiness over the window.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stability {
    /// The speed's spread, in percent (its standard deviation around the
    /// even change).
    pub wobble: f64,
    /// 1 steady, 0 a spread of [`WOBBLE_BAD`] or more.
    pub steady: f64,
}

/// How a steadiness reads, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grade {
    Steady,
    Wobbly,
    Bad,
}

impl Stability {
    pub(crate) fn grade(self) -> Grade {
        if self.steady >= STEADY {
            Grade::Steady
        } else if self.steady >= WOBBLY {
            Grade::Wobbly
        } else {
            Grade::Bad
        }
    }
}

/// The steadiness of `samples` (seconds, speed with 1 normal), or `None`
/// with too few readings. A straight line through them (least squares) is
/// taken out first, so a fader move is not a wobble.
pub(crate) fn stability(samples: &[(f64, f64)]) -> Option<Stability> {
    let points: Vec<(f64, f64)> = samples
        .iter()
        .filter(|(t, p)| t.is_finite() && p.is_finite())
        .map(|&(t, p)| (t, p * 100.0))
        .collect();
    if points.len() < MIN_SAMPLES {
        return None;
    }
    let n = points.len() as f64;
    let mean_t = points.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_p = points.iter().map(|p| p.1).sum::<f64>() / n;
    let var_t = points.iter().map(|p| (p.0 - mean_t).powi(2)).sum::<f64>();
    let cov = points
        .iter()
        .map(|p| (p.0 - mean_t) * (p.1 - mean_p))
        .sum::<f64>();
    let slope = if var_t > f64::EPSILON {
        cov / var_t
    } else {
        0.0
    };
    let residual = points
        .iter()
        .map(|p| (p.1 - mean_p - slope * (p.0 - mean_t)).powi(2))
        .sum::<f64>();
    let wobble = (residual / n).sqrt();
    let steady = (1.0 - wobble / WOBBLE_BAD).clamp(0.0, 1.0);
    Some(Stability { wobble, steady })
}

/// The speeds read over the last [`WINDOW`], kept between frames.
#[derive(Debug, Clone, Default)]
pub(crate) struct PitchHistory {
    samples: VecDeque<(Instant, f64)>,
}

impl PitchHistory {
    /// A reading at `now`: a speed while the record is read, `None` while
    /// it is not (the history starts again).
    pub(crate) fn push(&mut self, now: Instant, pitch: Option<f64>) {
        let Some(pitch) = pitch else {
            self.samples.clear();
            return;
        };
        self.samples.push_back((now, pitch));
        while self
            .samples
            .front()
            .is_some_and(|&(at, _)| now.saturating_duration_since(at) > WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// The steadiness over the readings kept.
    pub(crate) fn stability(&self) -> Option<Stability> {
        let first = self.samples.front()?.0;
        let samples: Vec<(f64, f64)> = self
            .samples
            .iter()
            .map(|&(at, p)| (at.saturating_duration_since(first).as_secs_f64(), p))
            .collect();
        stability(&samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds of readings at 60 per second, with the record's speed
    /// wobbling by `amplitude` (percent) once per turn at 33 rpm.
    fn wobbling(amplitude: f64) -> Vec<(f64, f64)> {
        (0..120)
            .map(|i| {
                let t = f64::from(i) / 60.0;
                let turn = std::f64::consts::TAU * t * 33.3 / 60.0;
                (t, 1.0 + amplitude / 100.0 * turn.sin())
            })
            .collect()
    }

    #[test]
    fn a_steady_record_is_fully_steady() {
        let s = stability(&wobbling(0.0)).expect("enough readings");
        assert!(s.wobble < 1e-9, "{s:?}");
        assert!((s.steady - 1.0).abs() < 1e-6);
        assert_eq!(s.grade(), Grade::Steady);
    }

    #[test]
    fn a_tenth_of_a_percent_of_wobble_is_still_steady() {
        let s = stability(&wobbling(0.1)).expect("enough readings");
        assert!(s.steady > 0.9 && s.steady < 1.0, "{s:?}");
        assert_eq!(s.grade(), Grade::Steady);
    }

    #[test]
    fn a_percent_of_wobble_is_bad() {
        let s = stability(&wobbling(1.0)).expect("enough readings");
        assert!(s.steady < 0.5, "{s:?}");
        assert!(s.wobble > 0.5, "{s:?}");
        assert_eq!(s.grade(), Grade::Bad);
        let half = stability(&wobbling(0.4)).expect("enough readings");
        assert_eq!(half.grade(), Grade::Wobbly, "{half:?}");
    }

    #[test]
    fn a_fader_move_is_not_a_wobble() {
        let ramp: Vec<(f64, f64)> = (0..120)
            .map(|i| {
                let t = f64::from(i) / 60.0;
                (t, 1.0 + 0.04 * t)
            })
            .collect();
        let s = stability(&ramp).expect("enough readings");
        assert!(s.steady > 0.99, "{s:?}");
    }

    #[test]
    fn no_readings_say_nothing() {
        assert_eq!(stability(&[]), None);
        assert_eq!(stability(&wobbling(0.0)[..MIN_SAMPLES - 1]), None);
        let nan = vec![(0.0, f64::NAN); 40];
        assert_eq!(stability(&nan), None, "unreadable");
        assert_eq!(PitchHistory::default().stability(), None);
    }

    #[test]
    fn the_history_keeps_the_window_and_starts_again_when_unread() {
        let start = Instant::now();
        let mut history = PitchHistory::default();
        for i in 0..300u32 {
            let at = start + Duration::from_secs_f64(f64::from(i) / 60.0);
            history.push(at, Some(1.0));
        }
        assert!(
            history.samples.len() <= 121,
            "two seconds kept: {}",
            history.samples.len()
        );
        assert!(history.stability().is_some_and(|s| s.steady > 0.99));
        history.push(start + Duration::from_secs(6), None);
        assert_eq!(history.stability(), None, "the record is not read");
    }
}

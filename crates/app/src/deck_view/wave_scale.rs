//! The zoomed waveforms' common scale: the master deck's waveform is the
//! reference, and every other deck shows as much of its track as plays in
//! the same time, so two decks at the same speed line up across the whole
//! width. Changing the master moves the others' scale gently, not at once.

use std::time::Instant;

/// How long the shown scale takes to cover most of the way to a new one.
const SETTLE_S: f64 = 0.35;
/// The scales that make sense; anything else is a glitch of the tempo.
const LIMITS: (f64, f64) = (0.25, 4.0);

/// The target scale of a deck with `tempo` while the master plays at
/// `master`: the seconds of its track that pass while the master's window
/// does. 1 for the master itself, with no master, or when a tempo is not
/// a speed.
pub(super) fn target(tempo: f64, master: Option<f64>) -> f64 {
    match master {
        Some(m) if m.is_finite() && m > 0.0 && tempo.is_finite() && tempo > 0.0 => {
            (tempo / m).clamp(LIMITS.0, LIMITS.1)
        }
        _ => 1.0,
    }
}

/// The scale a deck shows, moving to its target.
#[derive(Debug, Clone, Copy)]
pub(super) struct WaveScale {
    shown: f64,
    at: Option<Instant>,
}

impl Default for WaveScale {
    fn default() -> Self {
        Self {
            shown: 1.0,
            at: None,
        }
    }
}

impl WaveScale {
    /// The scale of the frame at `now`, a step nearer `target`.
    pub(super) fn follow(&mut self, target: f64, now: Instant) {
        let dt = self
            .at
            .map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f64());
        self.at = Some(now);
        let k = 1.0 - (-dt / SETTLE_S).exp();
        self.shown += (target - self.shown) * k;
        if (target - self.shown).abs() < 1e-4 {
            self.shown = target;
        }
    }

    pub(super) fn get(&self) -> f64 {
        self.shown
    }

    /// Whether the scale still has to reach its target.
    pub(super) fn settling(&self, target: f64) -> bool {
        (target - self.shown).abs() > 1e-4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_master_and_a_deck_without_one_keep_the_scale_of_one() {
        assert_eq!(target(1.05, None), 1.0);
        assert_eq!(target(1.05, Some(1.05)), 1.0);
        assert_eq!(target(0.0, Some(1.0)), 1.0);
        assert_eq!(target(1.0, Some(f64::NAN)), 1.0);
    }

    #[test]
    fn a_deck_at_the_masters_speed_shows_the_masters_stretch_of_time() {
        // Master at 1.0, a deck with tempo 0.9375 (a 128 BPM track played at
        // 120): its window is 0.9375 of the master's in track seconds.
        assert!((target(0.9375, Some(1.0)) - 0.9375).abs() < 1e-12);
        assert!((target(2.0, Some(1.0)) - 2.0).abs() < 1e-12);
        assert_eq!(target(100.0, Some(1.0)), 4.0, "a glitch is held");
    }

    #[test]
    fn a_new_master_moves_the_scale_over_a_third_of_a_second_or_so() {
        let mut scale = WaveScale::default();
        let t0 = Instant::now();
        scale.follow(1.0, t0);
        scale.follow(0.5, t0 + Duration::from_millis(16));
        assert!(scale.get() > 0.95, "no jump: {}", scale.get());
        for n in 2..400 {
            scale.follow(0.5, t0 + Duration::from_millis(16 * n));
        }
        assert_eq!(scale.get(), 0.5, "and it arrives");
        assert!(!scale.settling(0.5));
    }
}

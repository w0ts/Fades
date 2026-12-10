//! A stereo level meter with a clip light on top: the mixer's peak bars
//! (`widgets::meter`) under a small red light that is lit while the input
//! clips. Used by the live input deck and the DVS panel's input meter;
//! with the levels of a device input pair and the hold their light and
//! peak mark keep between frames.

use eframe::egui::{Rect, Response, Ui, UiBuilder, pos2, vec2};

/// The meter's two bars with their gap, as `widgets::meter` draws them.
pub const WIDTH: f32 = 10.0;
/// The clip light's height, across the meter's width.
pub const LIGHT: f32 = 5.0;
/// The space between the light and the bars.
const GAP: f32 = 2.0;

/// An input peak at or above this is clipping (the input meters' peak
/// falls between reads, so a little under full scale).
pub(crate) const CLIP: f32 = 0.99;
/// How long the clip light and the peak mark hold, in seconds.
pub(crate) const HOLD_S: f64 = 1.0;

/// The light at the top of `rect`, the bars under it; `clip` lights it.
/// Returns where the bars are drawn (for marks across them, and a hover).
pub fn draw(ui: &mut Ui, rect: Rect, levels: [f32; 2], clip: bool) -> Response {
    let t = crate::theme::get(ui.ctx());
    let light = Rect::from_min_size(rect.min, vec2(rect.width(), LIGHT));
    let lit = if clip {
        t.danger
    } else {
        t.danger.gamma_multiply(0.15)
    };
    ui.painter().rect_filled(light, 0.0, lit);
    let bars = Rect::from_min_max(pos2(rect.left(), light.bottom() + GAP), rect.max);
    ui.scope_builder(UiBuilder::new().max_rect(bars), |ui| {
        crate::widgets::meter(ui, &levels, bars.height())
    })
    .inner
}

/// The two peaks of the device inputs `routing` reads (a single input on
/// both sides); silence without one, or for a channel the device lacks.
pub(crate) fn pair_levels(peaks: &[f32], routing: Option<(u16, u16)>) -> [f32; 2] {
    let Some((l, r)) = routing else {
        return [0.0; 2];
    };
    let peak = |c: u16| peaks.get(usize::from(c)).copied().unwrap_or(0.0);
    [peak(l), peak(r)]
}

/// What a meter holds between frames: the highest recent peak and when,
/// and when the input last clipped.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Hold {
    pub peak: f32,
    peak_at: f64,
    clip_at: Option<f64>,
}

impl Hold {
    /// The hold after reading `levels` at `now` (seconds): a louder peak
    /// takes the mark, an older one gives way after [`HOLD_S`].
    #[must_use]
    pub(crate) fn step(self, levels: [f32; 2], now: f64) -> Self {
        let level = levels[0].max(levels[1]);
        let level = if level.is_finite() { level } else { 0.0 };
        let (peak, peak_at) = if level >= self.peak || now - self.peak_at > HOLD_S {
            (level, now)
        } else {
            (self.peak, self.peak_at)
        };
        let clip_at = if level >= CLIP {
            Some(now)
        } else {
            self.clip_at
        };
        Self {
            peak,
            peak_at,
            clip_at,
        }
    }

    /// The clip light is lit at `now`.
    pub(crate) fn clipping(&self, now: f64) -> bool {
        self.clip_at.is_some_and(|at| now - at <= HOLD_S)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_reads_the_chosen_pair() {
        let peaks = [0.1, 0.2, 0.3, 0.4];
        assert_eq!(pair_levels(&peaks, Some((2, 3))), [0.3, 0.4]);
        assert_eq!(pair_levels(&peaks, None), [0.0; 2], "no pair: silence");
        assert_eq!(
            pair_levels(&peaks, Some((4, 5))),
            [0.0; 2],
            "a pair the device lacks"
        );
        assert_eq!(
            pair_levels(&peaks, Some((1, 1))),
            [0.2, 0.2],
            "a single input on both sides"
        );
    }

    #[test]
    fn the_clip_light_holds_a_second_after_full_scale() {
        let hold = Hold::default().step([0.3, 0.25], 0.0);
        assert!(!hold.clipping(0.0), "a timecode level does not clip");
        let hold = hold.step([0.2, 1.0], 1.0);
        assert!(hold.clipping(1.0), "one side at full scale");
        let hold = hold.step([0.3, 0.3], 1.5);
        assert!(hold.clipping(1.5), "held");
        let hold = hold.step([0.3, 0.3], 2.1);
        assert!(!hold.clipping(2.1), "out after a second");
        assert!(
            Hold::default().step([CLIP, 0.0], 0.0).clipping(0.0),
            "the threshold"
        );
        assert!(!Hold::default().step([f32::NAN, 0.0], 0.0).clipping(0.0));
    }

    #[test]
    fn the_peak_mark_holds_then_follows() {
        let hold = Hold::default().step([0.5, 0.2], 0.0);
        assert_eq!(hold.peak, 0.5);
        let hold = hold.step([0.1, 0.1], 0.5);
        assert_eq!(hold.peak, 0.5, "held");
        let hold = hold.step([0.6, 0.1], 0.6);
        assert_eq!(hold.peak, 0.6, "a louder peak takes it");
        let hold = hold.step([0.1, 0.1], 1.7);
        assert_eq!(hold.peak, 0.1, "after the hold it follows");
    }
}

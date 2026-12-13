//! A turntable input's correction, applied to the input pair before the
//! decoder reads it: the two channels brought to the same level and a
//! quarter turn apart, so the X/Y picture is a circle. A cartridge or a
//! signal path that mixes the channels or sets them at unequal levels
//! draws an ellipse instead (a thin one tilted 45° when the channels are
//! almost in phase), which the decoder reads badly.
//!
//! The correction is a lower-triangular 2x2 matrix: the left channel is
//! only scaled; the right one is scaled, has the share of the left it
//! carries taken out, and is brought back to level:
//!
//! ```text
//! L' = gl·L
//! R' = (gr·R − sin(phase)·gl·L) / cos(phase)
//! ```
//!
//! with `gr/gl` the balance. It runs on the audio thread: no allocation.

/// The largest balance accepted, in dB.
pub const BALANCE_LIMIT_DB: f32 = 12.0;
/// The largest phase accepted, in degrees: beyond, the two channels are
/// nearly the same signal and the correction would mostly lift noise.
pub const PHASE_LIMIT_DEG: f32 = 75.0;

/// The correction of one input pair.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Correction {
    /// How much the right channel is raised against the left, in dB (half
    /// up on the right, half down on the left).
    pub balance_db: f32,
    /// How far the channels are from a quarter turn apart, in degrees: the
    /// share of the left channel taken out of the right.
    pub phase_deg: f32,
}

/// The matrix of a correction (see the module's note).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    /// Left out of left.
    pub ll: f32,
    /// Right out of left.
    pub rl: f32,
    /// Right out of right.
    pub rr: f32,
}

impl Correction {
    /// No correction.
    pub const NONE: Self = Self {
        balance_db: 0.0,
        phase_deg: 0.0,
    };

    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// Within the limits.
    #[must_use]
    pub fn clamped(self) -> Self {
        let clamp = |v: f32, limit: f32| {
            if v.is_finite() {
                v.clamp(-limit, limit)
            } else {
                0.0
            }
        };
        Self {
            balance_db: clamp(self.balance_db, BALANCE_LIMIT_DB),
            phase_deg: clamp(self.phase_deg, PHASE_LIMIT_DEG),
        }
    }

    /// Its matrix (the values clamped to the limits).
    pub fn matrix(self) -> Matrix {
        let c = self.clamped();
        let gr = 10f32.powf(c.balance_db / 40.0);
        let gl = 1.0 / gr;
        let (sin, cos) = c.phase_deg.to_radians().sin_cos();
        Matrix {
            ll: gl,
            rl: -sin * gl / cos,
            rr: gr / cos,
        }
    }
}

impl Matrix {
    /// Corrects a block in place (planar).
    pub fn apply(&self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let (a, b) = (*l, *r);
            *l = self.ll * a;
            *r = self.rl * a + self.rr * b;
        }
    }

    /// The frame `(l, r)` corrected.
    pub fn frame(&self, (l, r): (f32, f32)) -> (f32, f32) {
        (self.ll * l, self.rl * l + self.rr * r)
    }

    /// The matrix that undoes this one.
    #[must_use]
    pub fn inverse(&self) -> Self {
        Self {
            ll: 1.0 / self.ll,
            rl: -self.rl / (self.ll * self.rr),
            rr: 1.0 / self.rr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_correction_leaves_the_signal_bit_for_bit() {
        let m = Correction::NONE.matrix();
        let mut l = [0.3f32, -0.7, 0.123_456];
        let mut r = [-0.2f32, 0.9, 1e-7];
        let (l0, r0) = (l, r);
        m.apply(&mut l, &mut r);
        assert_eq!((l, r), (l0, r0));
    }

    #[test]
    fn the_inverse_undoes_it() {
        let m = Correction {
            balance_db: 5.0,
            phase_deg: -40.0,
        }
        .matrix();
        let (l, r) = m.inverse().frame(m.frame((0.4, -0.25)));
        assert!((l - 0.4).abs() < 1e-6 && (r + 0.25).abs() < 1e-6, "{l} {r}");
    }

    #[test]
    fn values_stay_within_the_limits() {
        let c = Correction {
            balance_db: 40.0,
            phase_deg: f32::NAN,
        }
        .clamped();
        assert_eq!(c.balance_db, BALANCE_LIMIT_DB);
        assert_eq!(c.phase_deg, 0.0);
    }
}

// SPDX-License-Identifier: GPL-3.0-only
//
// Copyright (C) 2026 Mark Hills <mark@xwax.org>
//
// This file is part of "xwax".
//
// "xwax" is free software; you can redistribute it and/or modify it
// under the terms of the GNU General Public License, version 3 as
// published by the Free Software Foundation.
//
// "xwax" is distributed in the hope that it will be useful, but
// WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
// General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program; if not, see <https://www.gnu.org/licenses/>.
//
// Modified 2026-12-06 for Fades: xwax 1.10 `pitch.h`, ported to Rust;
// the gains scale with an upsampling factor so the filter keeps its time
// response when the decoder runs at a multiple of the input rate. These
// changes are under the same licence (GPL-3.0-only).

//! The pitch filter: an alpha-beta filter over the position steps.

/// Values for the filter concluded experimentally.
const ALPHA: f64 = 1.0 / 512.0;
const BETA: f64 = ALPHA / 256.0;

/// State of the pitch calculation filter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pitch {
    dt: f64,
    alpha: f64,
    beta: f64,
    x: f64,
    v: f64,
}

impl Pitch {
    /// A filter for observations every `dt` seconds.
    #[cfg(test)]
    pub(crate) fn new(dt: f64) -> Self {
        Self::scaled(dt, 1.0)
    }

    /// A filter for observations every `dt` seconds, `scale` times as
    /// many as the input's samples (an upsampled input): the gains shrink
    /// so the filter's bandwidth and damping stay the same in seconds
    /// (alpha by `scale`, beta by its square). `scale` 1 is the filter
    /// as tuned.
    pub(crate) fn scaled(dt: f64, scale: f64) -> Self {
        Pitch {
            dt,
            alpha: ALPHA / scale,
            beta: BETA / (scale * scale),
            x: 0.0,
            v: 0.0,
        }
    }

    /// One observation: in the last `dt` seconds the position has moved by
    /// `dx`. Because the record carries steps, `dx` is discrete rather than
    /// smooth.
    pub(crate) fn observe(&mut self, dx: f64) {
        let predicted_x = self.x + self.v * self.dt;
        let predicted_v = self.v;
        let residual_x = dx - predicted_x;
        self.x = predicted_x + residual_x * self.alpha;
        self.v = predicted_v + residual_x * self.beta / self.dt;
        self.x -= dx; // relative to previous
    }

    /// The filtered speed, in timecode seconds per second.
    pub(crate) fn current(&self) -> f64 {
        self.v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converges_on_a_steady_speed() {
        let dt = 1.0 / 48_000.0;
        let mut p = Pitch::new(dt);
        // A step of 1/4000 s every 12 samples: 1.0 s per second.
        for n in 0..48_000 * 4 {
            p.observe(if n % 12 == 0 { 1.0 / 4000.0 } else { 0.0 });
        }
        assert!((p.current() - 1.0).abs() < 0.01, "{}", p.current());
    }

    #[test]
    fn a_scaled_filter_settles_like_the_plain_one_in_seconds() {
        // The same steady speed, observed at 48 kHz and at 4 x 48 kHz.
        let run = |scale: usize| {
            let dt = 1.0 / (48_000.0 * scale as f64);
            let mut p = Pitch::scaled(dt, scale as f64);
            let mut trace = Vec::new();
            for n in 0..48_000 * scale / 2 {
                p.observe(if n % (12 * scale) == 0 {
                    1.0 / 4000.0
                } else {
                    0.0
                });
                if n % scale == 0 {
                    trace.push(p.current());
                }
            }
            trace
        };
        let (plain, scaled) = (run(1), run(4));
        // Within a few percent of each other at every millisecond after
        // the first 50 ms (the steps land at different sample phases).
        for (a, b) in plain.iter().zip(&scaled).skip(2400).step_by(48) {
            assert!((a - b).abs() < 0.05, "{a} vs {b}");
        }
    }

    #[test]
    fn starts_at_rest() {
        let mut p = Pitch::new(1.0 / 44_100.0);
        assert_eq!(p.current(), 0.0);
        p.observe(0.0);
        assert_eq!(p.current(), 0.0);
    }
}

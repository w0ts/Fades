//! The three bands a waveform is coloured by, sample by sample: two
//! gentle low-pass stages at each split frequency; the lows under the
//! first, the mids between the two, the highs over the second. It runs on
//! a stream as well as on a whole track: the track's peaks and the live
//! decks' scrolling waveform split their sound the same way.

use std::f32::consts::TAU;

/// Where the lows end and where the highs start.
const LOW_HZ: f32 = 200.0;
const HIGH_HZ: f32 = 2_500.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandSplit {
    a_low: f32,
    a_high: f32,
    low1: f32,
    low2: f32,
    high1: f32,
    high2: f32,
}

impl BandSplit {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        let coeff = |hz: f32| 1.0 - (-TAU * hz / rate).exp();
        Self {
            a_low: coeff(LOW_HZ),
            a_high: coeff(HIGH_HZ),
            low1: 0.0,
            low2: 0.0,
            high1: 0.0,
            high2: 0.0,
        }
    }

    /// The next sample `s` (the middle of left and right): its level in
    /// the lows, the mids and the highs.
    pub fn split(&mut self, s: f32) -> [f32; 3] {
        self.low1 += self.a_low * (s - self.low1);
        self.low2 += self.a_low * (self.low1 - self.low2);
        self.high1 += self.a_high * (s - self.high1);
        self.high2 += self.a_high * (self.high1 - self.high2);
        [
            self.low2.abs(),
            (self.high2 - self.low2).abs(),
            (s - self.high2).abs(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The split as the track's peaks worked it out before it moved here,
    /// written out: the two must agree bit for bit.
    #[test]
    fn it_splits_bit_for_bit_as_before() {
        let rate = 44_100u32;
        let r = rate as f32;
        let coeff = |hz: f32| 1.0 - (-TAU * hz / r).exp();
        let (a_low, a_high) = (coeff(200.0), coeff(2_500.0));
        let (mut low1, mut low2, mut high1, mut high2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut split = BandSplit::new(rate);
        for i in 0..20_000 {
            let t = i as f32 / r;
            let s = 0.5 * (TAU * 60.0 * t).sin() + 0.3 * (TAU * 5_000.0 * t).sin();
            low1 += a_low * (s - low1);
            low2 += a_low * (low1 - low2);
            high1 += a_high * (s - high1);
            high2 += a_high * (high1 - high2);
            let old = [low2.abs(), (high2 - low2).abs(), (s - high2).abs()];
            assert_eq!(split.split(s).map(f32::to_bits), old.map(f32::to_bits));
        }
    }

    #[test]
    fn a_bass_tone_lands_in_the_lows_a_hiss_in_the_highs() {
        let rate = 48_000u32;
        let sum = |hz: f32| {
            let mut split = BandSplit::new(rate);
            let mut total = [0.0f32; 3];
            for i in 0..48_000 {
                let s = (TAU * hz * i as f32 / rate as f32).sin();
                let b = split.split(s);
                for k in 0..3 {
                    total[k] += b[k];
                }
            }
            total
        };
        let bass = sum(50.0);
        assert!(bass[0] > bass[1] && bass[0] > bass[2], "{bass:?}");
        let treble = sum(10_000.0);
        assert!(treble[2] > treble[0] && treble[2] > treble[1], "{treble:?}");
    }
}

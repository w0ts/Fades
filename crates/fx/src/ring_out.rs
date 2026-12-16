//! When a mixer effect with a tail has rung out: a short-window level
//! follower on the effect's own wet output, and the rule that ends the ring.
//! No allocation: all state is a few numbers.

/// The level under which the wet output counts as silent.
pub const FLOOR_DB: f32 = -60.0;
/// The ring never lasts longer than this after the button goes off.
pub const MAX_RING_S: f64 = 30.0;
/// The wet output must stay under the floor this long before the ring ends:
/// the longest gap between two repeats of a delay (its line is 4 s).
pub const QUIET_HOLD_S: f64 = 4.0;
/// The window of the level follower.
const WINDOW_S: f64 = 0.05;

/// The power (mean square) a level in dB stands for.
pub fn db_to_power(db: f32) -> f32 {
    10.0f32.powf(db / 10.0)
}

/// One step of the mean-square follower: `power` is the new frame's power.
pub fn follow(mean_square: f32, coeff: f32, power: f32) -> f32 {
    mean_square + coeff * (power - mean_square)
}

/// Whether the ring is over: the output has been quiet for the hold time, or
/// the maximum is reached.
pub fn finished(elapsed_frames: f64, quiet_frames: f64, rate: f64) -> bool {
    elapsed_frames >= MAX_RING_S * rate || quiet_frames >= QUIET_HOLD_S * rate
}

#[derive(Debug, Clone, Copy)]
pub struct RingOut {
    mean_square: f32,
    coeff: f32,
    floor_power: f32,
    rate: f64,
    elapsed: f64,
    quiet: f64,
}

impl RingOut {
    pub fn new(rate: f64) -> Self {
        Self {
            mean_square: 0.0,
            coeff: (1.0 - (-1.0 / (WINDOW_S * rate)).exp()) as f32,
            floor_power: db_to_power(FLOOR_DB),
            rate,
            elapsed: 0.0,
            quiet: 0.0,
        }
    }

    /// Feeds one frame of the effect's wet output.
    pub fn push(&mut self, left: f32, right: f32) {
        let power = f32::midpoint(left * left, right * right);
        self.mean_square = follow(self.mean_square, self.coeff, power);
    }

    pub fn is_quiet(&self) -> bool {
        self.mean_square < self.floor_power
    }

    /// The button went off: the clocks start; the level is kept.
    pub fn start(&mut self) {
        self.elapsed = 0.0;
        self.quiet = 0.0;
    }

    /// Forgets the level only: the clocks run on.
    pub fn forget_level(&mut self) {
        self.mean_square = 0.0;
    }

    /// Forgets the level, for an effect that has stopped.
    pub fn clear(&mut self) {
        self.mean_square = 0.0;
        self.elapsed = 0.0;
        self.quiet = 0.0;
    }

    /// A block of `frames` frames is done; true when the ring is over.
    pub fn end_block(&mut self, frames: usize) -> bool {
        let frames = frames as f64;
        self.elapsed += frames;
        if self.is_quiet() {
            self.quiet += frames;
        } else {
            self.quiet = 0.0;
        }
        finished(self.elapsed, self.quiet, self.rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    #[test]
    fn minus_60_db_is_a_millionth_of_the_power() {
        assert!((db_to_power(FLOOR_DB) - 1e-6).abs() < 1e-9);
        assert!((db_to_power(0.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_follower_reaches_a_steady_level_and_falls_back() {
        let mut r = RingOut::new(RATE);
        for _ in 0..(RATE as usize) {
            r.push(0.5, 0.5);
        }
        assert!(!r.is_quiet(), "a half-scale signal is not quiet");
        for _ in 0..(RATE as usize) {
            r.push(0.0, 0.0);
        }
        assert!(r.is_quiet(), "a second of silence is quiet");
    }

    #[test]
    fn the_threshold_sits_at_minus_60_db() {
        let level = |amp: f32| {
            let mut r = RingOut::new(RATE);
            for _ in 0..(RATE as usize) {
                r.push(amp, amp);
            }
            r.is_quiet()
        };
        assert!(level(0.0009), "-61 dB is quiet");
        assert!(!level(0.0011), "-59 dB is not");
    }

    #[test]
    fn the_ring_ends_after_the_quiet_hold() {
        let mut r = RingOut::new(RATE);
        r.start();
        let block = 480;
        let mut blocks = 0usize;
        while !r.end_block(block) {
            blocks += 1;
            assert!(blocks < 100_000, "never ended");
        }
        let seconds = (blocks + 1) as f64 * block as f64 / RATE;
        assert!((seconds - QUIET_HOLD_S).abs() < 0.02, "{seconds}");
    }

    #[test]
    fn a_sound_in_the_hold_restarts_it() {
        let mut r = RingOut::new(RATE);
        r.start();
        for _ in 0..300 {
            assert!(!r.end_block(480));
        }
        for _ in 0..(RATE as usize / 4) {
            r.push(0.5, 0.5);
        }
        assert!(!r.end_block(480), "loud again: the quiet time is lost");
        assert!(!r.is_quiet());
    }

    #[test]
    fn a_ring_that_never_dies_is_cut_at_the_maximum() {
        let mut r = RingOut::new(RATE);
        r.start();
        let mut seconds = 0.0;
        loop {
            r.push(0.5, 0.5);
            seconds += 1.0 / RATE;
            if r.end_block(1) {
                break;
            }
            assert!(seconds < MAX_RING_S + 1.0, "no cut");
        }
        assert!((seconds - MAX_RING_S).abs() < 0.01, "{seconds}");
    }

    #[test]
    fn finished_is_the_cap_or_the_hold() {
        assert!(!finished(1.0, 1.0, RATE));
        assert!(finished(MAX_RING_S * RATE, 0.0, RATE));
        assert!(finished(10.0, QUIET_HOLD_S * RATE, RATE));
    }
}

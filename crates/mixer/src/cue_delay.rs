//! The headphone bus's delay: the master output passes through the limiter,
//! which holds the signal back by its look-ahead; the cue bus waits the same
//! number of frames, so a beat heard in the headphones lands on the same
//! sample as in the master.

/// The longest delay: above any limiter's look-ahead.
pub const MAX_FRAMES: usize = 256;

#[derive(Debug)]
pub struct CueDelay {
    /// Stereo frames, a ring of `MAX_FRAMES` entries.
    ring: [[f32; 2]; MAX_FRAMES],
    write: usize,
    frames: usize,
}

impl CueDelay {
    pub fn new() -> Self {
        Self {
            ring: [[0.0; 2]; MAX_FRAMES],
            write: 0,
            frames: 0,
        }
    }

    /// The delay in frames (at most `MAX_FRAMES - 1`), from the next frame on.
    pub fn set(&mut self, frames: usize) {
        self.frames = frames.min(MAX_FRAMES - 1);
    }

    /// Forgets the frames it holds.
    pub fn reset(&mut self) {
        self.ring.fill([0.0; 2]);
    }

    /// Puts one frame in, takes the frame from `frames` ago out.
    #[inline]
    pub fn tick(&mut self, frame: [f32; 2]) -> [f32; 2] {
        self.ring[self.write] = frame;
        let read = (self.write + MAX_FRAMES - self.frames) % MAX_FRAMES;
        self.write = (self.write + 1) % MAX_FRAMES;
        self.ring[read]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_comes_out_the_set_number_of_frames_later() {
        for frames in [0, 1, 32, 127, 255] {
            let mut d = CueDelay::new();
            d.set(frames);
            let out: Vec<f32> = (0..400)
                .map(|n| d.tick([if n == 10 { 1.0 } else { 0.0 }, 0.0])[0])
                .collect();
            assert_eq!(out.iter().position(|&v| v > 0.5), Some(10 + frames));
        }
    }
}

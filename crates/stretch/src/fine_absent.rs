//! Stands in for the Fine keylock engine in a build without it (the `fine`
//! feature off): the same interface, playing its input at the speed asked
//! for with no keylock at all, so the pitch follows the tempo. Nothing
//! chooses it in such a build; it is there so that the stretcher builds and
//! a deck handed one still plays.

/// Where a new or reset engine starts: two frames are read before the first
/// one is played, so that it has both ends of its first step.
const START: f64 = 2.0;

/// One stand-in engine (a stereo layer).
#[derive(Debug)]
pub struct Fine {
    last: [f32; 2],
    next: [f32; 2],
    /// How far the playhead is from `last` towards `next`.
    phase: f64,
}

impl Fine {
    #[must_use]
    pub fn new(_sample_rate: u32) -> Self {
        Self {
            last: [0.0; 2],
            next: [0.0; 2],
            phase: START,
        }
    }

    #[allow(
        clippy::unused_self,
        reason = "the same interface as the engine it stands in for"
    )]
    pub(crate) fn input_latency(&self) -> usize {
        0
    }

    pub(crate) fn max_input_latency() -> usize {
        0
    }

    #[allow(
        clippy::unused_self,
        reason = "the same interface as the engine it stands in for"
    )]
    pub(crate) fn output_latency(&self) -> usize {
        0
    }

    /// Input frames read ahead of the playhead: the far end of a step.
    #[allow(
        clippy::unused_self,
        reason = "the same interface as the engine it stands in for"
    )]
    pub(crate) fn read_ahead(&self) -> usize {
        1
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new(0);
    }

    pub(crate) fn prime(&mut self, _input: &[f32], _rate: f64) {
        self.reset();
    }

    #[allow(
        clippy::unused_self,
        reason = "the same interface as the engine it stands in for"
    )]
    pub(crate) fn set_transpose(&mut self, _semitones: f32) {}

    /// Fills `output` (interleaved stereo) with the input read at `speed`
    /// input frames per output frame, in a straight line between frames.
    pub(crate) fn pull(
        &mut self,
        output: &mut [f32],
        speed: f64,
        mut read: impl FnMut(&mut [[f32; 2]]),
    ) {
        let speed = speed.max(1e-3);
        for frame in output.as_chunks_mut::<2>().0 {
            self.step(&mut read);
            let t = self.phase as f32;
            *frame = [
                self.last[0] + (self.next[0] - self.last[0]) * t,
                self.last[1] + (self.next[1] - self.last[1]) * t,
            ];
            self.phase += speed;
        }
    }

    /// Reads the input the next output frame lies between.
    fn step(&mut self, read: &mut impl FnMut(&mut [[f32; 2]])) {
        while self.phase >= 1.0 {
            self.last = self.next;
            read(std::slice::from_mut(&mut self.next));
            self.phase -= 1.0;
        }
    }

    /// Reads ahead what the next output frame needs; there is no more to
    /// work out ahead here.
    pub(crate) fn warm(
        &mut self,
        _frames: usize,
        _speed: f64,
        mut read: impl FnMut(&mut [[f32; 2]]),
    ) {
        self.step(&mut read);
    }

    /// Whether the next output frame still waits for its input.
    pub(crate) fn warming(&self) -> bool {
        self.phase >= 1.0
    }

    pub(crate) fn warm_step(&mut self, _speed: f64, mut read: impl FnMut(&mut [[f32; 2]])) {
        self.step(&mut read);
    }
}

#[cfg(test)]
mod tests {
    use super::Fine;

    /// Plays a ramp (frame n holds n) at `speed` and returns the left side.
    fn played(speed: f64, frames: usize) -> Vec<f32> {
        let mut fine = Fine::new(48_000);
        let mut at = 0.0_f32;
        let mut out = vec![0.0; frames * 2];
        fine.pull(&mut out, speed, |block| {
            for frame in block {
                *frame = [at, at];
                at += 1.0;
            }
        });
        out.chunks_exact(2).map(|f| f[0]).collect()
    }

    #[test]
    fn at_speed_one_the_input_comes_out_as_it_is() {
        assert_eq!(played(1.0, 4), [0.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn it_warms_until_the_first_frame_has_its_input() {
        let mut fine = Fine::new(48_000);
        assert!(fine.warming());
        fine.warm_step(1.0, |block| block.fill([0.25; 2]));
        assert!(!fine.warming());
        let mut out = [0.0; 2];
        fine.pull(&mut out, 1.0, |block| block.fill([0.25; 2]));
        assert_eq!(out, [0.25; 2]);
    }

    #[test]
    fn another_speed_reads_the_input_that_much_faster_or_slower() {
        assert_eq!(played(2.0, 3), [0.0, 2.0, 4.0]);
        assert_eq!(played(0.5, 4), [0.0, 0.5, 1.0, 1.5]);
    }
}

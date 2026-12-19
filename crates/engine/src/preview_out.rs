//! Where the preview is heard on a device with no pair for the cue (a
//! laptop's own speakers): on the main output, while nothing else is. It is
//! added to what goes out, after the master: no recording has it, and the
//! meters and the limiter do not see it.

/// The preview's sound and its way to the main output.
#[derive(Debug)]
pub(crate) struct PreviewOut {
    /// The block's sound, stereo.
    pub(crate) buffer: Box<[f32]>,
    /// What the preview is multiplied by there now; moves over a block, so
    /// that it comes and goes without a click.
    gain: f32,
}

impl PreviewOut {
    pub(crate) fn new(buffer: Box<[f32]>) -> Self {
        Self { buffer, gain: 0.0 }
    }

    /// Adds the block's sound to `main`, stereo too. `open`: there is no cue to
    /// hear it on, and the main output is free; `volume` is the main
    /// output's.
    pub(crate) fn add(&mut self, main: &mut [f32], open: bool, volume: f32) {
        let (from, to) = (self.gain, if open { volume } else { 0.0 });
        self.gain = to;
        if from == 0.0 && to == 0.0 {
            return;
        }
        let (main, _) = main.as_chunks_mut::<2>();
        let (preview, _) = self.buffer.as_chunks::<2>();
        let step = (to - from) / main.len() as f32;
        for (i, (m, p)) in main.iter_mut().zip(preview).enumerate() {
            let gain = from + step * (i + 1) as f32;
            for (m, p) in m.iter_mut().zip(p) {
                if *p != 0.0 {
                    *m = (*m + p * gain).clamp(-1.0, 1.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_and_goes_over_a_block_at_the_main_volume() {
        let mut out = PreviewOut::new(Box::new([1.0; 8]));
        let mut heard = |open| {
            let mut main = [0.0f32; 8];
            out.add(&mut main, open, 0.5);
            [main[0], main[6]]
        };
        assert_eq!(heard(false), [0.0, 0.0]);
        assert_eq!(heard(true), [0.125, 0.5]);
        assert_eq!(heard(true), [0.5, 0.5]);
        assert_eq!(heard(false), [0.375, 0.0]);
        assert_eq!(heard(false), [0.0, 0.0]);
    }
}

//! Output to a device that runs below the engine's lowest rate: headphones
//! in a call play at 8 to 24 kHz and take no other rate until it ends. The
//! engine keeps its own rate (the decks, EQs and effects are made for it),
//! and its output is averaged down to the device's.

use crate::MAX_BLOCK_FRAMES;

/// The lowest rate the engine runs at.
pub(crate) const FULL_RATE: u32 = 44_100;

/// The engine's rate on a device that runs at `device` Hz, when `wanted` was
/// asked for.
pub(crate) fn engine_rate(device: u32, wanted: Option<u32>) -> u32 {
    if device >= FULL_RATE {
        return device;
    }
    wanted.filter(|r| *r >= FULL_RATE).unwrap_or(FULL_RATE)
}

/// `frames` at `from` Hz as frames of the same time at `to` Hz.
pub(crate) fn frames_at(frames: u32, from: u32, to: u32) -> u32 {
    if from == to || from == 0 {
        return frames;
    }
    let scaled = (u64::from(frames) * u64::from(to)).div_ceil(u64::from(from));
    u32::try_from(scaled).unwrap_or(u32::MAX)
}

/// Averages the engine's output down to the device's rate. Nothing is
/// allocated after `new`: it runs in the audio callback.
///
/// Time is counted in whole steps, so no frame is ever lost to rounding: an
/// engine frame lasts `device` steps, a device frame `engine` steps.
pub(crate) struct Down {
    engine: usize,
    device: usize,
    channels: usize,
    block: Box<[f32]>,
    /// The last engine frame taken, and its steps not played yet.
    held: Box<[f32]>,
    left: usize,
}

impl Down {
    /// From `engine` Hz to `device` Hz; none when there is nothing to lower.
    pub(crate) fn new(engine: u32, device: u32, channels: usize) -> Option<Self> {
        (device > 0 && engine > device && channels > 0).then(|| Self {
            engine: engine as usize,
            device: device as usize,
            channels,
            block: vec![0.0; MAX_BLOCK_FRAMES * channels].into_boxed_slice(),
            held: vec![0.0; channels].into_boxed_slice(),
            left: 0,
        })
    }

    /// Fills `out` (the device's frames) with what `render` makes at the
    /// engine's rate.
    pub(crate) fn fill(&mut self, out: &mut [f32], mut render: impl FnMut(&mut [f32])) {
        let most = (MAX_BLOCK_FRAMES * self.device / self.engine).max(1);
        for part in out.chunks_mut(most * self.channels) {
            let steps = part.len() / self.channels * self.engine;
            let need = steps.saturating_sub(self.left).div_ceil(self.device);
            let taken = need.min(MAX_BLOCK_FRAMES) * self.channels;
            if taken > 0 {
                render(&mut self.block[..taken]);
            }
            self.average(part, taken);
        }
    }

    fn average(&mut self, out: &mut [f32], taken: usize) {
        let mut frames = self.block[..taken].chunks_exact(self.channels);
        for frame in out.chunks_exact_mut(self.channels) {
            frame.fill(0.0);
            let mut wanted = self.engine;
            while wanted > 0 {
                if self.left == 0 {
                    let Some(next) = frames.next() else { break };
                    self.held.copy_from_slice(next);
                    self.left = self.device;
                }
                let steps = self.left.min(wanted);
                let share = steps as f32 / self.engine as f32;
                for (o, h) in frame.iter_mut().zip(&self.held) {
                    *o += h * share;
                }
                self.left -= steps;
                wanted -= steps;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_never_runs_below_its_lowest_rate() {
        assert_eq!(engine_rate(48_000, Some(44_100)), 48_000);
        assert_eq!(engine_rate(16_000, Some(44_100)), 44_100);
        assert_eq!(engine_rate(16_000, Some(48_000)), 48_000);
        assert_eq!(engine_rate(24_000, None), FULL_RATE);
        assert_eq!(engine_rate(8_000, Some(16_000)), FULL_RATE);
    }

    #[test]
    fn a_buffer_keeps_its_length_in_time() {
        assert_eq!(frames_at(160, 16_000, 48_000), 480);
        assert_eq!(frames_at(512, 44_100, 16_000), 186);
        assert_eq!(frames_at(512, 44_100, 44_100), 512);
    }

    #[test]
    fn nothing_is_converted_when_the_rates_agree() {
        assert!(Down::new(44_100, 44_100, 2).is_none());
        assert!(Down::new(44_100, 0, 2).is_none());
    }

    /// A steady level and a slow tone come out as they went in, whatever the
    /// ratio and the block, and no engine frame is lost or played twice.
    #[test]
    fn the_sound_keeps_its_level_pitch_and_place() {
        for (engine, device) in [(44_100, 16_000), (48_000, 16_000), (48_000, 24_000)] {
            for block in [1_usize, 37, 186, 5_000] {
                let mut down = Down::new(engine, device, 2).expect("lower");
                let mut made = 0_u64;
                let tone = |at: f64| (at * 200.0 * std::f64::consts::TAU).sin() as f32;
                let mut played = 0_u64;
                while played < 8_000 {
                    let mut out = vec![9.0_f32; block * 2];
                    down.fill(&mut out, |b| {
                        assert!(b.len() <= MAX_BLOCK_FRAMES * 2);
                        for f in b.as_chunks_mut::<2>().0 {
                            f[0] = tone(made as f64 / f64::from(engine));
                            f[1] = 0.5;
                            made += 1;
                        }
                    });
                    for f in out.as_chunks::<2>().0 {
                        let middle =
                            (played as f64 + 0.5) / f64::from(device) - 0.5 / f64::from(engine);
                        let off = f[0] - tone(middle);
                        assert!(
                            off.abs() < 0.01,
                            "{engine} {device} {block} {played}: {off}"
                        );
                        assert!((f[1] - 0.5).abs() < 1e-4);
                        played += 1;
                    }
                }
                let due = played as f64 * f64::from(engine) / f64::from(device);
                assert!((made as f64 - due).abs() <= 1.0, "{made} for {due}");
            }
        }
    }
}

//! Each device input's level, for the screen: one decaying peak per input
//! channel, so the input lists can show which input has signal.
//!
//! The input stream's callback measures every block it receives (one pass
//! of abs/max per channel) and stores the peaks in atomics; the screen
//! reads them whenever it likes. Made once when the input stream opens: no
//! allocation, no lock and no I/O while measuring. A device without inputs
//! has no meters and measures nothing.

use std::sync::atomic::{AtomicU32, Ordering};

/// How fast a peak falls: the mixer meters' 20 dB per second.
pub const FALL_DB_S: f32 = 20.0;
/// The highest peak kept (+18 dB), so a broken sample cannot leave a
/// meter stuck at the top.
pub const PEAK_CEILING: f32 = 8.0;

/// The gain a peak keeps per frame, falling `FALL_DB_S` each second.
pub fn decay_per_frame(sample_rate: u32) -> f32 {
    10f32.powf(-FALL_DB_S / 20.0 / sample_rate.max(1) as f32)
}

/// The peak after a block of `frames` frames whose own peak is
/// `block_peak`: the old peak fallen over the block, or the block's peak if
/// louder. Never above `PEAK_CEILING`; something that is not a number
/// counts as silence.
pub fn held_peak(old: f32, block_peak: f32, decay_per_frame: f32, frames: usize) -> f32 {
    let frames = i32::try_from(frames).unwrap_or(i32::MAX);
    let fallen = old * decay_per_frame.powi(frames);
    let block = if block_peak.is_finite() {
        block_peak.abs()
    } else {
        0.0
    };
    fallen.max(block).clamp(0.0, PEAK_CEILING)
}

/// The largest magnitude of channel `channel` in interleaved samples of
/// `channels` channels.
pub fn channel_peak(interleaved: &[f32], channels: usize, channel: usize) -> f32 {
    interleaved
        .iter()
        .skip(channel)
        .step_by(channels.max(1))
        .fold(0.0f32, |peak, x| peak.max(x.abs()))
}

/// One decaying peak per device input channel (`f32` bits in atomics).
#[derive(Debug)]
pub struct InputMeters {
    peaks: Box<[AtomicU32]>,
    decay_per_frame: f32,
}

impl InputMeters {
    pub fn new(channels: usize, sample_rate: u32) -> Self {
        Self {
            peaks: (0..channels).map(|_| AtomicU32::new(0)).collect(),
            decay_per_frame: decay_per_frame(sample_rate),
        }
    }

    /// How many input channels are measured.
    pub fn channels(&self) -> usize {
        self.peaks.len()
    }

    /// Measures a block of interleaved input samples (the input stream's
    /// callback is the only writer).
    pub fn measure(&self, interleaved: &[f32]) {
        let channels = self.peaks.len();
        if channels == 0 {
            return;
        }
        let frames = interleaved.len() / channels;
        for (ch, peak) in self.peaks.iter().enumerate() {
            let block = channel_peak(interleaved, channels, ch);
            let old = f32::from_bits(peak.load(Ordering::Relaxed));
            let held = held_peak(old, block, self.decay_per_frame, frames);
            peak.store(held.to_bits(), Ordering::Relaxed);
        }
    }

    /// Input channel `channel`'s peak now (linear, 1 is full scale); 0 for
    /// a channel the device does not have.
    pub fn peak(&self, channel: u16) -> f32 {
        self.peaks
            .get(usize::from(channel))
            .map_or(0.0, |p| f32::from_bits(p.load(Ordering::Relaxed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peak_falls_twenty_db_a_second_and_jumps_to_anything_louder() {
        let rate = 48_000;
        let decay = decay_per_frame(rate);
        let after_a_second = held_peak(1.0, 0.0, decay, rate as usize);
        assert!((after_a_second - 0.1).abs() < 1e-3, "{after_a_second}");
        assert_eq!(held_peak(0.1, 0.5, decay, 256), 0.5);
        assert_eq!(held_peak(0.0, -0.25, decay, 256), 0.25, "magnitude");
    }

    #[test]
    fn a_broken_sample_never_sticks_a_meter_at_the_top() {
        let decay = decay_per_frame(48_000);
        assert_eq!(held_peak(0.0, f32::NAN, decay, 64), 0.0);
        assert_eq!(held_peak(0.0, f32::INFINITY, decay, 64), 0.0);
        assert_eq!(held_peak(0.0, 100.0, decay, 64), PEAK_CEILING);
    }

    #[test]
    fn each_input_channel_is_measured_on_its_own() {
        let meters = InputMeters::new(3, 48_000);
        meters.measure(&[0.1, -0.5, 0.0, 0.2, 0.25, 0.0]);
        assert_eq!(meters.peak(0), 0.2);
        assert_eq!(meters.peak(1), 0.5);
        assert_eq!(meters.peak(2), 0.0);
        assert_eq!(meters.peak(7), 0.0, "no such input");
        assert_eq!(meters.channels(), 3);
        meters.measure(&vec![0.0; 48_000 * 3]);
        assert!((meters.peak(1) - 0.05).abs() < 1e-3, "fell for a second");
    }

    #[test]
    fn no_inputs_measure_nothing() {
        let meters = InputMeters::new(0, 48_000);
        meters.measure(&[1.0, 1.0]);
        assert_eq!(meters.channels(), 0);
        assert_eq!(meters.peak(0), 0.0);
    }
}

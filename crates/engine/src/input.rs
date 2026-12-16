use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use fades_dsp::finite::{Place, all_finite, note};
use std::sync::Arc;

use crate::input_meter::InputMeters;

#[derive(Debug)]
pub struct InputFeed {
    samples: rtrb::Consumer<f32>,
    channels: usize,
    block: Vec<f32>,
}

const MAX_WAITING_BLOCKS: usize = 8;

impl InputFeed {
    pub fn new(samples: rtrb::Consumer<f32>, channels: usize, max_frames: usize) -> Self {
        Self {
            samples,
            channels: channels.max(1),
            block: vec![0.0; max_frames * channels.max(1)],
        }
    }

    pub fn pull(&mut self, frames: usize) {
        let want = (frames * self.channels).min(self.block.len());
        let waiting = self.samples.slots();
        let excess = waiting.saturating_sub(want * MAX_WAITING_BLOCKS);
        let excess = excess - excess % self.channels;
        if excess > 0
            && let Ok(chunk) = self.samples.read_chunk(excess)
        {
            chunk.commit_all();
        }
        let n = self.samples.slots().min(want);
        let n = n - n % self.channels;
        if let Ok(chunk) = self.samples.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            self.block[..a.len()].copy_from_slice(a);
            self.block[a.len()..a.len() + b.len()].copy_from_slice(b);
            chunk.commit_all();
        }
        self.block[n..want].fill(0.0);
        self.silence_bad_channels(want);
    }

    /// Silences, for this block, every device channel with a sample that is
    /// not a number; the others play as they came.
    fn silence_bad_channels(&mut self, len: usize) {
        let block = &mut self.block[..len];
        if all_finite(block) {
            return;
        }
        note(Place::Input);
        for ch in 0..self.channels {
            let bad = block[ch..]
                .iter()
                .step_by(self.channels)
                .any(|x| !x.is_finite());
            if bad {
                for x in block[ch..].iter_mut().step_by(self.channels) {
                    *x = 0.0;
                }
            }
        }
    }

    pub fn sample(&self, i: usize, ch: u16) -> f32 {
        let ch = usize::from(ch);
        if ch >= self.channels {
            return 0.0;
        }
        self.block
            .get(i * self.channels + ch)
            .copied()
            .unwrap_or(0.0)
    }

    /// The pair `(l, r)` of the block into two slices (as many frames as
    /// they hold).
    pub fn planar(&self, (l, r): (u16, u16), left: &mut [f32], right: &mut [f32]) {
        for (i, (a, b)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            *a = self.sample(i, l);
            *b = self.sample(i, r);
        }
    }

    pub fn stereo(&self, (l, r): (u16, u16), out: &mut [f32]) {
        for (i, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            frame[0] = self.sample(i, l);
            frame[1] = self.sample(i, r);
        }
    }
}

/// An open input stream: the stream, the renderer's feed, the channel
/// count and each channel's level meter.
pub struct Opened {
    pub stream: cpal::Stream,
    pub feed: InputFeed,
    pub channels: u16,
    pub meters: Arc<InputMeters>,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

/// The input device called `name` and its channel count at `rate`, found
/// without opening anything.
fn find(name: &str, rate: u32) -> Option<(cpal::Device, u16)> {
    let host = cpal::default_host();
    let device = host
        .input_devices()
        .ok()?
        .find(|d| d.description().is_ok_and(|desc| desc.name() == name))?;
    let offered: Vec<_> = device
        .supported_input_configs()
        .map_or_default(Iterator::collect);
    let Some(supported) = offered
        .iter()
        .filter(|c| c.sample_format() == SampleFormat::F32)
        .find_map(|c| c.try_with_sample_rate(rate))
    else {
        log::info!("audio input: {name} has none at {rate} Hz (offers {offered:?})");
        return None;
    };
    Some((device, supported.channels()))
}

/// How many inputs the device called `name` has at `rate` (0: none), read
/// from its configurations: no stream opens.
pub fn channels(name: &str, rate: u32) -> u16 {
    find(name, rate).map_or(0, |(_, channels)| channels)
}

pub fn open(name: &str, rate: u32, max_frames: usize) -> Option<Opened> {
    let (device, channels) = find(name, rate)?;
    let config = StreamConfig {
        channels,
        sample_rate: rate,
        buffer_size: cpal::BufferSize::Default,
    };
    let capacity = max_frames * usize::from(channels) * MAX_WAITING_BLOCKS * 4;
    let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(capacity);
    let meters = Arc::new(InputMeters::new(usize::from(channels), rate));
    let measured = Arc::clone(&meters);
    let stream = device
        .build_input_stream::<f32, _, _>(
            config,
            move |data, _| {
                measured.measure(data);
                let n = data.len().min(producer.slots());
                if let Ok(mut chunk) = producer.write_chunk(n) {
                    let (a, b) = chunk.as_mut_slices();
                    a.copy_from_slice(&data[..a.len()]);
                    b.copy_from_slice(&data[a.len()..n]);
                    chunk.commit_all();
                }
            },
            |err| log::warn!("audio input: {err}"),
            None,
        )
        .inspect_err(|e| log::warn!("audio input: cannot open {name}: {e}"))
        .ok()?;
    stream
        .play()
        .inspect_err(|e| log::warn!("audio input: cannot start {name}: {e}"))
        .ok()?;
    Some(Opened {
        stream,
        feed: InputFeed::new(consumer, usize::from(channels), max_frames),
        channels,
        meters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_reads_what_arrived_and_pads_with_silence() {
        let (mut p, c) = rtrb::RingBuffer::<f32>::new(1024);
        let mut feed = InputFeed::new(c, 4, 64);
        for v in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0] {
            p.push(v).unwrap();
        }
        feed.pull(3);
        assert_eq!((feed.sample(0, 2), feed.sample(1, 3)), (3.0, 8.0));
        assert_eq!(feed.sample(2, 0), 0.0, "not arrived: silence");
        assert_eq!(feed.sample(0, 9), 0.0, "no such channel");
        let mut out = [0.0; 6];
        feed.stereo((2, 3), &mut out);
        assert_eq!(out[..4], [3.0, 4.0, 7.0, 8.0]);
        let (mut left, mut right) = ([9.0; 3], [9.0; 3]);
        feed.planar((2, 3), &mut left, &mut right);
        assert_eq!((left, right), ([3.0, 7.0, 0.0], [4.0, 8.0, 0.0]));
    }

    #[test]
    fn a_bad_sample_silences_its_device_channel_for_one_block() {
        let (mut p, c) = rtrb::RingBuffer::<f32>::new(1024);
        let mut feed = InputFeed::new(c, 3, 64);
        for v in [0.1, 0.2, 0.3, 0.4, f32::NAN, 0.6, 0.7, 0.8, 0.9] {
            p.push(v).unwrap();
        }
        feed.pull(2);
        let heard: Vec<f32> = (0..2)
            .flat_map(|i| [0, 1, 2].map(|ch| feed.sample(i, ch)))
            .collect();
        assert_eq!(heard, [0.1, 0.0, 0.3, 0.4, 0.0, 0.6]);
        feed.pull(1);
        assert_eq!([0, 1, 2].map(|ch| feed.sample(0, ch)), [0.7, 0.8, 0.9]);
    }

    #[test]
    fn input_that_waited_too_long_is_dropped() {
        let (mut p, c) = rtrb::RingBuffer::<f32>::new(4096);
        let mut feed = InputFeed::new(c, 1, 16);
        for i in 0..1000 {
            p.push(i as f32).unwrap();
        }
        feed.pull(4);
        assert_eq!(feed.sample(0, 0), (1000 - 32) as f32);
    }
}

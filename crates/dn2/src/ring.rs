// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The shape of a box's ring, and what a reader of it can do: shared by the
//! shared-memory reader and the fakes in tests.

/// Main, 16 tracks, three effect returns and the cue pair, each stereo.
pub const CHANNELS: usize = 42;
/// Frames per channel ring: 341 ms at 48 kHz.
pub const CAPACITY: usize = 16_384;
/// Frames the writer may be storing beyond the published index: a reader
/// never trusts a frame this close to being overwritten.
pub const MARGIN: u64 = 512;

/// Where the deck takes the DN2's frames from.
pub trait FrameSource {
    /// Frames ready to read.
    fn available(&self) -> u64;
    /// The index of the next frame to read.
    fn position(&self) -> u64;
    /// Up to `max` frames of all channels, interleaved, into `out`; 0 when
    /// empty or after an overrun.
    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize;
    /// Drops up to `frames` frames without reading them.
    fn skip(&mut self, frames: u64) -> u64;
    /// Times the writer overtook this reader (its frames were lost).
    fn overruns(&self) -> u64 {
        0
    }
}

//! Lets a caller use the audio while the rest of the file still decodes.

/// Hears, from the decoding threads, how far a decode got.
pub trait Progress: Sync {
    /// Stream `stream` decodes at `rate`; `frames` is its length when the
    /// file states it.
    fn start(&self, stream: usize, rate: u32, frames: Option<u64>);

    /// The stereo samples of `stream` decoded so far. They only grow, and
    /// they are the start of the finished track.
    fn decoded(&self, stream: usize, stereo: &[f32]);
}

/// Nobody listens.
#[derive(Debug, Clone, Copy)]
pub struct Silent;

impl Progress for Silent {
    fn start(&self, _: usize, _: u32, _: Option<u64>) {}

    fn decoded(&self, _: usize, _: &[f32]) {}
}

/// Hears a decode that keeps nothing: the stereo samples come once, in the
/// order of the file, and are gone after the call.
pub trait Pieces {
    /// The track decodes at `rate`; `frames` is its length when the file
    /// states it. Told before the first piece.
    fn start(&mut self, rate: u32, frames: Option<u64>);

    /// The next stereo samples (interleaved).
    fn piece(&mut self, stereo: &[f32]);
}

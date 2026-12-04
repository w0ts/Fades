//! Audio that arrives while the track plays, block by block: stems while
//! separation runs (the plain mix is there from the start), or a track and
//! its stems while they decode. A worker fills each block once; the audio
//! thread only reads (one atomic load a frame).

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::{STEMS, Track};

/// Frames per block, at the track's rate.
pub const BLOCK: usize = 65_536;

/// One block of the four stems, interleaved stereo, `2 * BLOCK` samples each
/// (the last block of a track is shorter).
#[derive(Debug)]
pub struct StemBlock(pub [Box<[f32]>; STEMS]);

/// Blocks of `BLOCK` frames that arrive one by one: a worker fills each
/// block once; the audio thread only reads.
#[derive(Debug)]
pub struct Blocks<T> {
    frames: usize,
    slots: Box<[OnceLock<T>]>,
}

impl<T> Blocks<T> {
    pub fn new(frames: usize) -> Self {
        Self {
            frames,
            slots: (0..frames.div_ceil(BLOCK))
                .map(|_| OnceLock::new())
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The frames block `b` holds.
    pub fn frames_of(&self, b: usize) -> Range<usize> {
        let start = (b * BLOCK).min(self.frames);
        start..((b + 1) * BLOCK).min(self.frames)
    }

    /// Fills block `b` once. False when it was already filled or out of
    /// range.
    pub fn fill(&self, b: usize, block: T) -> bool {
        self.slots
            .get(b)
            .is_some_and(|slot| slot.set(block).is_ok())
    }

    #[inline]
    pub fn get(&self, b: usize) -> Option<&T> {
        self.slots.get(b).and_then(OnceLock::get)
    }

    pub fn ready(&self) -> usize {
        self.slots.iter().filter(|s| s.get().is_some()).count()
    }

    pub fn is_complete(&self) -> bool {
        self.slots.iter().all(|s| s.get().is_some())
    }

    /// Whether every frame from `from` to `to` is there (fractional frames;
    /// outside the track counts as there: it is silent).
    pub fn ready_between(&self, from: f64, to: f64) -> bool {
        let last = self.len();
        let block = |f: f64| ((f.max(0.0) as usize) / BLOCK).min(last);
        (block(from.min(to))..=block(from.max(to)))
            .take_while(|&b| b < last)
            .all(|b| self.get(b).is_some())
    }
}

/// The interleaved stereo frame `index` of a block list, silent where the
/// block is not there yet.
#[inline]
fn frame_in<T>(blocks: &Blocks<T>, index: isize, samples: impl Fn(&T) -> &[f32]) -> [f32; 2] {
    let Ok(i) = usize::try_from(index) else {
        return [0.0; 2];
    };
    let b = i / BLOCK;
    blocks.get(b).map_or([0.0; 2], |block| {
        let j = 2 * (i - b * BLOCK);
        samples(block)
            .get(j..j + 2)
            .map_or([0.0; 2], |f| [f[0], f[1]])
    })
}

#[derive(Debug)]
pub struct GrowingStems {
    mix: Arc<Track>,
    blocks: Blocks<Arc<StemBlock>>,
}

impl GrowingStems {
    pub fn new(mix: Arc<Track>) -> Self {
        Self {
            blocks: Blocks::new(mix.frames()),
            mix,
        }
    }

    pub fn mix(&self) -> &Track {
        &self.mix
    }

    pub fn mix_arc(&self) -> &Arc<Track> {
        &self.mix
    }

    pub fn blocks(&self) -> usize {
        self.blocks.len()
    }

    /// The frames block `b` holds.
    pub fn block_frames(&self, b: usize) -> Range<usize> {
        self.blocks.frames_of(b)
    }

    /// Fills block `b` once. False when it was already filled, out of range
    /// or of the wrong length.
    pub fn publish(&self, b: usize, block: Arc<StemBlock>) -> bool {
        let len = 2 * self.block_frames(b).len();
        if block.0.iter().any(|s| s.len() != len) {
            return false;
        }
        self.blocks.fill(b, block)
    }

    pub fn block(&self, b: usize) -> Option<&Arc<StemBlock>> {
        self.blocks.get(b)
    }

    pub fn is_ready(&self, b: usize) -> bool {
        self.block(b).is_some()
    }

    pub fn ready_blocks(&self) -> usize {
        self.blocks.ready()
    }

    pub fn is_complete(&self) -> bool {
        self.blocks.is_complete()
    }

    /// Whether the stems are there for every frame from `from` to `to`
    /// (fractional frames; outside the track counts as ready: it is silent).
    pub fn ready_between(&self, from: f64, to: f64) -> bool {
        self.blocks.ready_between(from, to)
    }

    /// Frame `index` of stem `stem`; silent where it is not separated yet.
    #[inline]
    pub fn stem_frame(&self, stem: usize, index: isize) -> [f32; 2] {
        frame_in(&self.blocks, index, |b| &b.0[stem])
    }

    /// The whole stem `stem` once every block is there.
    pub fn stem(&self, stem: usize) -> Option<Vec<f32>> {
        let mut all = Vec::with_capacity(2 * self.mix.frames());
        for b in 0..self.blocks() {
            all.extend_from_slice(&self.block(b)?.0[stem]);
        }
        Some(all)
    }
}

/// A track (one layer) or its stems (`STEMS` layers) whose audio arrives
/// while it already plays, block by block from the start: the decoding runs
/// ahead of the playhead. Once decoded, the whole track takes its place
/// (`Command::Complete`).
#[derive(Debug)]
pub struct GrowingTrack {
    id: u64,
    rate: u32,
    layers: usize,
    blocks: Blocks<Box<[Box<[f32]>]>>,
}

impl GrowingTrack {
    /// `frames`: the length the file states.
    pub fn new(rate: u32, frames: usize, layers: usize) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        assert!(rate > 0, "sample rate must be positive");
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            rate,
            layers,
            blocks: Blocks::new(frames),
        }
    }

    /// Tells this track apart from any other, for `Command::Complete`.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn frames(&self) -> usize {
        self.blocks.frames
    }

    pub fn layers(&self) -> usize {
        self.layers
    }

    pub fn blocks(&self) -> usize {
        self.blocks.len()
    }

    /// The frames block `b` holds.
    pub fn block_frames(&self, b: usize) -> Range<usize> {
        self.blocks.frames_of(b)
    }

    /// Fills block `b` once, one interleaved stereo slice per layer. False
    /// when it was already filled, out of range or of the wrong shape.
    pub fn publish(&self, b: usize, layers: Box<[Box<[f32]>]>) -> bool {
        let len = 2 * self.block_frames(b).len();
        if layers.len() != self.layers || layers.iter().any(|l| l.len() != len) {
            return false;
        }
        self.blocks.fill(b, layers)
    }

    pub fn is_ready(&self, b: usize) -> bool {
        self.blocks.get(b).is_some()
    }

    pub fn ready_between(&self, from: f64, to: f64) -> bool {
        self.blocks.ready_between(from, to)
    }

    /// Frame `index` of layer `layer`; silent where it is not decoded yet.
    #[inline]
    pub fn frame(&self, layer: usize, index: isize) -> [f32; 2] {
        frame_in(&self.blocks, index, |b| b.get(layer).map_or(&[][..], |l| l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn growing(frames: usize) -> GrowingStems {
        GrowingStems::new(Arc::new(Track::from_stereo(44_100, vec![0.5; 2 * frames])))
    }

    fn block(g: &GrowingStems, b: usize, value: f32) -> Arc<StemBlock> {
        let len = 2 * g.block_frames(b).len();
        Arc::new(StemBlock(std::array::from_fn(|s| {
            vec![value + s as f32; len].into_boxed_slice()
        })))
    }

    #[test]
    fn blocks_cover_the_track_and_the_last_is_short() {
        let g = growing(2 * BLOCK + 10);
        assert_eq!(g.blocks(), 3);
        assert_eq!(g.block_frames(2), 2 * BLOCK..2 * BLOCK + 10);
    }

    #[test]
    fn a_block_is_filled_once_and_must_fit() {
        let g = growing(BLOCK + 10);
        assert!(!g.publish(1, block(&g, 0, 1.0)), "wrong length");
        assert!(g.publish(1, block(&g, 1, 1.0)));
        assert!(!g.publish(1, block(&g, 1, 2.0)), "already filled");
        assert!(!g.publish(5, block(&g, 1, 2.0)), "out of range");
        assert_eq!(g.stem_frame(0, BLOCK as isize), [1.0; 2]);
        assert_eq!(g.stem_frame(3, BLOCK as isize + 9), [4.0; 2]);
    }

    #[test]
    fn stems_are_silent_until_their_block_is_there() {
        let g = growing(2 * BLOCK);
        assert_eq!(g.stem_frame(0, 5), [0.0; 2]);
        assert_eq!(g.stem_frame(0, -1), [0.0; 2]);
        g.publish(0, block(&g, 0, 0.25));
        assert_eq!(g.stem_frame(0, 5), [0.25; 2]);
        assert_eq!(g.stem_frame(0, BLOCK as isize), [0.0; 2]);
        assert_eq!(g.stem_frame(0, 4 * BLOCK as isize), [0.0; 2]);
    }

    #[test]
    fn readiness_spans_every_block_in_between() {
        let g = growing(3 * BLOCK);
        g.publish(0, block(&g, 0, 0.0));
        g.publish(2, block(&g, 2, 0.0));
        assert!(g.ready_between(0.0, BLOCK as f64 - 1.0));
        assert!(!g.ready_between(10.0, 2.0 * BLOCK as f64));
        assert!(g.ready_between(-500.0, 3.0), "before the start is silent");
        assert!(g.ready_between(2.5 * BLOCK as f64, 9.0 * BLOCK as f64));
        assert!(!g.is_complete());
        assert_eq!(g.ready_blocks(), 2);
        assert!(g.stem(0).is_none());
        g.publish(1, block(&g, 1, 0.0));
        assert!(g.is_complete());
        assert_eq!(g.stem(1).map(|s| s.len()), Some(6 * BLOCK));
    }

    fn layers(t: &GrowingTrack, b: usize, value: f32) -> Box<[Box<[f32]>]> {
        let len = 2 * t.block_frames(b).len();
        (0..t.layers())
            .map(|l| vec![value + l as f32; len].into_boxed_slice())
            .collect()
    }

    #[test]
    fn a_growing_track_is_silent_until_each_block_arrives() {
        let t = GrowingTrack::new(44_100, 2 * BLOCK + 10, 4);
        assert_eq!(
            (t.blocks(), t.frames(), t.sample_rate()),
            (3, 2 * BLOCK + 10, 44_100)
        );
        assert_eq!(t.frame(2, 3), [0.0; 2]);
        assert!(!t.publish(0, layers(&t, 2, 1.0)), "wrong length");
        assert!(
            !t.publish(0, vec![vec![0.0; 2 * BLOCK].into_boxed_slice()].into()),
            "one layer"
        );
        assert!(t.publish(0, layers(&t, 0, 1.0)));
        assert!(!t.publish(0, layers(&t, 0, 2.0)), "already filled");
        assert!(t.publish(2, layers(&t, 2, 5.0)));
        assert_eq!(t.frame(2, 3), [3.0; 2]);
        assert_eq!(t.frame(0, BLOCK as isize), [0.0; 2], "block 1 is missing");
        assert_eq!(t.frame(3, 2 * BLOCK as isize + 9), [8.0; 2]);
        assert_eq!(t.frame(0, -1), [0.0; 2]);
        assert!(t.ready_between(0.0, BLOCK as f64 - 1.0));
        assert!(!t.ready_between(0.0, BLOCK as f64));
        assert!(
            t.ready_between(2.0 * BLOCK as f64, 9.0 * BLOCK as f64),
            "past the end is silent"
        );
        assert_ne!(t.id(), GrowingTrack::new(44_100, 1, 1).id());
    }
}

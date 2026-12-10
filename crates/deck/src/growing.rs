//! Audio that arrives while the track plays, block by block: stems while
//! separation runs (the plain mix is there from the start), or a track and
//! its stems while they decode. A worker fills each block once; the audio
//! thread only reads (one atomic load a frame).

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::streamed::{BLOCK as FILE_BLOCK, Form, RawFile, Streamed};
use crate::{STEMS, Track};

// The stems' blocks are whole blocks of a raw file, so a stem block read
// back from one is the block that was written.
const _: () = assert!(BLOCK.is_multiple_of(FILE_BLOCK));

/// Frames per block, at the track's rate.
pub const BLOCK: usize = 65_536;

/// Largest value an `i16` stem sample takes (symmetric, so -32768 is unused).
const I16_PEAK: f32 = 32_767.0;

/// One block of the four stems, interleaved stereo, `2 * BLOCK` samples each
/// (the last block of a track is shorter). Held as `i16` with one gain per
/// stem, the stem's peak in the block over 32767, so a stem above 1.0 does not
/// clip and a quiet one keeps its resolution: half the memory of `f32`, and a
/// signal to quantisation noise ratio of about 90 dB at the block's peak
/// (lossy by design: the stems are separated, not a master).
#[derive(Debug)]
pub struct StemBlock {
    samples: [Box<[i16]>; STEMS],
    gains: [f32; STEMS],
}

impl StemBlock {
    /// Quantises four interleaved `f32` stems of the same length. Runs on a
    /// worker thread, never the audio thread.
    pub fn new(stems: [Box<[f32]>; STEMS]) -> Self {
        let quantised = stems.map(|s| quantise(&s));
        Self {
            gains: quantised.each_ref().map(|q| q.1),
            samples: quantised.map(|q| q.0),
        }
    }

    /// A block from its parts, as `samples` and `gains` give them back (a
    /// block read from a raw file).
    pub fn from_parts(samples: [Box<[i16]>; STEMS], gains: [f32; STEMS]) -> Self {
        Self { samples, gains }
    }

    /// The `i16` samples of stem `stem`, interleaved stereo.
    pub fn samples(&self, stem: usize) -> &[i16] {
        self.samples.get(stem).map_or(&[], |s| s)
    }

    /// The gain of each stem.
    pub fn gains(&self) -> [f32; STEMS] {
        self.gains
    }

    /// Samples per stem (twice the frames).
    pub fn len(&self) -> usize {
        self.samples[0].len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether all four stems hold the same number of samples.
    fn is_even(&self) -> bool {
        self.samples.iter().all(|s| s.len() == self.len())
    }

    /// Frame `j` (in frames, within the block) of stem `stem`; silent past
    /// the end. No allocation: one multiply per channel.
    #[inline]
    pub fn frame(&self, stem: usize, j: usize) -> [f32; 2] {
        let gain = self.gains[stem];
        self.samples[stem]
            .get(2 * j..2 * j + 2)
            .map_or([0.0; 2], |f| {
                [f32::from(f[0]) * gain, f32::from(f[1]) * gain]
            })
    }

    /// Stem `stem` back as `f32` (allocates: not for the audio thread).
    pub fn dequantised(&self, stem: usize) -> Vec<f32> {
        let gain = self.gains[stem];
        self.samples[stem]
            .iter()
            .map(|&q| f32::from(q) * gain)
            .collect()
    }

    /// Appends stem `stem` as `f32` to `out`.
    pub fn extend_dequantised(&self, stem: usize, out: &mut Vec<f32>) {
        let gain = self.gains[stem];
        out.extend(self.samples[stem].iter().map(|&q| f32::from(q) * gain));
    }

    /// Bytes the block holds.
    pub fn bytes(&self) -> usize {
        self.samples.iter().map(|s| 2 * s.len()).sum()
    }
}

/// `i16` samples and the gain that brings them back: peak / 32767 (0 for a
/// silent or non-finite block, which then reads as silence).
fn quantise(x: &[f32]) -> (Box<[i16]>, f32) {
    let peak = x
        .iter()
        .filter(|v| v.is_finite())
        .fold(0.0_f32, |m, v| m.max(v.abs()));
    if peak <= 0.0 {
        return (vec![0; x.len()].into_boxed_slice(), 0.0);
    }
    let gain = peak / I16_PEAK;
    let inv = I16_PEAK / peak;
    let q = x
        .iter()
        .map(|&v| (v * inv).round().clamp(-I16_PEAK, I16_PEAK) as i16)
        .collect();
    (q, gain)
}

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

/// What `GrowingStems` asks of its list of blocks, whatever they hold.
trait BlockList {
    fn count(&self) -> usize;
    fn frames(&self, b: usize) -> Range<usize>;
    fn filled(&self, b: usize) -> bool;
}

impl<T> BlockList for Blocks<T> {
    fn count(&self) -> usize {
        self.len()
    }

    fn frames(&self, b: usize) -> Range<usize> {
        self.frames_of(b)
    }

    fn filled(&self, b: usize) -> bool {
        self.get(b).is_some()
    }
}

/// Writes a block of stems covering `frames` to `file`, as the file's
/// blocks it spans (each with the block's gains, so it reads back the same).
fn write_stems(file: &RawFile, frames: Range<usize>, block: &StemBlock) -> std::io::Result<()> {
    let layout = *file.layout();
    let first = frames.start / FILE_BLOCK;
    for b in first..frames.end.div_ceil(FILE_BLOCK) {
        let span = layout.block_frames(b);
        let part = 2 * (span.start - frames.start)..2 * (span.end - frames.start);
        let stems = std::array::from_fn(|s| block.samples(s).get(part.clone()).unwrap_or(&[]));
        file.write_stems(b, block.gains(), stems)?;
    }
    Ok(())
}

/// The block of stems covering `frames`, read back from `file`.
fn read_stems(file: &RawFile, frames: Range<usize>) -> std::io::Result<StemBlock> {
    let mut samples: [Vec<i16>; STEMS] = Default::default();
    let mut gains = [0.0; STEMS];
    for b in frames.start / FILE_BLOCK..frames.end.div_ceil(FILE_BLOCK) {
        let (g, parts) = file.read_stems(b)?;
        gains = g;
        for (all, part) in samples.iter_mut().zip(parts) {
            all.extend(part);
        }
    }
    Ok(StemBlock::from_parts(
        samples.map(Vec::into_boxed_slice),
        gains,
    ))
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
    /// The stems go to a raw file instead of `blocks` (the deck streams
    /// them): `published` marks the blocks written.
    file: Option<Arc<Streamed>>,
    published: Blocks<()>,
}

impl GrowingStems {
    pub fn new(mix: Arc<Track>) -> Self {
        Self {
            blocks: Blocks::new(mix.frames()),
            published: Blocks::new(0),
            file: None,
            mix,
        }
    }

    /// Stems written to `file` as they are published and played from it (a
    /// `Stems16` file of the mix's length and rate), the same bits as in
    /// memory. `None` when the file does not fit the mix.
    pub fn streamed(mix: Arc<Track>, file: Arc<Streamed>) -> Option<Self> {
        let layout = *file.raw().layout();
        let fits = layout.form == Form::Stems16
            && layout.layers == STEMS
            && layout.frames == mix.frames()
            && layout.rate == mix.sample_rate();
        fits.then(|| Self {
            blocks: Blocks::new(0),
            published: Blocks::new(mix.frames()),
            file: Some(file),
            mix,
        })
    }

    /// The raw file the stems stream from, when they do.
    pub fn streams(&self) -> Option<&Arc<Streamed>> {
        self.file.as_ref()
    }

    /// The blocks' list (what is published), whichever store holds them.
    fn done(&self) -> &dyn BlockList {
        if self.file.is_some() {
            &self.published
        } else {
            &self.blocks
        }
    }

    pub fn mix(&self) -> &Track {
        &self.mix
    }

    pub fn mix_arc(&self) -> &Arc<Track> {
        &self.mix
    }

    pub fn blocks(&self) -> usize {
        self.done().count()
    }

    /// The frames block `b` holds.
    pub fn block_frames(&self, b: usize) -> Range<usize> {
        self.done().frames(b)
    }

    /// Fills block `b` once (in memory, or written to the raw file). False
    /// when it was already filled, out of range, of the wrong length, or
    /// could not be written.
    pub fn publish(&self, b: usize, block: Arc<StemBlock>) -> bool {
        let len = 2 * self.block_frames(b).len();
        if !block.is_even() || block.len() != len || b >= self.blocks() {
            return false;
        }
        let Some(file) = &self.file else {
            return self.blocks.fill(b, block);
        };
        if self.is_ready(b) {
            return false;
        }
        if let Err(e) = write_stems(file.raw(), self.block_frames(b), &block) {
            log::warn!("streaming: cannot write stems block {b}: {e}");
            return false;
        }
        self.published.fill(b, ())
    }

    /// Block `b` once it is there (read back from the raw file when the
    /// stems stream: allocates, never on the audio thread).
    pub fn block(&self, b: usize) -> Option<Arc<StemBlock>> {
        let Some(file) = &self.file else {
            return self.blocks.get(b).cloned();
        };
        if !self.is_ready(b) {
            return None;
        }
        read_stems(file.raw(), self.block_frames(b))
            .map_err(|e| log::warn!("streaming: cannot read stems block {b}: {e}"))
            .ok()
            .map(Arc::new)
    }

    pub fn is_ready(&self, b: usize) -> bool {
        self.done().filled(b)
    }

    pub fn ready_blocks(&self) -> usize {
        (0..self.blocks()).filter(|&b| self.is_ready(b)).count()
    }

    pub fn is_complete(&self) -> bool {
        (0..self.blocks()).all(|b| self.is_ready(b))
    }

    /// Whether the stems can play every frame from `from` to `to`
    /// (fractional frames; outside the track counts as ready: it is
    /// silent): separated, and in the pool when they stream.
    pub fn ready_between(&self, from: f64, to: f64) -> bool {
        match &self.file {
            Some(file) => file.resident_between(from, to),
            None => self.blocks.ready_between(from, to),
        }
    }

    /// Frame `index` of stem `stem`; silent where it is not separated yet.
    #[inline]
    pub fn stem_frame(&self, stem: usize, index: isize) -> [f32; 2] {
        if let Some(file) = &self.file {
            return file.frame(stem, index);
        }
        let Ok(i) = usize::try_from(index) else {
            return [0.0; 2];
        };
        let b = i / BLOCK;
        self.blocks
            .get(b)
            .map_or([0.0; 2], |block| block.frame(stem, i - b * BLOCK))
    }

    /// The whole stem `stem` as `f32` once every block is there (for the
    /// encoder: allocates, never on the audio thread).
    pub fn stem(&self, stem: usize) -> Option<Vec<f32>> {
        let mut all = Vec::with_capacity(2 * self.mix.frames());
        for b in 0..self.blocks() {
            self.block(b)?.extend_dequantised(stem, &mut all);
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
        Arc::new(StemBlock::new(std::array::from_fn(|s| {
            vec![value + s as f32; len].into_boxed_slice()
        })))
    }

    /// The `i16` storage is lossy: within one step (peak / 32767) of the
    /// value, which for these test values is far below this.
    fn near(a: [f32; 2], v: f32) {
        assert!(a.iter().all(|x| (x - v).abs() < 1e-4), "{a:?} vs {v}");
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
        near(g.stem_frame(0, BLOCK as isize), 1.0);
        near(g.stem_frame(3, BLOCK as isize + 9), 4.0);
    }

    #[test]
    fn stems_are_silent_until_their_block_is_there() {
        let g = growing(2 * BLOCK);
        assert_eq!(g.stem_frame(0, 5), [0.0; 2]);
        assert_eq!(g.stem_frame(0, -1), [0.0; 2]);
        g.publish(0, block(&g, 0, 0.25));
        near(g.stem_frame(0, 5), 0.25);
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

    /// A loud, real-like signal: two partials and a little noise, peaking
    /// above 1.0.
    fn loud(len: usize) -> Vec<f32> {
        let mut seed = 12_345_u32;
        (0..len)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                let t = (i / 2) as f32 / 44_100.0;
                1.6 * (t * 440.0 * std::f32::consts::TAU).sin()
                    + 0.4 * (t * 3_100.0 * std::f32::consts::TAU).sin()
                    + 0.05 * noise
            })
            .collect()
    }

    fn one(stem: Vec<f32>) -> StemBlock {
        let b = stem.clone().into_boxed_slice();
        StemBlock::new([b.clone(), b.clone(), b, stem.into_boxed_slice()])
    }

    #[test]
    fn the_round_trip_stays_within_one_step_and_does_not_clip() {
        let x = loud(2 * BLOCK);
        let peak = x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(peak > 1.5, "the signal goes above 1.0");
        let back = one(x.clone()).dequantised(0);
        let step = peak / 32_767.0;
        let worst = x
            .iter()
            .zip(&back)
            .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(worst <= step * 0.51, "worst {worst} step {step}");
        let back_peak = back.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!((back_peak - peak).abs() <= step, "the peak is kept");
        let (sig, err) = x
            .iter()
            .zip(&back)
            .fold((0.0_f64, 0.0_f64), |(s, e), (a, b)| {
                (s + f64::from(*a).powi(2), e + f64::from(a - b).powi(2))
            });
        let snr = 10.0 * (sig / err).log10();
        println!("round trip SNR {snr:.1} dB");
        assert!(snr > 85.0, "SNR {snr}");
    }

    #[test]
    fn a_quiet_block_keeps_its_resolution_and_silence_stays_silent() {
        let quiet: Vec<f32> = loud(2 * 1_000).iter().map(|v| v * 1e-3).collect();
        let back = one(quiet.clone()).dequantised(1);
        let peak = quiet.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            quiet
                .iter()
                .zip(&back)
                .all(|(a, b)| (a - b).abs() <= peak / 32_767.0)
        );
        let silent = one(vec![0.0; 100]);
        assert_eq!(silent.dequantised(0), vec![0.0; 100]);
        assert_eq!(silent.frame(2, 3), [0.0; 2]);
        let odd = one(vec![f32::NAN, 0.5, f32::INFINITY, -0.5]);
        assert!(odd.dequantised(0).iter().all(|v| v.is_finite()));
    }

    #[test]
    fn a_block_takes_half_the_memory_of_f32() {
        let b = one(vec![0.1; 2 * BLOCK]);
        assert_eq!(b.bytes(), STEMS * 2 * 2 * BLOCK);
        assert_eq!(b.bytes() * 2, STEMS * 4 * 2 * BLOCK);
    }

    #[test]
    fn stem_returns_the_dequantised_whole_for_the_encoder() {
        let g = growing(2 * BLOCK);
        let x = loud(4 * BLOCK);
        for b in 0..2 {
            let half = x[2 * b * BLOCK..2 * (b + 1) * BLOCK].to_vec();
            assert!(g.publish(b, Arc::new(one(half))));
        }
        let whole = g.stem(2).expect("complete");
        assert_eq!(whole.len(), x.len());
        assert!(whole.iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    fn stems_file(frames: usize, rate: u32) -> Arc<Streamed> {
        use crate::streamed::{Layout, SLOTS};
        let layout = Layout {
            rate,
            frames,
            layers: STEMS,
            form: Form::Stems16,
        };
        let path = crate::streamed::raw::tests::temp_path("growing");
        let raw = Arc::new(RawFile::create(path, layout).unwrap());
        Arc::new(Streamed::new(raw, 0..STEMS, SLOTS))
    }

    #[test]
    fn streamed_stems_play_the_same_bits_as_in_memory() {
        let frames = BLOCK + 3_000;
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.5; 2 * frames]));
        let ram = GrowingStems::new(Arc::clone(&mix));
        let stream = stems_file(frames, 44_100);
        let file = GrowingStems::streamed(Arc::clone(&mix), Arc::clone(&stream)).unwrap();
        assert!(Arc::ptr_eq(file.streams().unwrap(), &stream));
        for b in 0..2 {
            let len = 2 * ram.block_frames(b).len();
            let x = loud(len);
            let block = Arc::new(StemBlock::new(std::array::from_fn(|s| {
                x.iter().map(|v| v * (s + b + 1) as f32 * 0.3).collect()
            })));
            assert!(ram.publish(b, Arc::clone(&block)));
            assert!(file.publish(b, block));
        }
        assert!(!file.publish(1, ram.block(1).unwrap()), "already written");
        assert!(file.is_complete() && file.ready_blocks() == 2);
        assert!(!file.ready_between(0.0, 10.0), "not in the pool yet");
        stream.step();
        assert!(file.ready_between(0.0, frames as f64));
        for i in (0..frames)
            .step_by(997)
            .chain([frames - 1, BLOCK, BLOCK - 1])
        {
            for s in 0..STEMS {
                let (a, b) = (
                    ram.stem_frame(s, i as isize),
                    file.stem_frame(s, i as isize),
                );
                assert_eq!(
                    a.map(f32::to_bits),
                    b.map(f32::to_bits),
                    "frame {i} stem {s}"
                );
            }
        }
        let (a, b) = (ram.block(1).unwrap(), file.block(1).unwrap());
        assert_eq!(a.gains(), b.gains());
        assert!((0..STEMS).all(|s| a.samples(s) == b.samples(s)));
        assert_eq!(ram.stem(2), file.stem(2));
    }

    #[test]
    fn a_file_that_does_not_fit_the_mix_is_refused() {
        let mix = Arc::new(Track::from_stereo(44_100, vec![0.0; 2 * 100]));
        assert!(GrowingStems::streamed(Arc::clone(&mix), stems_file(101, 44_100)).is_none());
        assert!(GrowingStems::streamed(mix, stems_file(100, 48_000)).is_none());
    }

    /// The cost the audio thread pays for the conversion: one frame read,
    /// 2 multiplies. Prints the time of 2048 reads (one callback of 256
    /// frames and 8 stem reads); the budget is 5.8 ms.
    #[test]
    fn reading_a_callback_of_stems_is_cheap() {
        let g = growing(BLOCK);
        assert!(g.publish(0, Arc::new(one(loud(2 * BLOCK)))));
        let start = std::time::Instant::now();
        let mut acc = 0.0_f32;
        let rounds = 2_000;
        for r in 0..rounds {
            for f in 0..256 {
                for s in 0..STEMS {
                    let fr = g.stem_frame(s, ((r * 256 + f) % BLOCK) as isize);
                    acc += fr[0] + fr[1];
                }
            }
        }
        let per_callback = start.elapsed() / rounds as u32;
        println!("256 frames x 4 stems read: {per_callback:?} (acc {acc})");
        assert!(per_callback.as_micros() < 2_000, "{per_callback:?}");
    }
}

//! Where each block of a deck's raw file lies: pure arithmetic.
//!
//! A raw file holds a deck's audio block by block; within a block, every
//! layer's frames one after the other, so one read fetches a block of all
//! the layers the deck plays.

use std::ops::Range;

/// Frames per block of a raw file: the unit the file is read in, and what
/// one slot of the pool holds. 8,192 frames is 186 ms at 44.1 kHz: small
/// enough that a hot cue costs little of the pool, large enough that the
/// reader makes about 30 reads a second for four decks of five layers.
pub const BLOCK: usize = 8_192;

/// How the samples are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Interleaved stereo `f32` for each layer (the mix, decoded stems).
    F32,
    /// Four stems as `i16` with one gain each (`StemBlock`): per block,
    /// the four gains (`f32`), then each stem's interleaved samples.
    Stems16,
}

/// What a raw file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub rate: u32,
    pub frames: usize,
    pub layers: usize,
    pub form: Form,
}

impl Layout {
    pub fn blocks(&self) -> usize {
        self.frames.div_ceil(BLOCK)
    }

    /// The frames block `b` holds (the last block is shorter).
    pub fn block_frames(&self, b: usize) -> Range<usize> {
        let start = (b * BLOCK).min(self.frames);
        start..((b + 1) * BLOCK).min(self.frames)
    }

    /// Bytes a block of `n` frames takes.
    pub fn block_bytes(&self, n: usize) -> usize {
        match self.form {
            Form::F32 => self.layers * 2 * n * 4,
            Form::Stems16 => self.layers * 4 + self.layers * 2 * n * 2,
        }
    }

    /// Where block `b` starts in the file: every block before it is whole.
    pub fn offset(&self, b: usize) -> u64 {
        (b * self.block_bytes(BLOCK)) as u64
    }

    /// The bytes the whole file takes.
    pub fn file_bytes(&self) -> u64 {
        let last = self.blocks().saturating_sub(1);
        self.offset(last) + self.block_bytes(self.block_frames(last).len()) as u64
    }

    /// The bytes of `layers` within a block of `n` frames, from the block's
    /// start: what a read of only those layers fetches. Every layer of a
    /// `Stems16` block is read (the gains come first).
    pub fn layer_bytes(&self, n: usize, layers: Range<usize>) -> Range<usize> {
        match self.form {
            Form::F32 => layers.start * 2 * n * 4..layers.end * 2 * n * 4,
            Form::Stems16 => 0..self.block_bytes(n),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(frames: usize, layers: usize, form: Form) -> Layout {
        Layout {
            rate: 44_100,
            frames,
            layers,
            form,
        }
    }

    #[test]
    fn blocks_cover_the_track_and_the_last_is_short() {
        let l = layout(2 * BLOCK + 10, 1, Form::F32);
        assert_eq!(l.blocks(), 3);
        assert_eq!(l.block_frames(2), 2 * BLOCK..2 * BLOCK + 10);
        assert_eq!(l.block_frames(5), l.frames..l.frames);
    }

    #[test]
    fn a_block_of_f32_layers_lies_layer_after_layer() {
        let l = layout(2 * BLOCK + 10, 5, Form::F32);
        let whole = 5 * 2 * BLOCK * 4;
        assert_eq!(l.block_bytes(BLOCK), whole);
        assert_eq!(l.offset(2), 2 * whole as u64);
        assert_eq!(l.file_bytes(), 2 * whole as u64 + 5 * 2 * 10 * 4);
        assert_eq!(l.layer_bytes(10, 1..5), 80..400);
    }

    #[test]
    fn a_block_of_i16_stems_holds_four_gains_and_half_the_bytes() {
        let l = layout(BLOCK + 3, 4, Form::Stems16);
        assert_eq!(l.block_bytes(BLOCK), 16 + 4 * 2 * BLOCK * 2);
        assert_eq!(l.file_bytes(), l.block_bytes(BLOCK) as u64 + 16 + 48);
        assert_eq!(l.layer_bytes(3, 1..2), 0..64, "the whole block");
    }

    #[test]
    fn an_empty_track_takes_no_bytes() {
        let l = layout(0, 1, Form::F32);
        assert_eq!((l.blocks(), l.file_bytes()), (0, 0));
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! An Overbridge box's audio blocks (interface 1 alt 3 EP 0x83 IN,
//! interface 2 alt 3 EP 0x03 OUT), for boxes of protocol version 2 and 2.1.
//!
//! Layout and sample format ported from Overwitch's `src/engine.c` /
//! `src/engine.h` (<https://github.com/dagargo/overwitch>, commit
//! 2412fe69497d0ded49c1536dc434df18d21be65d). Overwitch is licensed under
//! the GNU General Public License, version 3 or (at your option) any later
//! version (GPL-3.0-or-later); this file is under the same licence. Credit
//! also in `NOTICE`. Those two source files carry this notice:
//!
//! > Copyright (C) 2019 Stefan Rehm
//! > Copyright (C) 2021 David García Goñi
//! > Copyright (C) 2026 Ladislav Rauch
//! > Copyright (C) 2026 Zach Denton
//! >
//! > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//! > documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//! > the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//! > to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//! >
//! > The above copyright notice and this permission notice shall be included in all copies or substantial portions
//! > of the Software.
//! >
//! > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//! > THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! > AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
//! > CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//! > IN THE SOFTWARE.
//!
//! Block (all big-endian): `u16 header | u16 frame counter | 28 private
//! bytes | 7 frames`. IN header 0x0700; OUT header 0x07ff, the counter += 7
//! per block. A Digitone II IN frame = 42 channels: 14 of 4 bytes then 28 of
//! 3 bytes. A "version 2.1" box carries 24 bits in the LOW three bytes of a
//! 4-byte sample (bytes 1..3 as a 24-bit big-endian value); a 3-byte sample
//! is that 24-bit value directly; a version-2 4-byte sample is a 32-bit
//! big-endian value. OUT samples are written the same way. The private
//! bytes are written zero unless the sink fills them (`out_transfer_for`).

use super::devices::{
    DIGITONE_II, Device, V2_BLOCK_HEADER_LEN, V2_FRAMES_PER_BLOCK, Version, names,
};

// The Digitone II's layout. Every other box goes through the `*_for`
// functions with its `devices::Device`.

/// Frames per block, both directions.
pub const FRAMES_PER_BLOCK: usize = V2_FRAMES_PER_BLOCK;
pub const IN_CHANNELS: usize = DIGITONE_II.ins.len();
pub const OUT_CHANNELS: usize = DIGITONE_II.outs.len();
pub const PRIVATE_LEN: usize = 28;
pub const BLOCK_HEADER_LEN: usize = V2_BLOCK_HEADER_LEN;
pub const IN_HEADER: u16 = 0x0700;
pub const OUT_HEADER: u16 = 0x07ff;
/// Channels 0..14 are 4 bytes on the wire, 14..42 are 3 bytes.
pub const IN_WIDE_CHANNELS: usize = DIGITONE_II.wide_ins();
pub const IN_FRAME_LEN: usize = DIGITONE_II.in_frame_len();
pub const OUT_FRAME_LEN: usize = DIGITONE_II.out_frame_len();
/// 32 + 7 x 140 = 1,012 B = EP 0x83's wMaxPacketSize at alt 3.
pub const IN_BLOCK_LEN: usize = DIGITONE_II.in_block_len();
/// 32 + 7 x 32 = 256 B = EP 0x03's wMaxPacketSize at alt 3.
pub const OUT_BLOCK_LEN: usize = DIGITONE_II.out_block_len();
pub const SAMPLE_RATE: f64 = 48_000.0;
const FULL_SCALE: f32 = 8_388_608.0; // 2^23
/// A version-2 4-byte sample is a 32-bit value.
const FULL_SCALE_32: f64 = 2_147_483_648.0; // 2^31

/// The 42 channels the DN2 sends, in wire order (Overwitch's device list for pid 0x0b34).
pub const IN_CHANNEL_NAMES: [&str; IN_CHANNELS] = names(DIGITONE_II.ins);
/// The 8 channels the DN2 takes (Overwitch: Main L/R, Delay, Reverb, Chorus inputs).
pub const OUT_CHANNEL_NAMES: [&str; OUT_CHANNELS] = names(DIGITONE_II.outs);
const _: () =
    assert!(BLOCK_HEADER_LEN == 4 + PRIVATE_LEN && IN_BLOCK_LEN == 1012 && OUT_BLOCK_LEN == 256);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockError {
    Short(usize),
    Header(u16),
}

/// A 24-bit big-endian two's-complement value as f32 in [-1, 1).
#[inline]
fn s24(b: &[u8]) -> f32 {
    let v = i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8;
    v as f32 / FULL_SCALE
}

#[inline]
fn to_s24(x: f32) -> i32 {
    ((x.clamp(-1.0, 1.0) * FULL_SCALE) as i32).clamp(-(1 << 23), (1 << 23) - 1)
}

/// A version-2 sample as 32 bits, clipped.
#[inline]
fn to_s32(x: f32) -> i32 {
    (f64::from(x.clamp(-1.0, 1.0)) * FULL_SCALE_32).clamp(f64::from(i32::MIN), f64::from(i32::MAX))
        as i32
}

/// The DN2 sends IN header 0x0700 (measured); Overwitch never reads the header, so a version-2 box's is not checked.
const fn checks_in_header(dev: &Device) -> bool {
    matches!(dev.version, Version::V2_1)
}

/// One sample of 3 or 4 bytes as f32 in [-1, 1), as `version` packs it (Overwitch's
/// `ow_engine_read_usb_input_blocks_v2`): 3 bytes = 24-bit big-endian; 4 bytes in 2.1 = the last three as 24-bit
/// big-endian (the first is ignored); 4 bytes in 2 = 32-bit big-endian.
#[inline]
fn sample_in(version: Version, b: &[u8]) -> f32 {
    match (b.len(), version) {
        (4, Version::V2_1) => s24(&b[1..4]),
        (4, _) => (f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])) / FULL_SCALE_32) as f32,
        _ => s24(&b[..3]),
    }
}

/// One sample into 3 or 4 bytes (Overwitch's `ow_engine_write_usb_output_blocks_v2`): 2.1 writes a sign-extended
/// 24-bit value into 4 bytes, 2 a 32-bit value; 3 bytes take the 24-bit value.
#[inline]
fn sample_out(version: Version, x: f32, out: &mut [u8]) {
    match (out.len(), version) {
        (4, Version::V2_1) => out.copy_from_slice(&to_s24(x).to_be_bytes()),
        (4, _) => out.copy_from_slice(&to_s32(x).to_be_bytes()),
        _ => out[..3].copy_from_slice(&to_s24(x).to_be_bytes()[1..]),
    }
}

/// Decode one IN block of the DN2 into `out` (7 x 42 samples, frame-interleaved); returns its frame counter.
pub fn decode_in_block(
    block: &[u8],
    out: &mut [f32; FRAMES_PER_BLOCK * IN_CHANNELS],
) -> Result<u16, BlockError> {
    decode_in_block_for(&DIGITONE_II, block, out)
}

/// Decode one IN block of `dev` (version 2 or 2.1) into `out` (7 x its input channels, frame-interleaved; `out` must
/// hold them); returns its frame counter.
pub fn decode_in_block_for(dev: &Device, block: &[u8], out: &mut [f32]) -> Result<u16, BlockError> {
    assert!(
        dev.supported() && out.len() >= FRAMES_PER_BLOCK * dev.ins.len(),
        "decode_in_block_for: {} or a short buffer",
        dev.name
    );
    if block.len() < dev.in_block_len() {
        return Err(BlockError::Short(block.len()));
    }
    let header = u16::from_be_bytes([block[0], block[1]]);
    if checks_in_header(dev) && header != IN_HEADER {
        return Err(BlockError::Header(header));
    }
    let counter = u16::from_be_bytes([block[2], block[3]]);
    let mut s = BLOCK_HEADER_LEN;
    let mut i = 0;
    for _ in 0..FRAMES_PER_BLOCK {
        for t in dev.ins {
            let w = t.bytes as usize;
            out[i] = sample_in(dev.version, &block[s..s + w]);
            s += w;
            i += 1;
        }
    }
    Ok(counter)
}

/// Encode one OUT block of the DN2 (7 x 8 samples, frame-interleaved) with its counter.
pub fn encode_out_block(counter: u16, frames: &[f32], out: &mut [u8]) {
    encode_out_block_for(&DIGITONE_II, counter, frames, out);
}

/// Encode one OUT block of `dev` (7 x its output channels, frame-interleaved) with its counter.
pub fn encode_out_block_for(dev: &Device, counter: u16, frames: &[f32], out: &mut [u8]) {
    // the private bytes: zero, as Overwitch sends them; `out_transfer` lets the sink fill them
    let n = dev.outs.len();
    debug_assert!(out.len() >= dev.out_block_len() && frames.len() >= FRAMES_PER_BLOCK * n);
    out[..2].copy_from_slice(&OUT_HEADER.to_be_bytes());
    out[2..4].copy_from_slice(&counter.to_be_bytes());
    out[4..BLOCK_HEADER_LEN].fill(0);
    let mut at = BLOCK_HEADER_LEN;
    for (k, x) in frames[..FRAMES_PER_BLOCK * n].iter().enumerate() {
        let w = dev.outs[k % n].bytes as usize;
        sample_out(dev.version, *x, &mut out[at..at + w]);
        at += w;
    }
}

/// This OUT transfer of the DN2 cannot harm (`out_is_safe_for`).
pub fn out_is_safe(buf: &[u8]) -> bool {
    out_is_safe_for(&DIGITONE_II, buf)
}

/// This OUT transfer cannot harm: whole blocks that begin with 07 (80 and more makes the DN2 write outside its buffer), a mark
/// on one of the block's 7 frames or none, every audio byte (from 32 on) zero.
pub fn out_is_safe_for(dev: &Device, buf: &[u8]) -> bool {
    let len = dev.out_block_len();
    let blocks = buf.chunks_exact(len);
    blocks.remainder().is_empty()
        && blocks.into_iter().all(|b| {
            b[0] == OUT_HEADER.to_be_bytes()[0]
                && (b[1] == 0xff || b[1] <= 24 && b[1] % 4 == 0)
                && b[BLOCK_HEADER_LEN..].iter().all(|x| *x == 0)
        })
}

/// `out_transfer_for` the DN2.
pub fn out_transfer(
    buf: &mut [u8],
    blocks: usize,
    counter: &mut u16,
    private: impl FnMut(&mut [u8; PRIVATE_LEN]) -> u8,
) {
    out_transfer_for(&DIGITONE_II, buf, blocks, counter, private);
}

/// `silence_transfer_for`, with each block's private bytes and the header's second byte from `private` (ff = no message).
pub fn out_transfer_for(
    dev: &Device,
    buf: &mut [u8],
    blocks: usize,
    counter: &mut u16,
    mut private: impl FnMut(&mut [u8; PRIVATE_LEN]) -> u8,
) {
    silence_transfer_for(dev, buf, blocks, counter);
    for b in buf.chunks_exact_mut(dev.out_block_len()).take(blocks) {
        let mut p = [0; PRIVATE_LEN];
        b[1] = private(&mut p);
        b[4..BLOCK_HEADER_LEN].copy_from_slice(&p);
    }
}

/// `silence_transfer_for` the DN2.
pub fn silence_transfer(buf: &mut [u8], blocks: usize, counter: &mut u16) {
    silence_transfer_for(&DIGITONE_II, buf, blocks, counter);
}

/// Fill a whole OUT transfer with silent blocks; the counter runs on (+7 a block).
pub fn silence_transfer_for(dev: &Device, buf: &mut [u8], blocks: usize, counter: &mut u16) {
    // silence for up to 64 output channels (no box in the table takes more than 12)
    const ZERO: [f32; FRAMES_PER_BLOCK * 64] = [0.0; FRAMES_PER_BLOCK * 64];
    let len = dev.out_block_len();
    for b in 0..blocks {
        encode_out_block_for(dev, *counter, &ZERO, &mut buf[b * len..(b + 1) * len]);
        *counter = counter.wrapping_add(FRAMES_PER_BLOCK as u16);
    }
}

/// Follows the IN frame counter (+7 per block, wrapping at 16 bits): blocks lost between two received ones, and
/// jumps that are not a multiple of 7 (the counter is not what we think it is).
#[derive(Debug, Default, Clone)]
pub struct CounterTracker {
    last: Option<u16>,
    pub blocks: u64,
    pub lost: u64,
    pub jumps: u64,
}

impl CounterTracker {
    /// Note one received block; returns the blocks lost just before it.
    pub fn note(&mut self, counter: u16) -> u64 {
        self.blocks += 1;
        let lost = match self.last {
            None => 0,
            Some(prev) => {
                let step = counter.wrapping_sub(prev);
                if step == FRAMES_PER_BLOCK as u16 {
                    0
                } else if step != 0 && step % FRAMES_PER_BLOCK as u16 == 0 && step < 0x8000 {
                    u64::from(step / FRAMES_PER_BLOCK as u16 - 1)
                } else {
                    self.jumps += 1;
                    0
                }
            }
        };
        self.lost += lost;
        self.last = Some(counter);
        lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_the_endpoints() {
        assert_eq!(IN_FRAME_LEN, 140);
        assert_eq!(IN_BLOCK_LEN, 1012);
        assert_eq!(OUT_BLOCK_LEN, 256);
        assert_eq!(IN_CHANNEL_NAMES.len(), 42);
    }

    /// A hand-built IN block: every channel's 24-bit value = (frame + 1) * 1000 * (+1 / -1 by channel parity) + ch,
    /// 4-byte channels with a junk first byte (must be ignored), 3-byte channels plain.
    fn block(counter: u16) -> (Vec<u8>, Vec<f32>) {
        let mut b = vec![0x07, 0x00];
        b.extend_from_slice(&counter.to_be_bytes());
        b.extend((0..PRIVATE_LEN).map(|i| 0xa0 + i as u8));
        let mut want = Vec::new();
        for f in 0..FRAMES_PER_BLOCK {
            for ch in 0..IN_CHANNELS {
                let sign = if ch % 2 == 0 { 1 } else { -1 };
                let v: i32 = sign * ((f as i32 + 1) * 1000) + ch as i32;
                let be = v.to_be_bytes(); // [sign ext, hi, mid, lo]
                if ch < IN_WIDE_CHANNELS {
                    b.push(0x5a);
                }
                b.extend_from_slice(&be[1..]);
                want.push(v as f32 / 8_388_608.0);
            }
        }
        (b, want)
    }

    #[test]
    fn decodes_a_hand_built_block() {
        let (b, want) = block(0x1234);
        assert_eq!(b.len(), IN_BLOCK_LEN);
        let mut out = [0f32; FRAMES_PER_BLOCK * IN_CHANNELS];
        assert_eq!(decode_in_block(&b, &mut out), Ok(0x1234));
        assert_eq!(out.to_vec(), want);
    }

    #[test]
    fn full_scale_and_sign() {
        let (mut b, _) = block(0);
        let at = BLOCK_HEADER_LEN; // frame 0, Main L (4 bytes)
        b[at..at + 4].copy_from_slice(&[0x00, 0x80, 0x00, 0x00]);
        let at3 = BLOCK_HEADER_LEN + IN_WIDE_CHANNELS * 4; // frame 0, T7 L (3 bytes)
        b[at3..at3 + 3].copy_from_slice(&[0x7f, 0xff, 0xff]);
        let mut out = [0f32; FRAMES_PER_BLOCK * IN_CHANNELS];
        decode_in_block(&b, &mut out).unwrap();
        assert_eq!(out[0], -1.0);
        assert!((out[IN_WIDE_CHANNELS] - (1.0 - 1.0 / 8_388_608.0)).abs() < 1e-9);
    }

    #[test]
    fn rejects_short_and_foreign_blocks() {
        let (mut b, _) = block(0);
        let mut out = [0f32; FRAMES_PER_BLOCK * IN_CHANNELS];
        assert_eq!(
            decode_in_block(&b[..1000], &mut out),
            Err(BlockError::Short(1000))
        );
        b[1] = 0xff;
        assert_eq!(
            decode_in_block(&b, &mut out),
            Err(BlockError::Header(0x07ff))
        );
    }

    #[test]
    fn private_bytes_never_become_sound() {
        let (mut buf, mut counter, mut n) = (vec![0xaa; 24 * OUT_BLOCK_LEN], 0, 0);
        out_transfer(&mut buf, 24, &mut counter, |p| {
            p.fill(0xee);
            n += 1;
            (n % 7) << 2
        });
        assert!(n == 24 && counter == 168 && out_is_safe(&buf));
        for (k, b) in buf.chunks(OUT_BLOCK_LEN).enumerate() {
            assert_eq!(
                (b[0], b[1], &b[2..4]),
                (7, (k as u8 + 1) % 7 * 4, &(7 * k as u16).to_be_bytes()[..])
            );
            assert!(b[4..32].iter().all(|x| *x == 0xee) && b[32..].iter().all(|x| *x == 0));
        }
        for at in [32, 255, OUT_BLOCK_LEN + 32, 24 * OUT_BLOCK_LEN - 1] {
            let mut bad = buf.clone();
            bad[at] = 1;
            assert!(!out_is_safe(&bad), "byte {at}");
        }
        for (at, v) in [
            (0, 0x80),
            (0, 6),
            (1, 28),
            (1, 5),
            (OUT_BLOCK_LEN + 1, 0x80),
        ] {
            let mut bad = buf.clone();
            bad[at] = v;
            assert!(!out_is_safe(&bad), "header byte {at} = {v}");
        }
        assert!(!out_is_safe(&buf[1..]) && !out_is_safe(&buf[..100]));
    }

    #[test]
    fn out_blocks_are_like_overwitchs() {
        let mut frames = [0f32; FRAMES_PER_BLOCK * OUT_CHANNELS];
        frames[0] = 0.5;
        frames[1] = -1.0;
        frames[2] = 2.0; // clipped
        let mut out = [0u8; OUT_BLOCK_LEN];
        encode_out_block(0x0e, &frames, &mut out);
        assert_eq!(out[..4], [0x07, 0xff, 0x00, 0x0e]);
        assert!(out[4..32].iter().all(|b| *b == 0));
        assert_eq!(out[32..36], [0x00, 0x40, 0x00, 0x00]); // 0.5 = 0x400000, sign-extended to 4 bytes
        assert_eq!(out[36..40], [0xff, 0x80, 0x00, 0x00]); // -1.0
        assert_eq!(out[40..44], [0x00, 0x7f, 0xff, 0xff]);
        let mut buf = vec![0u8; 3 * OUT_BLOCK_LEN];
        let mut c = 0xfffcu16;
        silence_transfer(&mut buf, 3, &mut c);
        let counters: Vec<u16> = (0..3)
            .map(|i| u16::from_be_bytes([buf[i * OUT_BLOCK_LEN + 2], buf[i * OUT_BLOCK_LEN + 3]]))
            .collect();
        assert_eq!(counters, vec![0xfffc, 0x0003, 0x000a]);
        assert_eq!(c, 0x0011);
    }

    /// The DN2 decoder as it was before the device table , kept as the reference.
    fn old_decode_in_block(
        block: &[u8],
        out: &mut [f32; FRAMES_PER_BLOCK * 42],
    ) -> Result<u16, BlockError> {
        if block.len() < 1012 {
            return Err(BlockError::Short(block.len()));
        }
        let header = u16::from_be_bytes([block[0], block[1]]);
        if header != 0x0700 {
            return Err(BlockError::Header(header));
        }
        let counter = u16::from_be_bytes([block[2], block[3]]);
        let mut s = 32;
        let mut i = 0;
        for _ in 0..FRAMES_PER_BLOCK {
            for ch in 0..42 {
                let w = if ch < 14 { 4 } else { 3 };
                out[i] = s24(&block[s + w - 3..s + w]);
                s += w;
                i += 1;
            }
        }
        Ok(counter)
    }

    /// A tiny deterministic generator (xorshift) for byte patterns.
    fn noise(seed: u32, n: usize) -> Vec<u8> {
        let mut x = seed | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 7) as u8
            })
            .collect()
    }

    #[test]
    fn the_dn2_decodes_bit_for_bit_as_before_the_table() {
        for seed in 1..200u32 {
            let mut b = noise(seed, 1012 + (seed as usize % 3) * 5);
            if seed % 5 != 0 {
                b[..2].copy_from_slice(&[0x07, 0x00]);
            }
            let (mut old, mut new) = ([0f32; FRAMES_PER_BLOCK * 42], [0f32; FRAMES_PER_BLOCK * 42]);
            let (a, n) = (
                old_decode_in_block(&b, &mut old),
                decode_in_block(&b, &mut new),
            );
            assert_eq!(a, n, "seed {seed}");
            assert!(
                old.iter()
                    .zip(&new)
                    .all(|(x, y)| x.to_bits() == y.to_bits()),
                "seed {seed}"
            );
        }
        let mut out = [0f32; FRAMES_PER_BLOCK * 42];
        assert_eq!(
            decode_in_block(&[0x07, 0x00, 0, 0], &mut out),
            old_decode_in_block(&[0x07, 0x00, 0, 0], &mut [0f32; FRAMES_PER_BLOCK * 42])
        );
    }

    #[test]
    fn the_dn2_encodes_bit_for_bit_as_before_the_table() {
        // before the table: header, counter, 28 zero bytes, then every sample as to_s24(x) in 4 big-endian bytes
        for seed in 1..50u32 {
            let frames: Vec<f32> = noise(seed, 56)
                .iter()
                .map(|b| (f32::from(*b) - 128.0) / 100.0)
                .collect();
            let mut want = vec![0x07, 0xff];
            want.extend_from_slice(&(seed as u16).to_be_bytes());
            want.extend([0u8; 28]);
            for x in &frames {
                want.extend_from_slice(&to_s24(*x).to_be_bytes());
            }
            let mut got = [0xaau8; OUT_BLOCK_LEN];
            encode_out_block(seed as u16, &frames, &mut got);
            assert_eq!(got.to_vec(), want, "seed {seed}");
        }
    }

    #[test]
    fn version_2_samples_are_32_bit_big_endian() {
        use super::super::devices::{ANALOG_HEAT, SYNTAKT};
        let d = SYNTAKT;
        let mut b = vec![0x12, 0x34]; // a version-2 header is not checked
        b.extend_from_slice(&0x0e00u16.to_be_bytes());
        b.extend([0xeeu8; 28]);
        let mut want = Vec::new();
        for f in 0..FRAMES_PER_BLOCK {
            for ch in 0..d.ins.len() {
                let v: i32 =
                    (f as i32 * 50 + ch as i32 + 1) * 1_000_003 * if ch % 2 == 0 { 1 } else { -1 };
                b.extend_from_slice(&v.to_be_bytes());
                want.push((f64::from(v) / 2_147_483_648.0) as f32);
            }
        }
        assert_eq!(b.len(), d.in_block_len());
        let mut out = vec![0f32; FRAMES_PER_BLOCK * d.ins.len()];
        assert_eq!(decode_in_block_for(&d, &b, &mut out), Ok(0x0e00));
        assert_eq!(out, want);
        assert_eq!(
            decode_in_block_for(&d, &b[..b.len() - 1], &mut out),
            Err(BlockError::Short(b.len() - 1))
        );
        // full scale both ways, and an OUT block of a version-2 box
        b[32..36].copy_from_slice(&[0x80, 0, 0, 0]);
        b[36..40].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff]);
        decode_in_block_for(&d, &b, &mut out).unwrap();
        assert_eq!(out[0], -1.0);
        assert!((out[1] - 1.0).abs() < 1e-6);
        let h = ANALOG_HEAT;
        let mut frames = [0f32; FRAMES_PER_BLOCK * 4];
        (frames[0], frames[1], frames[2], frames[3]) = (0.5, -1.0, 2.0, -0.25);
        let mut o = vec![0u8; h.out_block_len()];
        encode_out_block_for(&h, 0x15, &frames, &mut o);
        assert_eq!(o[..4], [0x07, 0xff, 0x00, 0x15]);
        assert_eq!(
            o[32..48],
            [
                0x40, 0, 0, 0, 0x80, 0, 0, 0, 0x7f, 0xff, 0xff, 0xff, 0xe0, 0, 0, 0
            ]
        );
        assert!(o[48..].iter().all(|x| *x == 0));
        // and back: the decoder reads what the encoder wrote (an IN block has the same sample format)
        let mut back = vec![0x07, 0x00, 0x00, 0x15];
        back.extend([0u8; 28]);
        back.extend_from_slice(&o[32..]);
        let mut got = vec![0f32; FRAMES_PER_BLOCK * 4];
        decode_in_block_for(&h, &back, &mut got).unwrap();
        assert_eq!(got[..4], [0.5, -1.0, 1.0 - 1.0 / 2_147_483_648.0, -0.25]);
    }

    #[test]
    fn silence_and_safety_follow_the_box_block_length() {
        use super::super::devices::{ANALOG_RYTM_MKII, DEVICES};
        assert!(DEVICES.iter().all(|d| d.outs.len() <= 64));
        let d = ANALOG_RYTM_MKII; // 368-byte OUT blocks
        let (mut buf, mut counter) = (vec![0x55; 10 * d.out_block_len()], 0xfffau16);
        out_transfer_for(&d, &mut buf, 10, &mut counter, |_| 0xff);
        assert!(out_is_safe_for(&d, &buf) && counter == 0xfffa_u16.wrapping_add(70));
        for (k, b) in buf.chunks(d.out_block_len()).enumerate() {
            assert_eq!(
                b[..4],
                [
                    0x07,
                    0xff,
                    (0xfffa_u16.wrapping_add(7 * k as u16) >> 8) as u8,
                    0xfffa_u16.wrapping_add(7 * k as u16) as u8
                ]
            );
        }
        assert!(
            !out_is_safe_for(&d, &buf[..buf.len() - 1]),
            "whole blocks only"
        );
        assert!(!out_is_safe(&buf), "not a whole number of the DN2's blocks");
        let mut bad = buf.clone();
        bad[d.out_block_len() + 40] = 1;
        assert!(!out_is_safe_for(&d, &bad));
    }

    #[test]
    fn counter_tracker_counts_losses_and_jumps() {
        let mut t = CounterTracker::default();
        assert_eq!(t.note(0), 0);
        assert_eq!(t.note(7), 0);
        assert_eq!(t.note(28), 2); // 14 and 21 missing
        assert_eq!(t.note(30), 0); // not a multiple of 7: a jump
        assert_eq!(t.note(37), 0);
        // wrap: 65534 -> 5 is +7
        let mut w = CounterTracker::default();
        w.note(65534);
        assert_eq!(w.note(5), 0);
        assert_eq!((t.blocks, t.lost, t.jumps), (5, 2, 1));
        // a repeat or a step back is a jump, never a huge loss
        let mut r = CounterTracker::default();
        r.note(70);
        r.note(70);
        r.note(63);
        assert_eq!((r.lost, r.jumps), (0, 2));
    }
}

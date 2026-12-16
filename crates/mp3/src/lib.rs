//! Streaming constant-bit-rate MP3 writer for the mix recorder.
//!
//! The recorder's writer thread feeds it interleaved stereo samples; the
//! encoder (LAME, linked statically, LGPL) runs on that thread, never in
//! the audio callback. `finish` flushes the last frame and writes the
//! Xing/Info tag before the music, so players show the right duration;
//! `embed` then puts the track list in the room kept at the start ([`id3`]).

mod id3;

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use mp3lame_encoder::{Bitrate, Builder, Encoder, FlushGap, InterleavedPcm, Mode, Quality};

pub use id3::Chapter;

/// The constant bit rates offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kbps {
    K256,
    K320,
}

impl Kbps {
    pub fn value(self) -> u32 {
        match self {
            Self::K256 => 256,
            Self::K320 => 320,
        }
    }

    fn bitrate(self) -> Bitrate {
        match self {
            Self::K256 => Bitrate::Kbps256,
            Self::K320 => Bitrate::Kbps320,
        }
    }
}

/// The rate the file is encoded at for an engine rate: the rate itself when
/// MP3 has it (32, 44.1 and 48 kHz), else the nearest one the encoder
/// resamples to (96 and 48 kHz and up give 48 kHz, 88.2 gives 44.1 kHz).
pub fn file_rate(engine_rate: u32) -> u32 {
    match engine_rate {
        0..=38_000 => 32_000,
        38_001..=46_049 | 68_001..=92_999 => 44_100,
        _ => 48_000,
    }
}

fn other(text: impl std::fmt::Display) -> io::Error {
    io::Error::other(text.to_string())
}

pub struct Mp3Writer {
    file: BufWriter<File>,
    encoder: Encoder,
    out: Vec<u8>,
    scaled: Vec<f32>,
    written: u64,
}

impl std::fmt::Debug for Mp3Writer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mp3Writer")
            .field("written", &self.written)
            .finish_non_exhaustive()
    }
}

impl Mp3Writer {
    /// A new file at `path` for stereo samples at `rate` Hz.
    pub fn create(path: &Path, rate: u32, kbps: Kbps) -> io::Result<Self> {
        let mut builder = Builder::new().ok_or_else(|| other("no MP3 encoder"))?;
        builder.set_num_channels(2).map_err(other)?;
        builder.set_sample_rate(rate).map_err(other)?;
        builder
            .set_output_sample_rate(std::num::NonZeroU32::new(file_rate(rate)))
            .map_err(other)?;
        builder.set_mode(Mode::JointStereo).map_err(other)?;
        builder.set_brate(kbps.bitrate()).map_err(other)?;
        builder.set_quality(Quality::Good).map_err(other)?;
        builder.set_to_write_vbr_tag(true).map_err(other)?;
        let encoder = builder.build().map_err(other)?;
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&id3::tag(&[], "").0)?;
        Ok(Self {
            file,
            encoder,
            out: Vec::new(),
            scaled: Vec::new(),
            written: 0,
        })
    }

    /// Encodes interleaved stereo `samples` times `gain`.
    pub fn write(&mut self, samples: &[f32], gain: f32) -> io::Result<()> {
        let pairs = samples.len() / 2 * 2;
        self.scaled.clear();
        self.scaled
            .extend(samples[..pairs].iter().map(|x| (x * gain).clamp(-1.0, 1.0)));
        // The encoder's own worst case: 1.25 bytes per sample plus 7200.
        self.out.clear();
        self.out.reserve(pairs * 5 / 4 + 7200);
        self.encoder
            .encode_to_vec(InterleavedPcm(&self.scaled), &mut self.out)
            .map_err(other)?;
        self.file.write_all(&self.out)?;
        self.written += self.out.len() as u64;
        Ok(())
    }

    /// Bytes of audio written so far (for splitting files by size).
    pub fn data_bytes(&self) -> u64 {
        self.written
    }

    /// Flushes the last frame and writes the Xing/Info tag over the empty
    /// frame the encoder left for it: the file is whole.
    pub fn finish(&mut self) -> io::Result<()> {
        self.out.clear();
        self.out.reserve(7200);
        self.encoder
            .flush_to_vec::<FlushGap>(&mut self.out)
            .map_err(other)?;
        self.file.write_all(&self.out)?;
        self.file.flush()?;
        let mut tag = Vec::with_capacity(self.encoder.lame_tag_size());
        if self.encoder.lame_tag_encode_to_vec(&mut tag).is_some() {
            let file = self.file.get_mut();
            file.seek(SeekFrom::Start(id3::ROOM as u64))?;
            file.write_all(&tag)?;
        }
        Ok(())
    }

    /// Puts the track list into the finished file, in the room kept for it.
    /// `false` when not all of it fitted.
    pub fn embed(&mut self, chapters: &[Chapter], text: &str) -> io::Result<bool> {
        let (tag, whole) = id3::tag(chapters, text);
        let file = self.file.get_mut();
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&tag)?;
        Ok(whole)
    }
}

#[cfg(test)]
mod tests;

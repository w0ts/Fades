use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use super::wav_marks;
use crate::track_list::embedded::Embedded;

const CHANNELS: u16 = 2;

/// The sample formats of a WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pcm {
    Pcm16,
    Pcm24,
    Float32,
}

impl Pcm {
    fn bytes(self) -> u16 {
        match self {
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            Self::Float32 => 4,
        }
    }

    fn float(self) -> bool {
        self == Self::Float32
    }

    fn header_len(self) -> u64 {
        if self.float() { 58 } else { 44 }
    }
}

pub fn header(format: Pcm, rate: u32, data: u32) -> Vec<u8> {
    let bytes = format.bytes();
    let block = CHANNELS * bytes;
    let mut h = Vec::with_capacity(58);
    let riff = data.saturating_add(u32::try_from(format.header_len()).unwrap_or(44) - 8);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&riff.to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&(if format.float() { 18u32 } else { 16 }).to_le_bytes());
    h.extend_from_slice(&(if format.float() { 3u16 } else { 1 }).to_le_bytes());
    h.extend_from_slice(&CHANNELS.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    h.extend_from_slice(&block.to_le_bytes());
    h.extend_from_slice(&(bytes * 8).to_le_bytes());
    if format.float() {
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(b"fact");
        h.extend_from_slice(&4u32.to_le_bytes());
        h.extend_from_slice(&(data / u32::from(block)).to_le_bytes());
    }
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    h
}

pub fn to_pcm(x: f32, bits: u32, dither: f32) -> i32 {
    let full = ((1i64 << (bits - 1)) - 1) as f32;
    (x.clamp(-1.0, 1.0) * full + dither)
        .round()
        .clamp(-full, full) as i32
}

struct Dither(u32);

impl Dither {
    fn uniform(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    fn next(&mut self) -> f32 {
        self.uniform() - self.uniform()
    }
}

pub(crate) struct WavWriter {
    file: BufWriter<File>,
    format: Pcm,
    rate: u32,
    data: u64,
    dither: Dither,
}

impl WavWriter {
    pub fn create(path: &Path, format: Pcm, rate: u32) -> std::io::Result<Self> {
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&header(format, rate, 0))?;
        Ok(Self {
            file,
            format,
            rate,
            data: 0,
            dither: Dither(0x9E37_79B9),
        })
    }

    pub fn write(&mut self, samples: &[f32], gain: f32) -> std::io::Result<()> {
        for &x in samples {
            let x = x * gain;
            match self.format {
                Pcm::Pcm16 => {
                    let d = self.dither.next();
                    self.file
                        .write_all(&(to_pcm(x, 16, d) as i16).to_le_bytes())?;
                }
                Pcm::Pcm24 => self
                    .file
                    .write_all(&to_pcm(x, 24, 0.0).to_le_bytes()[..3])?,
                Pcm::Float32 => self.file.write_all(&x.to_le_bytes())?,
            }
        }
        self.data += u64::from(self.format.bytes()) * samples.len() as u64;
        Ok(())
    }

    pub fn data_bytes(&self) -> u64 {
        self.data
    }

    /// Writes the length so far into the file, and leaves it ready for more.
    pub fn finish(&mut self) -> std::io::Result<()> {
        let data = u32::try_from(self.data).unwrap_or(u32::MAX);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.format, self.rate, data))?;
        self.file
            .seek(SeekFrom::Start(self.format.header_len() + self.data))?;
        self.file.flush()
    }

    /// Puts the track list into the finished file, after its audio. When
    /// that fails the file is left as `finish` made it.
    pub fn embed(&mut self, list: &Embedded) -> std::io::Result<()> {
        let end = self.format.header_len() + self.data;
        let mut chunks = wav_marks::chunks(list, self.rate);
        if chunks.is_empty() {
            return Ok(());
        }
        // The audio's own chunk ends on an even byte too.
        if !self.data.is_multiple_of(2) {
            chunks.insert(0, 0);
        }
        // The size counts all but itself and the `RIFF` before it.
        let riff = u32::try_from(end + chunks.len() as u64 - 8).map_err(std::io::Error::other)?;
        let file = self.file.get_mut();
        let written = append(file, end, &chunks, riff);
        if written.is_err() {
            file.set_len(end)?;
        }
        written
    }
}

/// Writes `chunks` at `end`, then the file's size with them.
fn append(file: &mut File, end: u64, chunks: &[u8], riff: u32) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(end))?;
    file.write_all(chunks)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&riff.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_decodes_back() {
        let dir = std::env::temp_dir().join(format!("fades-wav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples: Vec<f32> = (0..2000).map(|i| ((i as f32) * 0.01).sin() * 0.5).collect();
        for (format, tolerance) in [(Pcm::Pcm16, 2e-4), (Pcm::Pcm24, 1e-6), (Pcm::Float32, 0.0)] {
            let path = dir.join(format!("{format:?}.wav"));
            let mut w = WavWriter::create(&path, format, 44_100).unwrap();
            w.write(&samples, 1.5).unwrap();
            assert_eq!(w.data_bytes(), 2000 * u64::from(format.bytes()));
            w.finish().unwrap();
            let track = fades_decode::decode_file(&path).unwrap();
            assert_eq!(track.sample_rate(), 44_100, "{format:?}");
            assert_eq!(track.frames(), 1000, "{format:?}");
            for (got, x) in track.samples().iter().zip(&samples) {
                assert!(
                    (got - x * 1.5).abs() <= tolerance,
                    "{format:?}: {got} vs {}",
                    x * 1.5
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_length_written_on_the_way_changes_nothing_of_the_finished_file() {
        let dir = std::env::temp_dir().join(format!("fades-wav-way-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples = [0.25; 600];
        for format in [Pcm::Pcm16, Pcm::Pcm24, Pcm::Float32] {
            let file = |name: &str, lengths: bool| {
                let path = dir.join(name);
                let mut w = WavWriter::create(&path, format, 44_100).unwrap();
                for part in samples.chunks(200) {
                    w.write(part, 1.0).unwrap();
                    if lengths {
                        w.finish().unwrap();
                    }
                }
                w.finish().unwrap();
                std::fs::read(path).unwrap()
            };
            assert_eq!(file("a.wav", true), file("b.wav", false), "{format:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn one_track() -> Embedded {
        Embedded {
            chapters: vec![fades_mp3::Chapter {
                start_s: 0.0,
                end_s: 1.0,
                name: "One".into(),
            }],
            text: "0:00 One".into(),
        }
    }

    #[test]
    fn a_list_after_audio_of_an_odd_length_starts_on_an_even_byte() {
        let path = std::env::temp_dir().join(format!("fades-wav-odd-{}.wav", std::process::id()));
        let mut w = WavWriter::create(&path, Pcm::Pcm24, 44_100).unwrap();
        // Half a frame too many: 9 bytes.
        w.write(&[0.5; 3], 1.0).unwrap();
        w.finish().unwrap();
        w.embed(&one_track()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes[40..44], 9u32.to_le_bytes());
        assert_eq!(bytes[53..58], *b"\0cue ");
        assert_eq!(bytes[4..8], (bytes.len() as u32 - 8).to_le_bytes());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_list_that_cannot_go_in_leaves_the_recording_as_it_was() {
        let path = std::env::temp_dir().join(format!("fades-wav-full-{}.wav", std::process::id()));
        let mut w = WavWriter::create(&path, Pcm::Pcm16, 44_100).unwrap();
        w.write(&[0.5; 200], 1.0).unwrap();
        w.finish().unwrap();
        let before = std::fs::read(&path).unwrap();
        // As if the audio took all a WAV file can hold.
        w.data = u64::from(u32::MAX) - 60;
        assert!(w.embed(&one_track()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn pcm_clips_and_dither_stays_within_one_step() {
        assert_eq!(to_pcm(2.0, 16, 0.0), 32_767);
        assert_eq!(to_pcm(-2.0, 24, 0.0), -8_388_607);
        let mut d = Dither(1);
        let values: Vec<f32> = (0..10_000).map(|_| d.next()).collect();
        assert!(values.iter().all(|v| v.abs() < 1.0));
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        assert!(mean.abs() < 0.02, "centred: {mean}");
    }
}

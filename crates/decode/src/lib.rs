mod bstem;
mod progress;
mod streams;
mod wrapped_mp3;

use std::fs::File;
use std::path::{Path, PathBuf};

use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

pub use progress::{Pieces, Progress, Silent};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot open {path}: {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unsupported or unrecognised audio: {0}")]
    Unsupported(String),
    #[error("decoding failed: {0}")]
    Decode(#[from] SymphoniaError),
    #[error("file contains no decodable audio")]
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    sample_rate: u32,
    samples: Vec<f32>,
}

impl Track {
    pub fn from_stereo(sample_rate: u32, samples: Vec<f32>) -> Self {
        assert!(sample_rate > 0, "sample rate must be positive");
        assert!(
            samples.len().is_multiple_of(2),
            "stereo data must have an even length"
        );
        Self {
            sample_rate,
            samples,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn duration_s(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    #[inline]
    pub fn frame(&self, index: isize) -> [f32; 2] {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.samples.get(2 * i..2 * i + 2))
            .map_or([0.0; 2], |s| [s[0], s[1]])
    }
}

pub fn decode_file(path: impl AsRef<Path>) -> Result<Track, Error> {
    decode_file_with(path, &Silent)
}

/// `decode_file`, telling `progress` how far it got along the way.
pub fn decode_file_with(path: impl AsRef<Path>, progress: &dyn Progress) -> Result<Track, Error> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|source| Error::Open {
        path: path.to_owned(),
        source,
    })?;
    let extension = path.extension().and_then(|e| e.to_str());
    decode_source_with(Box::new(file), extension, progress)
}

/// Decodes the audio of `path` without holding it: `sink` hears each piece
/// of the stereo as it is decoded (what `decode_file` would give, in order,
/// cut in pieces). For work that reads the track once, front to back, and
/// should not need the whole track in memory.
pub fn decode_file_in_pieces(path: impl AsRef<Path>, sink: &mut dyn Pieces) -> Result<(), Error> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|source| Error::Open {
        path: path.to_owned(),
        source,
    })?;
    let extension = path.extension().and_then(|e| e.to_str());
    let mut format =
        probe(Box::new(file), extension).map_err(|e| Error::Unsupported(e.to_string()))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| Error::Unsupported("no audio track".into()))?
        .id;
    streams::decode_in_pieces(format.as_mut(), track, sink)
}

/// The length in seconds the file states, without decoding it; `None` when
/// the file does not say (an MP3 without a length header) or cannot be read.
/// For deciding, before a decode that holds the whole track in memory,
/// whether the track is too long for the device.
pub fn stated_duration_s(path: impl AsRef<Path>) -> Option<f64> {
    let path = path.as_ref();
    let file = File::open(path).ok()?;
    let extension = path.extension().and_then(|e| e.to_str());
    let format = probe(Box::new(file), extension).ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let rate = track.codec_params.as_ref()?.audio()?.sample_rate?;
    let frames = track.num_frames?;
    (rate > 0).then(|| frames as f64 / f64::from(rate))
}

pub fn cover_art(path: impl AsRef<Path>) -> Option<Vec<u8>> {
    use symphonia::core::meta::StandardVisualKey;
    let path = path.as_ref();
    let file = File::open(path).ok()?;
    let extension = path.extension().and_then(|e| e.to_str());
    let mut format = probe(Box::new(file), extension).ok()?;
    let mut metadata = format.metadata();
    let revision = metadata.skip_to_latest()?;
    let visuals = &revision.media.visuals;
    visuals
        .iter()
        .find(|v| v.usage == Some(StandardVisualKey::FrontCover))
        .or_else(|| visuals.first())
        .map(|v| v.data.to_vec())
}

fn probe(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
) -> symphonia::core::errors::Result<Box<dyn symphonia::core::formats::FormatReader>> {
    let (source, wrapped) = wrapped_mp3::unwrap(source);
    let mut hint = Hint::new();
    if wrapped {
        hint.with_extension("mp3");
    } else if let Some(ext) = extension {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
    symphonia::default::get_probe().probe(
        &hint,
        stream,
        FormatOptions::default(),
        MetadataOptions::default(),
    )
}

pub fn decode_source(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
) -> Result<Track, Error> {
    decode_source_with(source, extension, &Silent)
}

fn decode_source_with(
    source: Box<dyn MediaSource>,
    extension: Option<&str>,
    progress: &dyn Progress,
) -> Result<Track, Error> {
    let mut format = probe(source, extension).map_err(|e| Error::Unsupported(e.to_string()))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| Error::Unsupported("no audio track".into()))?
        .id;
    let mut tracks = streams::decode_tracks(format.as_mut(), &[track], progress)?;
    tracks.pop().ok_or(Error::Empty)
}

pub fn decode_stems(path: impl AsRef<Path>) -> Result<Vec<Track>, Error> {
    decode_stems_with(path, &Silent)
}

/// `decode_stems`, telling `progress` how far each stem got along the way.
pub fn decode_stems_with(
    path: impl AsRef<Path>,
    progress: &dyn Progress,
) -> Result<Vec<Track>, Error> {
    let path = path.as_ref();
    if fades_formats::bstem::is_own_stem_file(path) {
        return bstem::decode(path, progress);
    }
    let file = File::open(path).map_err(|source| Error::Open {
        path: path.to_owned(),
        source,
    })?;
    let extension = path.extension().and_then(|e| e.to_str());
    let mut format =
        probe(Box::new(file), extension).map_err(|e| Error::Unsupported(e.to_string()))?;
    let audio: Vec<u32> = format
        .tracks()
        .iter()
        .filter(|t| t.codec_params.as_ref().and_then(|p| p.audio()).is_some())
        .map(|t| t.id)
        .collect();
    if audio.len() < 2 {
        return Err(Error::Unsupported("not a stem file".into()));
    }
    streams::decode_tracks(format.as_mut(), &audio[1..], progress)
}

/// Appends decoded samples to `out` as stereo. Every way of decoding goes
/// through here, so a sample that is not a number (a damaged 32-bit float
/// file holds such ones) never leaves the decoder: it reads as silence.
pub(crate) fn append_as_stereo(out: &mut Vec<f32>, interleaved: &[f32], channels: usize) {
    out.reserve(interleaved.len() / channels * 2);
    for frame in interleaved.chunks_exact(channels) {
        let (l, r) = if channels == 1 {
            (frame[0], frame[0])
        } else {
            (frame[0], frame[1])
        };
        out.push(finite_or_silent(l));
        out.push(finite_or_silent(r));
    }
}

fn finite_or_silent(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn wav(sample_rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data_len = u32::try_from(samples.len() * 2).unwrap();
        let block_align = channels * 2;
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + data_len).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(sample_rate.to_le_bytes());
        out.extend((sample_rate * u32::from(block_align)).to_le_bytes());
        out.extend(block_align.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(data_len.to_le_bytes());
        for s in samples {
            out.extend(s.to_le_bytes());
        }
        out
    }

    /// `samples` as a 32-bit float WAV.
    fn float_wav(sample_rate: u32, channels: u16, samples: &[f32]) -> Vec<u8> {
        let data_len = u32::try_from(samples.len() * 4).unwrap();
        let block_align = channels * 4;
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + data_len).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(3u16.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(sample_rate.to_le_bytes());
        out.extend((sample_rate * u32::from(block_align)).to_le_bytes());
        out.extend(block_align.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend(b"data");
        out.extend(data_len.to_le_bytes());
        for s in samples {
            out.extend(s.to_le_bytes());
        }
        out
    }

    #[test]
    fn samples_that_are_not_numbers_are_read_as_silence() {
        for channels in [1u16, 2, 3] {
            let per_frame = usize::from(channels);
            let mut samples: Vec<f32> = (0..5_000 * per_frame)
                .map(|i| (i as f32 * 0.01).sin() * 0.5)
                .collect();
            let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -f32::NAN];
            for (i, x) in bad.into_iter().enumerate() {
                samples[(1_000 + 500 * i) * per_frame] = x;
            }
            let path = std::env::temp_dir().join(format!(
                "fades-decode-nan-{channels}-{}.wav",
                std::process::id()
            ));
            std::fs::write(&path, float_wav(48_000, channels, &samples)).unwrap();
            let whole = decode_file(&path).unwrap();
            let mut pieces = Gathered::default();
            decode_file_in_pieces(&path, &mut pieces).unwrap();
            std::fs::remove_file(&path).unwrap();
            let expected: Vec<f32> = samples
                .chunks_exact(per_frame)
                .flat_map(|f| [f[0], *f.get(1).unwrap_or(&f[0])])
                .map(|x| if x.is_finite() { x } else { 0.0 })
                .collect();
            assert!(whole.samples() == expected, "{channels} channels, whole");
            assert!(
                pieces.pieces.concat() == expected,
                "{channels} channels, in pieces"
            );
        }
    }

    /// `frames` silent MPEG-1 layer 3 frames (128 kbit/s, 44.1 kHz, stereo).
    fn silent_mp3(frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..frames {
            out.extend([0xFF, 0xFB, 0x90, 0x00]);
            out.extend(std::iter::repeat_n(0u8, 413));
        }
        out
    }

    /// `mp3` as a WAV `data` chunk (format tag 0x55) after an ID3 tag.
    fn mp3_in_wav(mp3: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(b"ID3\x04\x00\x00\x00\x00\x00\x0a");
        out.extend([0u8; 10]);
        out.extend(b"RIFF");
        out.extend((u32::try_from(mp3.len()).unwrap() + 40).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(30u32.to_le_bytes());
        out.extend(0x55u16.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(44_100u32.to_le_bytes());
        out.extend(16_000u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend([0u8; 14]);
        out.extend(b"data");
        out.extend(u32::try_from(mp3.len()).unwrap().to_le_bytes());
        out.extend(mp3);
        out
    }

    #[test]
    fn an_mp3_inside_a_wav_container_decodes_like_the_bare_mp3() {
        let mp3 = silent_mp3(40);
        let bare = decode_source(Box::new(Cursor::new(mp3.clone())), Some("mp3")).unwrap();
        assert!(bare.frames() > 0);
        for ext in ["mp3", "wav"] {
            let wrapped =
                decode_source(Box::new(Cursor::new(mp3_in_wav(&mp3))), Some(ext)).unwrap();
            assert_eq!(wrapped, bare);
        }
    }

    /// Opt-in, read only: `FADES_WRAPPED_MP3` names a real MP3-in-WAV file.
    #[test]
    #[ignore = "needs FADES_WRAPPED_MP3 pointing at a real file"]
    fn a_real_mp3_inside_a_wav_container_decodes() {
        let path = std::env::var("FADES_WRAPPED_MP3").expect("FADES_WRAPPED_MP3");
        let track = decode_file(&path).unwrap();
        println!(
            "{path}: {} s at {} Hz",
            track.duration_s(),
            track.sample_rate()
        );
        assert!(track.duration_s() > 1.0);
        assert!(stated_duration_s(&path).is_none_or(|d| d > 1.0));
    }

    fn decode_bytes(bytes: Vec<u8>) -> Result<Track, Error> {
        decode_source(Box::new(Cursor::new(bytes)), Some("wav"))
    }

    /// Everything a decode told its listener.
    #[derive(Default)]
    struct Heard {
        starts: std::sync::Mutex<Vec<(usize, u32, Option<u64>)>>,
        parts: std::sync::Mutex<Vec<(usize, Vec<f32>)>>,
    }

    impl Progress for Heard {
        fn start(&self, stream: usize, rate: u32, frames: Option<u64>) {
            self.starts.lock().unwrap().push((stream, rate, frames));
        }

        fn decoded(&self, stream: usize, stereo: &[f32]) {
            self.parts.lock().unwrap().push((stream, stereo.to_vec()));
        }
    }

    #[test]
    fn progress_hears_growing_beginnings_of_the_finished_track() {
        let samples: Vec<i16> = (0..40_000).map(|i| ((i * 7) % 3000) as i16).collect();
        let heard = Heard::default();
        let track = decode_source_with(
            Box::new(Cursor::new(wav(44_100, 2, &samples))),
            Some("wav"),
            &heard,
        )
        .unwrap();
        assert_eq!(*heard.starts.lock().unwrap(), [(0, 44_100, Some(20_000))]);
        let parts = heard.parts.into_inner().unwrap();
        assert!(parts.len() > 1, "heard along the way");
        let mut len = 0;
        for (stream, part) in &parts {
            assert_eq!(*stream, 0);
            assert!(part.len() > len, "only grows");
            assert_eq!(part[..], track.samples()[..part.len()]);
            len = part.len();
        }
        assert_eq!(len, track.samples().len(), "the last is the whole track");
    }

    #[test]
    fn a_file_that_breaks_off_keeps_what_was_read() {
        let samples: Vec<i16> = (0..20_000).map(|i| (i % 1000) as i16).collect();
        let whole = wav(44_100, 2, &samples);
        let full = decode_bytes(whole.clone()).unwrap();
        let cut = decode_bytes(whole[..whole.len() / 2].to_vec()).unwrap();
        assert!(cut.frames() > 0 && cut.frames() < full.frames());
        assert_eq!(cut.samples(), &full.samples()[..cut.samples().len()]);
        assert!(
            decode_bytes(whole[..44].to_vec()).is_err(),
            "nothing to keep"
        );
    }

    /// Everything a decode in pieces told its listener.
    #[derive(Default)]
    struct Gathered {
        start: Option<(u32, Option<u64>)>,
        pieces: Vec<Vec<f32>>,
    }

    impl Pieces for Gathered {
        fn start(&mut self, rate: u32, frames: Option<u64>) {
            assert!(self.start.is_none(), "told once");
            self.start = Some((rate, frames));
        }

        fn piece(&mut self, stereo: &[f32]) {
            assert!(self.start.is_some(), "told before the first piece");
            self.pieces.push(stereo.to_vec());
        }
    }

    #[test]
    fn a_decode_in_pieces_is_the_decode_cut_up() {
        let dir = std::env::temp_dir().join(format!("fades-decode-pieces-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples: Vec<i16> = (0..40_000).map(|i| ((i * 7) % 3000) as i16).collect();
        let whole = wav(44_100, 2, &samples);
        for (name, bytes) in [
            ("a.wav", whole.clone()),
            ("cut.wav", whole[..whole.len() / 2].to_vec()),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, bytes).unwrap();
            let mut heard = Gathered::default();
            decode_file_in_pieces(&file, &mut heard).unwrap();
            let all: Vec<f32> = heard.pieces.concat();
            assert_eq!(all, decode_file(&file).unwrap().samples(), "{name}");
            assert!(heard.pieces.len() > 1, "{name}: in pieces");
            assert_eq!(heard.start.map(|s| s.0), Some(44_100));
        }
        let nothing = dir.join("nothing.wav");
        std::fs::write(&nothing, &whole[..44]).unwrap();
        assert!(decode_file_in_pieces(&nothing, &mut Gathered::default()).is_err());
        assert!(decode_file_in_pieces(dir.join("missing.wav"), &mut Gathered::default()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_states_its_length_without_being_decoded() {
        let dir = std::env::temp_dir().join(format!("fades-decode-len-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("two.wav");
        std::fs::write(&file, wav(100, 1, &vec![0i16; 200])).unwrap();
        assert!((stated_duration_s(&file).unwrap() - 2.0).abs() < 1e-9);
        assert_eq!(stated_duration_s(dir.join("missing.wav")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn decodes_stereo_wav() {
        let track = decode_bytes(wav(44_100, 2, &[16_384, -16_384, 0, 8_192])).unwrap();
        assert_eq!(track.sample_rate(), 44_100);
        assert_eq!(track.frames(), 2);
        assert_eq!(track.frame(0), [0.5, -0.5]);
        assert_eq!(track.frame(1), [0.0, 0.25]);
        assert_eq!(track.frame(2), [0.0, 0.0]);
        assert_eq!(track.frame(-1), [0.0, 0.0]);
    }

    #[test]
    fn duplicates_mono() {
        let track = decode_bytes(wav(48_000, 1, &[16_384, -8_192])).unwrap();
        assert_eq!(track.sample_rate(), 48_000);
        assert_eq!(track.samples(), [0.5, 0.5, -0.25, -0.25]);
    }

    #[test]
    fn keeps_first_two_of_many_channels() {
        let track = decode_bytes(wav(44_100, 3, &[16_384, 8_192, 4_096])).unwrap();
        assert_eq!(track.samples(), [0.5, 0.25]);
    }

    #[test]
    fn duration() {
        let track = Track::from_stereo(4, vec![0.0; 16]);
        assert!((track.duration_s() - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_bytes(b"definitely not audio".to_vec()).is_err());
    }

    #[test]
    fn decodes_the_four_stems_of_a_stem_file() {
        let Some(dir) = fades_formats::env::var_os("FADES_STEM_FILES") else {
            return;
        };
        let dir = std::path::Path::new(&dir);
        let Some(file) = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.to_string_lossy().ends_with(".stem.mp4"))
        }) else {
            return;
        };
        let stems = decode_stems(&file).unwrap();
        let mix = decode_file(&file).unwrap();
        assert_eq!(stems.len(), 4);
        for stem in &stems {
            assert_eq!(stem.sample_rate(), mix.sample_rate());
            assert_eq!(stem.frames(), mix.frames(), "{}", file.display());
        }
    }

    #[test]
    fn a_plain_file_is_not_a_stem_file() {
        let dir = std::env::temp_dir().join(format!("fades-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        std::fs::write(&path, wav(44_100, 2, &[0, 0, 1, 1])).unwrap();
        assert!(matches!(decode_stems(&path), Err(Error::Unsupported(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A silent MPEG-1 Layer III frame: 128 kbit/s, 44.1 kHz, stereo.
    fn mp3_frame() -> Vec<u8> {
        let mut f = vec![0; 417];
        f[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        f
    }

    /// An Info frame whose LAME tag announces `delay` (stored CRC `crc`),
    /// then `frames` silent frames.
    fn mp3_with_tag(delay: u32, crc: u16, frames: usize) -> Vec<u8> {
        let mut info = mp3_frame();
        info[36..40].copy_from_slice(b"Info");
        let lame = 44;
        info[lame..lame + 4].copy_from_slice(b"LAME");
        let trim = (delay - 529) << 12;
        info[lame + 21..lame + 24].copy_from_slice(&trim.to_be_bytes()[1..]);
        info[lame + 34..lame + 36].copy_from_slice(&crc.to_be_bytes());
        let mut bytes = info;
        for _ in 0..frames {
            bytes.extend(mp3_frame());
        }
        bytes
    }

    /// The lead the NML import corrects for must be exactly what our decoder
    /// drops: the header frame is not decoded and the delay is trimmed.
    #[test]
    fn mp3_stream_start_matches_what_the_decoder_drops() {
        const FRAMES: usize = 8;
        let plain: Vec<u8> = (0..FRAMES).flat_map(|_| mp3_frame()).collect();
        for bytes in [
            plain,
            mp3_with_tag(1105, 0, FRAMES),
            mp3_with_tag(1105, 1, FRAMES),
            mp3_with_tag(2257, 0, FRAMES),
        ] {
            let start = fades_formats::mpeg::stream_start(&bytes).unwrap();
            let decoded = decode_source(Box::new(Cursor::new(bytes.clone())), Some("mp3")).unwrap();
            let in_file = (bytes.len() / 417) * 1152;
            assert_eq!(
                decoded.frames(),
                in_file - start.untrimmed_lead() as usize,
                "{start:?}"
            );
        }
    }
}

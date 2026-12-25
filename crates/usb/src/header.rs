//! What the export reads from an audio file's header without decoding it: the sample rate
//! the file states (the library counts every position in samples of it) and the cover its
//! tags hold, both from one look at the file.

use std::fs::File;
use std::path::Path;

use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{MetadataOptions, StandardVisualKey, Visual};

/// What a file's header says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    /// `None` when the file does not say.
    pub rate: Option<u32>,
    /// The tags' picture, as they hold it.
    pub cover: Option<Vec<u8>>,
}

/// The tags' cover among `visuals`: the front cover, else the first picture.
pub fn cover_of(visuals: &[Visual]) -> Option<&Visual> {
    visuals
        .iter()
        .find(|v| v.usage == Some(StandardVisualKey::FrontCover))
        .or_else(|| visuals.first())
}

/// What the header of `path` says; nothing when it cannot be read.
pub fn header(path: &Path) -> Header {
    let Ok(file) = File::open(path) else {
        return Header::default();
    };
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let Ok(mut format) = symphonia::default::get_probe().probe(
        &hint,
        stream,
        FormatOptions::default(),
        MetadataOptions::default(),
    ) else {
        return Header::default();
    };
    let rate = format
        .default_track(TrackType::Audio)
        .and_then(|t| t.codec_params.as_ref()?.audio()?.sample_rate)
        .filter(|&r| r > 0);
    let mut metadata = format.metadata();
    let cover = metadata
        .skip_to_latest()
        .and_then(|r| cover_of(&r.media.visuals))
        .map(|v| v.data.to_vec());
    Header { rate, cover }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal 16-bit mono WAV at `rate`.
    pub fn wav(rate: u32) -> Vec<u8> {
        let data = [0u8; 400];
        let mut out = b"RIFF".to_vec();
        out.extend(&(36 + data.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(&16u32.to_le_bytes());
        out.extend(&1u16.to_le_bytes());
        out.extend(&1u16.to_le_bytes());
        out.extend(&rate.to_le_bytes());
        out.extend(&(rate * 2).to_le_bytes());
        out.extend(&2u16.to_le_bytes());
        out.extend(&16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(&(data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn the_header_says_the_rate() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path().join("a.wav");
        std::fs::write(&p, wav(48_000)).expect("write");
        assert_eq!(header(&p).rate, Some(48_000));
        std::fs::write(&p, b"nothing").expect("write");
        assert_eq!(header(&p), Header::default());
        assert_eq!(header(&dir.path().join("none.wav")), Header::default());
    }
}

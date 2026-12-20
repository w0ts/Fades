use serde::{Deserialize, Serialize};

use super::wav::Pcm;
use fades_mp3::Kbps;

/// What the recorder writes. The first three names are the ones saved by
/// earlier versions (WAV only): keep them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Format {
    Pcm16,
    Pcm24,
    Float32,
    Mp3At256,
    #[default]
    Mp3At320,
}

/// The encoding behind a format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wav(Pcm),
    Mp3(Kbps),
}

impl Format {
    /// In the order of the preferences.
    pub const ALL: [Self; 5] = [
        Self::Pcm16,
        Self::Pcm24,
        Self::Float32,
        Self::Mp3At256,
        Self::Mp3At320,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pcm16 => "WAV 16-bit",
            Self::Pcm24 => "WAV 24-bit",
            Self::Float32 => "WAV 32-bit (float)",
            Self::Mp3At256 => "MP3 256 kbps",
            Self::Mp3At320 => "MP3 320 kbps",
        }
    }

    pub fn extension(self) -> &'static str {
        match self.kind() {
            Kind::Wav(_) => "wav",
            Kind::Mp3(_) => "mp3",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Pcm16 => Kind::Wav(Pcm::Pcm16),
            Self::Pcm24 => Kind::Wav(Pcm::Pcm24),
            Self::Float32 => Kind::Wav(Pcm::Float32),
            Self::Mp3At256 => Kind::Mp3(Kbps::K256),
            Self::Mp3At320 => Kind::Mp3(Kbps::K320),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_choices_in_order_with_their_labels() {
        let names: Vec<_> = Format::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(
            names,
            [
                "WAV 16-bit",
                "WAV 24-bit",
                "WAV 32-bit (float)",
                "MP3 256 kbps",
                "MP3 320 kbps"
            ]
        );
        assert_eq!(Format::default(), Format::Mp3At320);
    }

    #[test]
    fn extensions_and_bit_rates() {
        assert_eq!(Format::Float32.extension(), "wav");
        assert_eq!(Format::Mp3At256.extension(), "mp3");
        assert_eq!(Format::Mp3At320.kind(), Kind::Mp3(Kbps::K320));
    }

    #[test]
    fn earlier_saved_values_still_read() {
        for (text, want) in [
            ("\"Pcm16\"", Format::Pcm16),
            ("\"Pcm24\"", Format::Pcm24),
            ("\"Float32\"", Format::Float32),
            ("\"Mp3At320\"", Format::Mp3At320),
        ] {
            assert_eq!(serde_json::from_str::<Format>(text).unwrap(), want);
        }
    }
}

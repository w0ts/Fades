//! A track's measures and sound vector from a decode that never holds the
//! track: the stereo goes by in pieces and only the mono signals the
//! measures (22 kHz) and the model (48 kHz) read are kept, a quarter and a
//! half of what the stereo takes at 44.1 kHz. The numbers are the ones a
//! whole decode gives (`fades_analysis::measures::MonoStream` and
//! `fades_analysis::signal::MonoStream` are bit for bit the resampling of
//! the whole).

use std::path::Path;

use fades_analysis::embedding;
use fades_analysis::measures::{self, MonoStream as MeasureMono};
use fades_analysis::signal::MonoStream as SoundMono;
use fades_decode::Pieces;

use crate::sound_model::{self, Shared};

/// The measures (empty when not asked for) and the sound vector (`None`
/// when not asked for or the model is not there) of one track.
pub type Streamed = (Vec<(&'static str, f64)>, Option<Result<Vec<f32>, String>>);

/// What a decode in pieces feeds.
struct Sink {
    measures: bool,
    sound: bool,
    to_measure: Option<MeasureMono>,
    to_embed: Option<SoundMono>,
}

impl Pieces for Sink {
    fn start(&mut self, rate: u32, frames: Option<u64>) {
        let frames = frames.and_then(|f| usize::try_from(f).ok()).unwrap_or(0);
        self.to_measure = self.measures.then(|| MeasureMono::new(rate, frames));
        self.to_embed = self
            .sound
            .then(|| SoundMono::new(rate, embedding::RATE, frames));
    }

    fn piece(&mut self, stereo: &[f32]) {
        if let Some(m) = &mut self.to_measure {
            m.push(stereo);
        }
        if let Some(s) = &mut self.to_embed {
            s.push(stereo);
        }
    }
}

/// Measures the track at `path` (when `measures`), counting bars at `tempo`,
/// and works out its sound vector with `model` (when `sound`).
pub fn measure(
    path: &Path,
    model: &Shared,
    tempo: Option<f64>,
    (measures, sound): (bool, bool),
) -> Result<Streamed, String> {
    let mut sink = Sink {
        measures,
        sound: sound && sound_model::ready(model),
        to_measure: None,
        to_embed: None,
    };
    let phase = crate::memory::phase();
    fades_decode::decode_file_in_pieces(path, &mut sink).map_err(|e| e.to_string())?;
    phase.end("measures: decoded");
    let vector = sink.to_embed.take().and_then(|s| {
        let mono = s.finish();
        sound_model::vector_of_mono(model, &mono)
    });
    let measured = sink
        .to_measure
        .take()
        .map_or_else(Vec::new, |m| measures::measure(&m.finish(), tempo));
    phase.end("measures: track");
    Ok((measured, vector))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks(name: &str, rate: u32) -> std::path::PathBuf {
        let mut samples = vec![0i16; rate as usize * 40];
        for beat in 0..80 {
            let at = beat * rate as usize / 2;
            for (i, s) in samples[at..at + 400].iter_mut().enumerate() {
                *s = if i % 2 == 0 { 20_000 } else { -20_000 };
            }
        }
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        let path =
            std::env::temp_dir().join(format!("fades-stream-{name}-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        path
    }

    #[test]
    fn the_measures_of_a_decode_in_pieces_are_those_of_the_whole_decode() {
        for rate in [44_100, 48_000] {
            let path = clicks(&format!("m{rate}"), rate);
            let model = Shared::default();
            let (measured, vector) = measure(&path, &model, Some(120.0), (true, true)).unwrap();
            assert!(vector.is_none(), "no model");
            let whole = fades_analysis::measures::measure_track(
                &fades_decode::decode_file(&path).unwrap(),
                Some(120.0),
            );
            assert_ne!(whole.len(), 0);
            assert_eq!(measured.len(), whole.len());
            for ((a, x), (b, y)) in measured.iter().zip(&whole) {
                assert_eq!(a, b);
                assert_eq!(x.to_bits(), y.to_bits(), "{a} at {rate} Hz");
            }
            let none = measure(&path, &model, None, (false, false)).unwrap();
            assert!(none.0.is_empty() && none.1.is_none());
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn a_file_that_cannot_be_decoded_is_an_error() {
        let model = Shared::default();
        assert!(measure(Path::new("/nonexistent.wav"), &model, None, (true, true)).is_err());
    }
}

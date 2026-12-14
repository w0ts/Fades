pub mod beats;
pub mod embedding;
pub mod flexgrid;
pub mod key;
mod key_model;
pub mod live_key;
pub mod loudness;
pub mod measures;
pub mod onset;
mod peaks;
pub mod refit;
pub mod section_map;
pub mod sections;
pub mod signal;
pub mod spectrogram;
pub mod stft;
pub mod tap;
pub mod tempo;

use fades_decode::Track;
use fades_formats::tempo::TempoMap;

pub use key::{Key, Profile};
pub use loudness::Loudness;
pub use onset::Transient;
pub use tempo::{Beatgrid, BpmRange};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub bpm_range: BpmRange,
    pub key_profile: Profile,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            bpm_range: BpmRange::AUTOMATIC,
            key_profile: Profile::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub beatgrid: Option<Beatgrid>,
    /// The track's grid when its tempo changes ([`refit::tempo_changes`]):
    /// it takes the place of `beatgrid`. `None` when `beatgrid` holds.
    pub tempo_map: Option<TempoMap>,
    pub key: Option<Key>,
    pub loudness: Option<Loudness>,
}

pub fn analyze(track: &Track, options: &Options) -> Analysis {
    let mono = signal::mono_at_analysis_rate(track);
    let envelopes = onset::envelopes(&mono);
    let beatgrid = tempo::estimate(&envelopes, options.bpm_range)
        .map(|grid| grid.folded(options.bpm_range.shown()));
    Analysis {
        beatgrid,
        // Held off until `refit::tempo_changes` stops flagging steady music.
        tempo_map: None,
        key: key::key_of(&mono, options.key_profile),
        loudness: loudness::measure(track),
    }
}

/// The onsets of `track`, what tap tempo fits its grid to.
pub fn transients(track: &Track) -> Vec<Transient> {
    let mono = signal::mono_at_analysis_rate(track);
    onset::transients(&onset::envelopes(&mono))
}

/// [`analyze`], plus the [`measures`] of the track. Bars are counted at
/// `tempo` when given, else at the tempo found (the main tempo of a track
/// whose tempo changes).
pub fn analyze_and_measure(
    track: &Track,
    options: &Options,
    tempo: Option<f64>,
) -> (Analysis, Vec<(&'static str, f64)>) {
    let analysis = analyze(track, options);
    let found = match &analysis.tempo_map {
        Some(map) => Some(map.main_bpm(track.duration_s())),
        None => analysis.beatgrid.map(|g| g.bpm),
    };
    let bpm = tempo.or(found);
    let measured = measures::measure_track(track, bpm);
    (analysis, measured)
}

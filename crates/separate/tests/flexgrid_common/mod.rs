//! What the opt-in flexible grid tests share: the library copy, the beat
//! model, and a track's audio, its drum stem and the grids the model gives.

use std::path::PathBuf;
use std::time::Instant;

use fades_analysis::beats::{self, Detected};
use fades_analysis::flexgrid::{self, Choice, Kept};
use fades_analysis::signal::mono_at_analysis_rate;
use fades_analysis::tempo::BpmRange;
use fades_decode::Track;
use fades_formats::tempo::TempoMap;
use fades_library::{Library, TrackRow};
use fades_separate::beats::BeatModel;

pub fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} not set"))
}

/// The library copy (`FADES_FLEXGRID_LIBRARY`), the beat model
/// (`FADES_FLEXGRID_MODEL`, checked by its hash, run with
/// `FADES_FLEXGRID_THREADS` threads, 2 when not set) and the folders stems
/// are looked for in (`FADES_FLEXGRID_STEMS`, `:` between them).
pub struct Setup {
    pub library: Library,
    pub model: BeatModel,
    stem_dirs: Vec<PathBuf>,
}

impl Setup {
    pub fn from_env() -> Self {
        let library = Library::open(env("FADES_FLEXGRID_LIBRARY")).expect("library");
        let model_path = PathBuf::from(env("FADES_FLEXGRID_MODEL"));
        assert!(
            fades_separate::beats::verify(&model_path),
            "not the beat model"
        );
        let threads = std::env::var("FADES_FLEXGRID_THREADS")
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(2);
        let stem_dirs = std::env::var("FADES_FLEXGRID_STEMS").map_or_else(
            |_| Vec::new(),
            |v| v.split(':').map(PathBuf::from).collect(),
        );
        Self {
            library,
            model: BeatModel::load(&model_path, threads).expect("model"),
            stem_dirs,
        }
    }

    /// The stem file of track `id`, when the library knows its stems and
    /// one of the folders holds them.
    pub fn stem_file(&self, id: i64) -> Option<PathBuf> {
        use fades_library::storage::{earlier_own_stem_file, own_stem_file, stem_file};
        let hash = self.library.stem_hash(id).ok()??;
        self.stem_dirs
            .iter()
            .flat_map(|d| {
                [
                    own_stem_file(d, hash),
                    earlier_own_stem_file(d, hash),
                    stem_file(d, hash),
                ]
            })
            .find(|p| p.is_file())
    }
}

/// A decoded track, what the model found in it and how long each part took.
pub struct Heard {
    pub row: TrackRow,
    pub track: Track,
    pub mono: Vec<f32>,
    /// The drum stem, mono at the analysis rate, when there is one.
    pub drums: Option<Vec<f32>>,
    /// The grid the library holds.
    pub today: TempoMap,
    pub found: Detected,
    pub model_ms: f64,
}

impl Heard {
    /// Track `id`, or why not.
    pub fn new(setup: &mut Setup, id: i64) -> Result<Self, String> {
        let row = setup
            .library
            .track(id)
            .map_err(|e| e.to_string())?
            .ok_or("not in the library")?;
        let today = row
            .grid_map
            .clone()
            .or_else(|| TempoMap::constant(row.bpm?, row.grid_anchor_s?))
            .ok_or("no grid")?;
        let track = fades_decode::decode_file(&row.path).map_err(|e| e.to_string())?;
        let mono = mono_at_analysis_rate(&track);
        let drums = setup
            .stem_file(id)
            .and_then(|f| fades_decode::decode_stems(f).ok())
            .and_then(|stems| stems.first().map(mono_at_analysis_rate));
        let started = Instant::now();
        let act = setup.model.activations(&mono).map_err(|e| e.to_string())?;
        let model_ms = started.elapsed().as_secs_f64() * 1e3;
        Ok(Self {
            found: beats::detect(&act),
            row,
            track,
            mono,
            drums,
            today,
            model_ms,
        })
    }

    /// The grid the rule chooses with the onsets of the mix, or of the
    /// drum stem when `drums` and the track has one.
    pub fn choice(&self, drums: bool) -> Result<Choice, Kept> {
        let stem = self.drums.as_deref().filter(|_| drums);
        let (onsets, _) = flexgrid::onset_audio(&self.mono, stem);
        flexgrid::analyse(
            &self.found,
            onsets,
            Some(&self.today),
            BpmRange::AUTOMATIC_SHOWN,
        )
    }

    /// The grid the track gets: the chosen one, else the one it has.
    pub fn new_grid(&self, choice: Option<&Choice>) -> TempoMap {
        choice.map_or_else(|| self.today.clone(), |c| c.map.clone())
    }

    pub fn title(&self) -> String {
        format!("{} - {}", self.row.artist, self.row.title)
    }
}

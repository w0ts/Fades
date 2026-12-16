//! A load that streams (`streaming`): the decoders write the mix and the
//! stems to raw files as they go (`Feed`'s file sink), and the deck plays
//! from them; what was decoded before the deck could start is written whole.
//! Whatever cannot be written plays from memory, as before.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fades_engine::streamed::{self, RawFile, SLOTS, Streamed};
use fades_engine::{Stems, Track};

use super::prepare::{Audio, Sources};
use crate::streaming::{self, Load};

/// What a streamed deck plays, and its mix (the deck's own layer when it
/// has no stems; kept for cutting samples and loops).
#[derive(Debug, Clone)]
pub(crate) struct StreamedAudio {
    pub play: Arc<Streamed>,
    /// `None` when the mix could not be written (the stems still stream).
    pub mix: Option<Arc<RawFile>>,
}

impl StreamedAudio {
    /// The bytes the deck's pool holds.
    pub(crate) fn pool_bytes(&self) -> usize {
        self.play.pool_bytes()
    }
}

/// Where a load's decoders write: the folder and the mix's and the stems'
/// raw files, when the load streams.
#[derive(Debug, Default)]
pub(super) struct Files {
    pub dir: Option<PathBuf>,
    pub mix: Option<PathBuf>,
    pub stems: Option<PathBuf>,
}

/// Decides whether the load of `sources` streams, and where to.
pub(super) fn files(sources: &Sources) -> Files {
    let Some(setup) = &sources.stream else {
        return Files::default();
    };
    let stem_file = sources.stems.is_some();
    let what = setup.decide(&sources.path, stem_file, sources.output_rate);
    if what == Load::Ram {
        return Files::default();
    }
    let dir = match streaming::ready_dir(&setup.dir) {
        Ok(dir) => dir.to_owned(),
        Err(e) => {
            log::warn!(
                "streaming: no folder {}, the deck plays from memory: {e}",
                setup.dir.display()
            );
            return Files::default();
        }
    };
    Files {
        mix: Some(streaming::file_in(&dir, "mix")),
        stems: stem_file.then(|| streaming::file_in(&dir, "stems")),
        dir: Some(dir),
    }
}

/// What the deck starts with when the load streams: the raw files the
/// decoders write to (or the audio written whole, when it was decoded
/// before the deck could start), played from a pool the reader fills. Falls
/// back to the audio in memory where a file cannot be written.
pub(super) fn settle(mix: Audio, stems: Option<Audio>, dir: &Path) -> Audio {
    let mix_raw = match &mix {
        Audio::Raw(raw) => Some(Arc::clone(raw)),
        Audio::Track(t) => whole(dir, "mix", t.sample_rate(), &[t.samples()]),
        _ => None,
    };
    let play_raw = match stems {
        None => match &mix_raw {
            Some(raw) => Arc::clone(raw),
            None => return mix,
        },
        Some(Audio::Raw(raw)) => raw,
        Some(Audio::Stems(s)) => {
            let layers: Vec<&[f32]> = s.0.iter().map(Track::samples).collect();
            match whole(dir, "stems", s.0[0].sample_rate(), &layers) {
                Some(raw) => raw,
                None => return Audio::Stems(s),
            }
        }
        Some(other) => return other,
    };
    let layers = play_raw.layout().layers;
    let play = Arc::new(Streamed::new(play_raw, 0..layers, SLOTS));
    streamed::watch(&play);
    Audio::Streamed(StreamedAudio { play, mix: mix_raw })
}

/// `layers` written whole to a new raw file in `dir`.
fn whole(dir: &Path, what: &str, rate: u32, layers: &[&[f32]]) -> Option<Arc<RawFile>> {
    let path = streaming::file_in(dir, what);
    streaming::write_whole(path, rate, layers)
        .map_err(|e| log::warn!("streaming: cannot write the {what}: {e}"))
        .ok()
        .map(Arc::new)
}

/// Once the decoders are done: writes whatever blocks the files still lack
/// from the whole audio (a file shorter than it said, a piece the feed
/// could not cut), so every place of the track can be read.
pub(super) fn complete(audio: &StreamedAudio, track: &Track, stems: Option<&Stems>) {
    let fill = |raw: &RawFile, layers: &[&[f32]]| match streaming::fill_missing(raw, layers) {
        Ok(0) => {}
        Ok(n) => log::info!("streaming: {n} blocks written after the decode"),
        Err(e) => log::warn!("streaming: cannot complete {}: {e}", raw.path().display()),
    };
    if let Some(mix) = &audio.mix {
        fill(mix, &[track.samples()]);
    }
    let plays_mix = audio
        .mix
        .as_ref()
        .is_some_and(|m| Arc::ptr_eq(audio.play.raw(), m));
    if !plays_mix && let Some(stems) = stems {
        let layers: Vec<&[f32]> = stems.0.iter().map(Track::samples).collect();
        fill(audio.play.raw(), &layers);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::deck_view::prepare::{Step, prepare};

    fn tone(frames: usize, seed: f32) -> Vec<f32> {
        (0..2 * frames)
            .map(|i| 0.5 * ((i / 2) as f32 * 0.01 * seed).sin())
            .collect()
    }

    /// A stem file forced to stream: the deck plays its four stems from one
    /// raw file and keeps its mix in another, each the bits decoding gives;
    /// both files go with the last owner.
    #[test]
    fn a_stem_file_streams_its_stems_and_its_mix_bit_for_bit() {
        let dir = std::env::temp_dir().join(format!("fades-stream-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mix = Track::from_stereo(44_100, tone(150_000, 1.0));
        let path = crate::sample_capture::write_wav(&dir, "a", &mix).unwrap();
        let stems = dir.join("a.fstem");
        let parts = [1.0, 2.0, 3.0, 4.0].map(|seed| tone(150_000, seed));
        let parts = parts.each_ref().map(Vec::as_slice);
        let made_by = fades_formats::bstem::Separation::earliest();
        fades_encode::write(&stems, 44_100, parts, &made_by, &mut |_| {}).unwrap();
        let stream_dir = dir.join("stream");
        let sources = Sources {
            path: path.clone(),
            cover: crate::covers::Source::None,
            read_tags: false,
            stems: Some(stems.clone()),
            output_rate: 48_000,
            auto_cue_db: None,
            stream: Some(streaming::Setup {
                dir: stream_dir.clone(),
                forced: true,
                live_stems: false,
                separator_to_load: false,
            }),
        };
        let steps = Mutex::new(Vec::new());
        let track = prepare(&sources, &|step| {
            steps.lock().unwrap().push(step);
            true
        });
        let track = track.unwrap().unwrap();
        let steps = steps.into_inner().unwrap();
        let Some(Step::Playable(p)) = steps.first() else {
            panic!("playable first");
        };
        let Audio::Streamed(s) = &p.audio else {
            panic!("streamed");
        };
        let decoded = crate::stems::decode(&stems, &fades_decode::Silent).unwrap();
        assert_eq!(s.play.layers(), 4);
        for (layer, stem) in decoded.0.iter().enumerate() {
            let back = s.play.raw().read_layer(layer, 0..stem.frames()).unwrap();
            assert_eq!(back, stem.samples(), "stem {layer}");
        }
        let mix = s.mix.as_ref().expect("the mix on flash");
        assert_eq!(
            mix.read_layer(0, 0..track.frames()).unwrap(),
            track.samples()
        );
        assert_eq!(std::fs::read_dir(&stream_dir).unwrap().count(), 2);
        drop(steps);
        // The reader may hold the pool for one of its rounds.
        let files = || std::fs::read_dir(&stream_dir).unwrap().count();
        let start = std::time::Instant::now();
        while files() > 0 && start.elapsed() < std::time::Duration::from_secs(2) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(files(), 0, "gone");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

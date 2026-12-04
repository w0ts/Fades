//! Everything a deck needs from the files, in the order it needs it: what
//! it takes to play (the first block of the audio and of the stems, the
//! cover), then the whole decoded track, then the waveforms. The pieces that
//! do not depend on each other are worked out at the same time; the deck
//! plays the audio as it decodes (`GrowingTrack`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{Scope, ScopedJoinHandle};

use eframe::egui;
use fades_engine::{GrowingTrack, STEMS, Stems, Track};

use super::feed::Feed;
use super::{COVER, StemPeaks};
use crate::covers;
use crate::stems::StemHead;
use crate::waveform::Peaks;

/// Where a load reads from.
pub(super) struct Sources {
    pub path: PathBuf,
    pub cover: covers::Source,
    pub stems: Option<PathBuf>,
    pub output_rate: u32,
    /// Places the cue where the sound starts, at this level (dB).
    pub auto_cue_db: Option<i32>,
}

/// What the deck plays.
pub(super) enum Audio {
    /// Still decoding: one layer (the track) or four (its stems).
    Partial(Arc<GrowingTrack>),
    Track(Arc<Track>),
    Stems(Arc<Stems>),
}

/// What it takes to start playing.
pub(super) struct Playable {
    pub audio: Audio,
    /// The track's length and rate.
    pub frames: usize,
    pub rate: u32,
    pub cover: Option<egui::ColorImage>,
    /// Present when the deck plays stems.
    pub stems: Option<StemHead>,
    pub auto_cue_s: Option<f64>,
}

/// The whole decoded track, and its stems when they were asked for and
/// could be read.
pub(super) struct Whole {
    pub track: Arc<Track>,
    pub stems: Option<Arc<Stems>>,
}

/// The waveforms of the track and of its stems.
pub(super) struct Waveforms {
    pub peaks: Peaks,
    pub stem_peaks: Option<Box<StemPeaks>>,
}

pub(super) enum Step {
    Playable(Box<Playable>),
    Whole(Box<Whole>),
    Waveforms(Box<Waveforms>),
}

/// A decoder at work, or what it gave.
enum Job<'scope, T> {
    Running(ScopedJoinHandle<'scope, T>),
    Done(T),
}

impl<T> Job<'_, T> {
    fn is_done(&self) -> bool {
        match self {
            Self::Running(h) => h.is_finished(),
            Self::Done(_) => true,
        }
    }

    /// Collects what it gave if it is done.
    fn settled(self) -> Self {
        match self {
            Self::Running(h) if h.is_finished() => Self::Done(joined(h)),
            job => job,
        }
    }

    fn wait(self) -> T {
        match self {
            Self::Running(h) => joined(h),
            Self::Done(v) => v,
        }
    }
}

/// The decoders of a load.
struct Decoding<'scope, 'env> {
    mix: Job<'scope, Result<Arc<Track>, String>>,
    stems: Option<Job<'scope, Option<Arc<Stems>>>>,
    stem_head: &'env Mutex<Option<StemHead>>,
    mix_feed: &'env Feed,
    stem_feed: &'env Feed,
}

/// Reads the track, and at the same time its stems and its cover, and hands
/// `send` each step as soon as it is there. Returns the decoded track, or
/// `None` when `send` says nobody waits any more. Stems that cannot be read
/// are left out (logged); a track that cannot be read is an error.
pub(super) fn prepare(
    sources: &Sources,
    send: &dyn Fn(Step) -> bool,
) -> Result<Option<Arc<Track>>, String> {
    let (wake, woken) = mpsc::channel();
    let mix_feed = Feed::new(1, sources.auto_cue_db, wake.clone());
    let stem_feed = Feed::new(STEMS, None, wake.clone());
    let stem_head = Mutex::new(None);
    std::thread::scope(|scope| {
        let mix = waking(scope, &wake, || {
            fades_decode::decode_file_with(&sources.path, &mix_feed)
                .map(Arc::new)
                .map_err(|e| e.to_string())
        });
        let stems = sources.stems.as_deref().map(|file| {
            waking(scope, &wake, || {
                read_stems(file, sources.output_rate, &stem_feed, &stem_head)
            })
        });
        let cover = scope.spawn(|| {
            sources
                .cover
                .read()
                .and_then(|b| covers::thumbnail(&b, COVER))
        });
        let decoding = Decoding {
            mix: Job::Running(mix),
            stems: stems.map(Job::Running),
            stem_head: &stem_head,
            mix_feed: &mix_feed,
            stem_feed: &stem_feed,
        };
        decoding.wait_for_start(&woken);
        let (mut playable, decoding) = decoding.start(sources.auto_cue_db)?;
        playable.cover = joined(cover);
        if !send(Step::Playable(Box::new(playable))) {
            return Ok(None);
        }
        let (track, stems) = decoding.finish()?;
        let peaks = {
            let track = Arc::clone(&track);
            scope.spawn(move || Peaks::compute(&track))
        };
        let whole = Whole {
            track: Arc::clone(&track),
            stems: stems.clone(),
        };
        if !send(Step::Whole(Box::new(whole))) {
            return Ok(None);
        }
        let waveforms = Waveforms {
            stem_peaks: stems.map(|s| Box::new(stem_peaks(&s.0))),
            peaks: joined(peaks),
        };
        Ok(send(Step::Waveforms(Box::new(waveforms))).then_some(track))
    })
}

/// Runs `work` on its own thread and wakes the waiting load when it ends
/// (also when it panics).
fn waking<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    wake: &Sender<()>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> ScopedJoinHandle<'scope, T> {
    struct Wake(Sender<()>);
    impl Drop for Wake {
        fn drop(&mut self) {
            // Nobody waits any more: nothing to wake.
            let _ = self.0.send(());
        }
    }
    let wake = Wake(wake.clone());
    scope.spawn(move || {
        let _wake = wake;
        work()
    })
}

/// The stems of `file`: what the file says about them goes to `head`
/// first, then they decode, heard by `feed`.
fn read_stems(
    file: &Path,
    output_rate: u32,
    feed: &Feed,
    head: &Mutex<Option<StemHead>>,
) -> Option<Arc<Stems>> {
    let warn = |e: String| log::warn!("stems of {}: {e}", file.display());
    let stem_head = crate::stems::head(file, output_rate).map_err(warn).ok()?;
    if let Ok(mut slot) = head.lock() {
        *slot = Some(stem_head);
    }
    crate::stems::decode(file, feed).map_err(warn).ok()
}

impl Decoding<'_, '_> {
    /// Waits until the track can start: the first block of the track (and
    /// of the stems, when asked for) is decoded, or the decoding is over.
    fn wait_for_start(&self, woken: &Receiver<()>) {
        loop {
            let mix = self.mix_feed.head().is_some() || self.mix.is_done();
            let stems = self
                .stems
                .as_ref()
                .is_none_or(|job| self.stem_feed.head().is_some() || job.is_done());
            if (mix && stems) || woken.recv().is_err() {
                return;
            }
        }
    }

    /// What starts the deck; the decoders go on.
    fn start(mut self, cue_db: Option<i32>) -> Result<(Playable, Self), String> {
        let (frames, rate, auto_cue_s, mix) = if let Some(head) = self.mix_feed.head() {
            let (frames, rate) = (head.track.frames(), head.track.sample_rate());
            (frames, rate, head.cue_s, Audio::Partial(head.track))
        } else {
            let track = self.mix.wait()?;
            self.mix = Job::Done(Ok(Arc::clone(&track)));
            let cue = cue_db
                .and_then(|db| crate::auto_cue::position(track.samples(), track.sample_rate(), db));
            (
                track.frames(),
                track.sample_rate(),
                cue,
                Audio::Track(track),
            )
        };
        let (audio, stems) = match self.stems_start() {
            Some(audio) => (audio, self.stem_head.lock().ok().and_then(|mut h| h.take())),
            None => (mix, None),
        };
        let playable = Playable {
            audio,
            frames,
            rate,
            cover: None,
            stems,
            auto_cue_s,
        };
        Ok((playable, self))
    }

    /// What the stems start with: decoding or decoded; `None` without
    /// stems (none asked for, or they cannot be read).
    fn stems_start(&mut self) -> Option<Audio> {
        let job = self.stems.take()?.settled();
        let partial = match &job {
            Job::Running(_) => self.stem_feed.head(),
            Job::Done(_) => None,
        };
        if let Some(head) = partial {
            self.stems = Some(job);
            return Some(Audio::Partial(head.track));
        }
        let stems = job.wait();
        self.stems = Some(Job::Done(stems.clone()));
        stems.map(Audio::Stems)
    }

    /// Waits for the decoders: the whole track and the stems.
    fn finish(self) -> Result<(Arc<Track>, Option<Arc<Stems>>), String> {
        Ok((self.mix.wait()?, self.stems.and_then(Job::wait)))
    }
}

fn joined<T>(handle: ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|p| std::panic::resume_unwind(p))
}

/// The waveform of each stem, one stem per thread.
fn stem_peaks(stems: &[Track; STEMS]) -> StemPeaks {
    std::thread::scope(|scope| {
        stems
            .each_ref()
            .map(|stem| scope.spawn(move || Peaks::compute(stem)))
            .map(joined)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, seed: f32) -> Vec<f32> {
        (0..2 * frames)
            .map(|i| {
                let t = (i / 2) as f32;
                let lead = if i / 2 < 70_000 { 0.0 } else { 1.0 };
                lead * 0.5 * (t * 0.01 * seed).sin() * (t * 0.0003).cos()
            })
            .collect()
    }

    /// Every frame of `partial` is the frame of `whole` once decoded.
    fn same_audio(partial: &GrowingTrack, layer: usize, whole: &Track) {
        assert_eq!(partial.frames(), whole.frames());
        assert!((0..partial.blocks()).all(|b| partial.is_ready(b)));
        for i in 0..whole.frames() as isize {
            assert_eq!(partial.frame(layer, i), whole.frame(i), "frame {i}");
        }
    }

    fn steps(sources: &Sources) -> (Result<Option<Arc<Track>>, String>, Vec<Step>) {
        let steps = Mutex::new(Vec::new());
        let result = prepare(sources, &|step| {
            steps.lock().unwrap().push(step);
            true
        });
        (result, steps.into_inner().unwrap())
    }

    /// The deck starts on the decoding audio; once whole, it is what reading
    /// each piece in turn gives: the same audio, stems, cue and waveforms.
    #[test]
    fn a_load_starts_while_decoding_and_ends_as_the_whole_track() {
        let dir = std::env::temp_dir().join(format!("fades-prepare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stems = dir.join("a.fstem");
        let mix = Track::from_stereo(44_100, tone(150_000, 1.0));
        let path = crate::sample_capture::write_wav(&dir, "a", &mix).unwrap();
        let parts = [1.0, 2.0, 3.0, 4.0].map(|seed| tone(20_000, seed));
        let parts = parts.each_ref().map(Vec::as_slice);
        let made_by = fades_formats::bstem::Separation::earliest();
        fades_encode::write(&stems, 44_100, parts, &made_by, &mut |_| {}).unwrap();
        let mut sources = Sources {
            path: path.clone(),
            cover: covers::Source::None,
            stems: None,
            output_rate: 48_000,
            auto_cue_db: Some(-60),
        };
        let track = fades_decode::decode_file(&path).unwrap();
        let (result, steps) = self::steps(&sources);
        assert_eq!(*result.unwrap().unwrap(), track);
        let [Step::Playable(p), Step::Whole(w), Step::Waveforms(waves)] = &steps[..] else {
            panic!("three steps in order");
        };
        let Audio::Partial(partial) = &p.audio else {
            panic!("starts while decoding");
        };
        same_audio(partial, 0, &track);
        assert_eq!((p.frames, p.rate), (track.frames(), 44_100));
        let cue = crate::auto_cue::position(track.samples(), 44_100, -60);
        assert!(cue.is_some_and(|c| c > 1.5), "found past the first block");
        assert_eq!(p.auto_cue_s, cue);
        assert!(p.stems.is_none() && w.stems.is_none());
        assert_eq!(*w.track, track);
        assert_eq!(waves.peaks, Peaks::compute(&track));

        sources.stems = Some(stems.clone());
        let (_, steps) = self::steps(&sources);
        let [Step::Playable(p), Step::Whole(w), Step::Waveforms(waves)] = &steps[..] else {
            panic!("three steps in order");
        };
        let decoded = crate::stems::decode(&stems, &fades_decode::Silent).unwrap();
        let played = w.stems.as_ref().unwrap();
        assert_eq!(played.0, decoded.0);
        match &p.audio {
            Audio::Partial(partial) => {
                for (layer, stem) in decoded.0.iter().enumerate() {
                    same_audio(partial, layer, stem);
                }
            }
            Audio::Stems(s) => assert_eq!(s.0, decoded.0, "decoded before the track"),
            Audio::Track(_) => panic!("the stems play"),
        }
        assert_eq!(p.stems.as_ref().map(|h| h.info.len()), Some(STEMS));
        for (peaks, stem) in waves.stem_peaks.as_ref().unwrap().iter().zip(&decoded.0) {
            assert_eq!(*peaks, Peaks::compute(stem));
        }

        assert!(
            prepare(&sources, &|_| false).unwrap().is_none(),
            "nobody waits"
        );
        let missing = Sources {
            path: dir.join("missing.wav"),
            ..sources
        };
        assert!(prepare(&missing, &|_| true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

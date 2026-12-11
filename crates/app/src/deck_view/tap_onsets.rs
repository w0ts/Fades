//! Tap tempo's onsets: worked out on a thread of their own at the first tap
//! that needs them (never on the interface's or the audio's thread), and
//! kept in memory with the loaded track only.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use fades_analysis::Transient;
use fades_decode::Track;
use fades_engine::streamed::RawFile;

/// Taps on a loaded track, waiting for its onsets.
#[derive(Debug, Clone, PartialEq)]
pub struct Tapped {
    /// The tempo of the taps alone.
    pub seed: f32,
    /// Where in the track each tap was, in seconds.
    pub taps: Vec<f32>,
}

/// Where the track's audio is.
pub(super) enum Source {
    /// Held in memory.
    Held(Arc<Track>),
    /// A deck that streams: its mix on flash.
    Flash(Arc<RawFile>),
    /// Neither: the file is decoded again.
    File(PathBuf),
}

impl Source {
    fn track(self) -> Result<Arc<Track>, String> {
        match self {
            Self::Held(track) => Ok(track),
            Self::Flash(mix) => {
                let layout = mix.layout();
                let samples = mix
                    .read_layer(0, 0..layout.frames)
                    .map_err(|e| e.to_string())?;
                Ok(Arc::new(Track::from_stereo(layout.rate, samples)))
            }
            Self::File(path) => fades_decode::decode_file(&path)
                .map(Arc::new)
                .map_err(|e| e.to_string()),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct TapOnsets {
    /// There once the work is started; filled when it is done.
    found: Option<Arc<OnceLock<Arc<[Transient]>>>>,
    waiting: Option<Tapped>,
}

impl TapOnsets {
    /// The latest taps take the place of any still waiting.
    pub(super) fn ask(&mut self, tapped: Tapped) {
        self.waiting = Some(tapped);
    }

    /// The waiting taps with the onsets, once both are there. `source` is
    /// asked for the audio when the work has not started yet; `None` from
    /// it: not there yet, ask again.
    pub(super) fn take(
        &mut self,
        source: impl FnOnce() -> Option<Source>,
    ) -> Option<(Tapped, Arc<[Transient]>)> {
        self.waiting.as_ref()?;
        if self.found.is_none() {
            self.found = Some(start(source()?));
        }
        let onsets = Arc::clone(self.found.as_ref()?.get()?);
        Some((self.waiting.take()?, onsets))
    }
}

/// Starts working the onsets out. Audio that cannot be read has none, and
/// the taps' own tempo then holds.
fn start(source: Source) -> Arc<OnceLock<Arc<[Transient]>>> {
    let found = Arc::new(OnceLock::new());
    let into = Arc::clone(&found);
    let spawned = std::thread::Builder::new()
        .name("tap onsets".into())
        .spawn(move || {
            let onsets = match source.track() {
                Ok(track) => fades_analysis::transients(&track),
                Err(e) => {
                    log::warn!("tap tempo: cannot read the track: {e}");
                    Vec::new()
                }
            };
            // Only this thread sets it.
            let _ = into.set(onsets.into());
        });
    if let Err(e) = spawned {
        log::warn!("tap tempo: cannot start the work: {e}");
        let _ = found.set(Vec::new().into());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks() -> Arc<Track> {
        let samples = (0..44_100 * 4)
            .flat_map(|i| {
                let s = if i % 22_050 < 200 { 0.8 } else { 0.0 };
                [s, s]
            })
            .collect();
        Arc::new(Track::from_stereo(44_100, samples))
    }

    fn tapped(seed: f32) -> Tapped {
        Tapped {
            seed,
            taps: vec![0.5, 1.0],
        }
    }

    #[test]
    fn the_latest_taps_wait_for_the_audio_and_the_work_is_done_once() {
        let mut onsets = TapOnsets::default();
        assert!(onsets.take(|| panic!("nothing asked")).is_none());
        onsets.ask(tapped(118.0));
        assert!(onsets.take(|| None).is_none(), "still decoding");
        onsets.ask(tapped(120.0));
        let track = clicks();
        let mut source = Some(Source::Held(Arc::clone(&track)));
        let (taps, found) = loop {
            if let Some(done) = onsets.take(|| source.take()) {
                break done;
            }
            std::thread::yield_now();
        };
        assert_eq!(taps, tapped(120.0));
        assert_eq!(found[..], fades_analysis::transients(&track)[..]);
        assert!(!found.is_empty());
        onsets.ask(tapped(121.0));
        let (_, again) = onsets.take(|| panic!("kept")).expect("at once");
        assert!(Arc::ptr_eq(&found, &again));
    }
}

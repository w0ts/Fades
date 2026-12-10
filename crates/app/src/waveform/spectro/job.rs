//! A track's spectrogram, worked out on a thread of its own once the track
//! is decoded (never on the interface's or the audio's thread), and kept in
//! memory with the loaded track only.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use fades_analysis::spectrogram::Spectrogram;
use fades_decode::Track;

use crate::waveform::FRAMES_PER_BIN;

/// The spectrogram of a loaded track: there once worked out. Dropping it
/// (another track loads) stops the work.
#[derive(Debug)]
pub struct SpectroJob {
    done: Arc<OnceLock<Spectrogram>>,
    stop: Arc<AtomicBool>,
}

impl SpectroJob {
    /// Starts working out `track`'s spectrogram, a column per waveform bin.
    pub fn start(track: Arc<Track>) -> Self {
        let done = Arc::new(OnceLock::new());
        let stop = Arc::new(AtomicBool::new(false));
        let (into, stopped) = (Arc::clone(&done), Arc::clone(&stop));
        let spawned = std::thread::Builder::new()
            .name("spectrogram".into())
            .spawn(move || {
                let phase = crate::memory::phase();
                let samples = track.samples();
                let rate = track.sample_rate();
                if let Some(s) = Spectrogram::compute(samples, rate, FRAMES_PER_BIN, 1, &stopped) {
                    // Only this thread sets it.
                    let _ = into.set(s);
                }
                phase.end("load: spectrogram");
            });
        if let Err(e) = spawned {
            log::warn!("cannot start the spectrogram: {e}");
        }
        Self { done, stop }
    }

    /// The spectrogram, once worked out.
    pub fn get(&self) -> Option<&Spectrogram> {
        self.done.get()
    }
}

impl Drop for SpectroJob {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spectrogram_comes_from_its_own_thread_as_computing_it_gives_it() {
        let track = Arc::new(super::super::tests::tone_track(440.0, 1.0));
        let job = SpectroJob::start(Arc::clone(&track));
        let start = std::time::Instant::now();
        while job.get().is_none() {
            assert!(start.elapsed().as_secs() < 30, "never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            job.get(),
            Some(&super::super::tests::spectrogram_of(&track))
        );
    }
}

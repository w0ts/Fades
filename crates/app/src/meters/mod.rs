//! The meter strip at the top of the Performance page, in two lines: memory,
//! processor and (when the separator runs on a graphics processor) the
//! GPU; then the audio callback's load and the stemming speed. A thread reads the
//! process once a second while the strip is on screen (the screen touches
//! it every frame; a few seconds without a touch and the thread ends) and
//! writes into rings; the screen copies them each frame.

mod os;
mod ring;
mod series;
mod strip;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub use strip::{column, strip};

use os::{NO_AUDIO, System};
use series::{Sampler, Series};

/// How often the thread reads.
const PERIOD: Duration = Duration::from_secs(1);
/// The strip counts as gone when it was not drawn for this long (the screen
/// asks for a frame each second while it is up).
const GONE_AFTER: Duration = Duration::from_secs(4);

/// What the screen and the thread share.
struct Shared {
    series: Mutex<Series>,
    audio: AtomicU32,
    /// When the strip was last drawn, in ms after `epoch`.
    seen_ms: AtomicU64,
    running: AtomicBool,
    epoch: Instant,
}

/// Whether the strip was last drawn at `seen_ms` and it is `now_ms`: gone.
fn is_gone(seen_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(seen_ms) > GONE_AFTER.as_millis() as u64
}

pub struct Meters {
    shared: Arc<Shared>,
}

impl Default for Meters {
    fn default() -> Self {
        Self::new()
    }
}

impl Meters {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                series: Mutex::new(Series::default()),
                audio: AtomicU32::new(NO_AUDIO),
                seen_ms: AtomicU64::new(0),
                running: AtomicBool::new(false),
                epoch: Instant::now(),
            }),
        }
    }

    /// The audio callback's load in thousandths, as the engine reports it
    /// (`None`: no engine).
    pub fn set_audio_load(&self, permille: Option<u64>) {
        let value = permille.map_or(NO_AUDIO, |p| {
            u32::try_from(p).map_or(NO_AUDIO - 1, |p| p.min(NO_AUDIO - 1))
        });
        self.shared.audio.store(value, Ordering::Relaxed);
    }

    /// Called every frame the strip is drawn: keeps the thread running, and
    /// starts it when it is not.
    pub fn touch(&self) {
        self.shared
            .seen_ms
            .store(now_ms(&self.shared), Ordering::Relaxed);
        if !self.shared.running.swap(true, Ordering::AcqRel) {
            let shared = Arc::clone(&self.shared);
            let started = std::thread::Builder::new()
                .name("meters".into())
                .spawn(move || sample(&shared));
            if let Err(e) = started {
                log::warn!("meters: the sampling thread did not start: {e}");
                self.shared.running.store(false, Ordering::Release);
            }
        }
    }

    /// A copy of the series.
    pub fn snapshot(&self) -> Series {
        *self
            .shared
            .series
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn now_ms(shared: &Shared) -> u64 {
    u64::try_from(shared.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The thread: reads once a second until the strip has been gone for a few
/// seconds. Not the screen's thread and not the audio's.
fn sample(shared: &Arc<Shared>) {
    fades_separate::lower_current_priority();
    let mut sampler = Sampler::new(System::new(Arc::clone(shared)));
    let mut last = Instant::now();
    loop {
        std::thread::sleep(PERIOD);
        if is_gone(shared.seen_ms.load(Ordering::Relaxed), now_ms(shared)) {
            shared.running.store(false, Ordering::Release);
            // Drawn again between the check and the store: carry on, if
            // no new thread took over.
            let back = !is_gone(shared.seen_ms.load(Ordering::Relaxed), now_ms(shared))
                && shared
                    .running
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok();
            if !back {
                return;
            }
        }
        let wall = u64::try_from(last.elapsed().as_nanos()).unwrap_or(u64::MAX);
        last = Instant::now();
        let mut series = shared.series.lock().unwrap_or_else(PoisonError::into_inner);
        sampler.tick(wall, &mut series);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_is_gone_after_a_few_seconds_without_a_frame() {
        assert!(!is_gone(1_000, 2_000));
        assert!(!is_gone(1_000, 5_000));
        assert!(is_gone(1_000, 5_001));
        assert!(!is_gone(5_000, 1_000));
    }

    #[test]
    fn the_audio_load_is_handed_over() {
        let meters = Meters::new();
        assert_eq!(meters.snapshot().audio.last(), None);
        meters.set_audio_load(Some(250));
        assert_eq!(meters.shared.audio.load(Ordering::Relaxed), 250);
        meters.set_audio_load(None);
        assert_eq!(meters.shared.audio.load(Ordering::Relaxed), NO_AUDIO);
    }
}

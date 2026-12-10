//! The live key readout's worker and its text: a thread reads the copy of
//! the main output the engine sends (`Command::KeyTap`), follows its key
//! (`fades_analysis::live_key`) and leaves each reading in an atomic the
//! screen reads.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use fades_analysis::live_key::{LiveKey, Reading, Scale, Tonality};
use fades_engine::{Command, RecordFeed, record_tap};
use fades_formats::nml::{KeyNotation, MusicalKey};

use crate::i18n::tr;

/// How much of the main output the copy holds, in seconds: the worker reads
/// it many times a second, so a full copy means the worker stalled.
const TAP_SECONDS: f64 = 2.0;
/// How often the worker reads the copy.
const READ_EVERY: Duration = Duration::from_millis(100);

/// Starts and stops the worker; holds the last reading.
#[derive(Debug)]
pub(crate) struct Follower {
    reading: Arc<AtomicU8>,
    running: Option<Running>,
}

impl Default for Follower {
    /// Nothing is read yet: byte 0 would decode as C major, which the
    /// readout showed at start and in silence.
    fn default() -> Self {
        Self {
            reading: Arc::new(AtomicU8::new(Reading::default().encode())),
            running: None,
        }
    }
}

#[derive(Debug)]
struct Running {
    rate: u32,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Not joined: the worker sees the flag within `READ_EVERY` and ends
        // on its own, and the screen does not wait for it.
        drop(self.thread.take());
    }
}

impl Follower {
    /// Follows the main output while `on` and an engine runs at `rate`;
    /// the command that gives the engine its copy, or takes it back, when
    /// that changes.
    pub(crate) fn sync(&mut self, on: bool, rate: Option<u32>) -> Option<Command> {
        let wanted = rate.filter(|_| on);
        if self.running.as_ref().map(|r| r.rate) == wanted {
            return None;
        }
        let was_running = self.running.is_some();
        self.stop();
        let stopped = was_running.then_some(Command::KeyTap(None));
        let Some(rate) = wanted else {
            return stopped;
        };
        let (tap, feed) = record_tap(rate, TAP_SECONDS);
        let stop = Arc::new(AtomicBool::new(false));
        let reading = Arc::clone(&self.reading);
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("live key".into())
            .spawn(move || follow(feed, rate, &reading, &flag));
        match thread {
            Ok(thread) => {
                self.running = Some(Running {
                    rate,
                    stop,
                    thread: Some(thread),
                });
                Some(Command::KeyTap(Some(tap)))
            }
            Err(e) => {
                log::warn!("cannot start the live key reader: {e}");
                stopped
            }
        }
    }

    /// The engine was replaced: its copy went with it.
    pub(crate) fn forget(&mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.running = None;
        self.reading
            .store(Reading::default().encode(), Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub(crate) fn reading(&self) -> Reading {
        Reading::decode(self.reading.load(Ordering::Relaxed))
    }

    /// Shows `reading` as if the worker had found it.
    #[cfg(test)]
    pub(crate) fn show(&self, reading: Reading) {
        self.reading.store(reading.encode(), Ordering::Relaxed);
    }
}

fn follow(mut feed: RecordFeed, rate: u32, reading: &AtomicU8, stop: &AtomicBool) {
    let mut key = LiveKey::new(rate);
    let mut block = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        block.clear();
        feed.drain(&mut block);
        if let Some(r) = key.feed(&block)
            && !stop.load(Ordering::Relaxed)
        {
            reading.store(r.encode(), Ordering::Relaxed);
        }
        std::thread::sleep(READ_EVERY);
    }
}

/// The root as the app writes it with sharps (`A#`).
fn root(t: Tonality) -> String {
    MusicalKey::from_value(t.root % 12).map_or_else(String::new, |k| k.name(KeyNotation::Sharps))
}

/// What the readout shows: the root and the scale (`A# lydian`), or a dash.
pub(crate) fn label(reading: Reading) -> String {
    reading.tonality.map_or_else(
        || "—".to_owned(),
        |t| format!("{} {}", root(t), tr(t.scale.name())),
    )
}

/// The widest label the readout can show, to keep its width still.
pub(crate) fn widest_label() -> String {
    label(Reading {
        tonality: Some(Tonality {
            root: 1,
            scale: Scale::Mixolydian,
        }),
        steady: true,
    })
}

/// The readout's tooltip: what it is, the key in words, and whether it is
/// sure.
pub(crate) fn tooltip(reading: Reading) -> String {
    let what = tr("Key of the main output, followed live");
    match reading.tonality {
        None => format!("{what}: {}", tr("nothing tonal is playing")),
        Some(t) => {
            let name = root(t);
            let spoken = match name.strip_suffix('#') {
                Some(note) => format!("{note} {}", tr("sharp")),
                None => name,
            };
            let sure = if reading.steady {
                String::new()
            } else {
                format!(" ({})", tr("not sure yet"))
            };
            format!("{what}: {spoken} {}{sure}", tr(t.scale.name()))
        }
    }
}

/// The key the readout's colour comes from: the root with the scale's
/// major or minor.
pub(crate) fn wheel_key(t: Tonality) -> Option<MusicalKey> {
    let minor = t.scale.quality() == Scale::Minor;
    MusicalKey::from_value(t.root % 12 + if minor { 12 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(root: u8, scale: Scale, steady: bool) -> Reading {
        Reading {
            tonality: Some(Tonality { root, scale }),
            steady,
        }
    }

    #[test]
    fn the_label_is_the_root_in_sharps_and_the_scale() {
        assert_eq!(label(reading(10, Scale::Lydian, true)), "A# lydian");
        assert_eq!(label(reading(9, Scale::Minor, false)), "A minor");
        assert_eq!(label(Reading::default()), "—");
        let widest = widest_label().chars().count();
        for root in 0..12 {
            for scale in Scale::MODES {
                assert!(label(reading(root, scale, true)).chars().count() <= widest);
            }
        }
    }

    #[test]
    fn the_tooltip_spells_the_key_and_says_when_unsure() {
        assert_eq!(
            tooltip(reading(6, Scale::Dorian, true)),
            "Key of the main output, followed live: F sharp dorian"
        );
        assert!(tooltip(reading(0, Scale::Major, false)).ends_with("C major (not sure yet)"));
        assert!(tooltip(Reading::default()).ends_with("nothing tonal is playing"));
    }

    #[test]
    fn a_new_follower_reads_nothing_not_c_major() {
        let f = Follower::default();
        assert_eq!(f.reading().tonality, None);
        assert_eq!(label(f.reading()), "\u{2014}");
    }

    #[test]
    fn the_colour_follows_the_major_or_minor_key() {
        let dorian = wheel_key(Tonality {
            root: 2,
            scale: Scale::Dorian,
        });
        assert_eq!(dorian, MusicalKey::parse("Dm"));
        let lydian = wheel_key(Tonality {
            root: 5,
            scale: Scale::Lydian,
        });
        assert_eq!(lydian, MusicalKey::parse("F"));
    }

    #[test]
    fn the_worker_starts_once_restarts_on_a_new_rate_and_stops() {
        let mut f = Follower::default();
        assert!(matches!(
            f.sync(true, Some(44_100)),
            Some(Command::KeyTap(Some(_)))
        ));
        assert!(f.sync(true, Some(44_100)).is_none(), "already running");
        assert!(matches!(
            f.sync(true, Some(48_000)),
            Some(Command::KeyTap(Some(_)))
        ));
        assert!(matches!(
            f.sync(false, Some(48_000)),
            Some(Command::KeyTap(None))
        ));
        assert!(!f.is_running());
        assert!(f.sync(false, Some(48_000)).is_none());
        assert!(f.sync(true, None).is_none(), "no engine, nothing to follow");
        f.show(reading(1, Scale::Major, true));
        assert_eq!(f.reading(), reading(1, Scale::Major, true));
        f.forget();
        assert_eq!(f.reading(), Reading::default());
    }
}

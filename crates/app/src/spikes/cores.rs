//! The callbacks where a channel worker had no core of its own and ran on
//! the audio thread's: the system then gives the two threads one core, and
//! the callback costs what all the channels cost one after the other. It
//! shows two ways: the worker starts a long while after it was sent its
//! channel (it waited for the audio thread's core), or a channel on the
//! audio thread takes its usual time plus the worker's whole run (the
//! worker took the core in the middle of it). Pure: the summariser counts
//! them.

use std::collections::BTreeMap;

use super::file::{Callback, Channel, SpikeFile};

/// A worker that starts this late (µs) waited for a core.
pub const LATE_US: u32 = 1_000;

/// The least run (µs) of a worker that a stretch is matched against:
/// shorter ones are lost in a channel's own spread.
const LEAST_RUN_US: u32 = 300;

/// How near the stretch comes to the worker's run, as a share of the run.
const MATCH: f64 = 0.35;

/// The share of a channel's runs at or under its usual run: a high one, so
/// that a keylock's heavier blocks (one in a few) count as usual.
const USUAL_SHARE: f64 = 0.9;

/// How a callback shows that a worker ran on the audio thread's core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneCore {
    /// The worker started at least [`LATE_US`] after it was sent work.
    Late,
    /// A channel on the audio thread took its usual time plus about the
    /// worker's whole run.
    Stretched,
}

impl OneCore {
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Late => "the worker started late",
            Self::Stretched => "the worker took the audio thread's core",
        }
    }
}

/// A channel's key: its engine, its slot and its state.
type Key = (bool, u8, u16);

fn key(ch: &Channel) -> Key {
    (ch.test, ch.n, ch.state)
}

fn late(c: &Callback) -> bool {
    c.ch.iter().any(|ch| ch.by > 0 && ch.wake >= LATE_US)
}

/// Each channel's usual run in a file (µs): the run [`USUAL_SHARE`] of its
/// runs stay at or under, over the callbacks whose workers started on time,
/// by engine, slot and state.
pub fn usual_runs(file: &SpikeFile) -> BTreeMap<Key, u32> {
    let mut runs: BTreeMap<Key, Vec<u32>> = BTreeMap::new();
    for c in file.callbacks.iter().filter(|c| !late(c)) {
        for ch in c.ch.iter().filter(|ch| ch.run > 0) {
            runs.entry(key(ch)).or_default().push(ch.run);
        }
    }
    runs.into_iter()
        .map(|(k, mut v)| {
            v.sort_unstable();
            let at = ((v.len() - 1) as f64 * USUAL_SHARE) as usize;
            (k, v[at])
        })
        .collect()
}

/// Whether `c` shows a worker on the audio thread's core, and how;
/// `usual` from [`usual_runs`].
pub fn one_core(c: &Callback, usual: &BTreeMap<Key, u32>) -> Option<OneCore> {
    if late(c) {
        return Some(OneCore::Late);
    }
    // Each worker's whole run in this callback.
    let mut workers: BTreeMap<u8, u32> = BTreeMap::new();
    for ch in c.ch.iter().filter(|ch| ch.by > 0) {
        *workers.entry(ch.by).or_default() += ch.run;
    }
    let stretched = c.ch.iter().filter(|ch| ch.by == 0).any(|ch| {
        let Some(&normal) = usual.get(&key(ch)) else {
            return false;
        };
        let excess = f64::from(ch.run.saturating_sub(normal));
        workers
            .values()
            .filter(|&&run| run >= LEAST_RUN_US)
            .any(|&run| (excess - f64::from(run)).abs() < MATCH * f64::from(run))
    });
    stretched.then_some(OneCore::Stretched)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(n: u8, run: u32, by: u8, wake: u32) -> Channel {
        Channel {
            n,
            run,
            wake,
            by,
            state: 0b11,
            prep: 0,
            test: true,
        }
    }

    fn callback(ch: Vec<Channel>) -> Callback {
        Callback {
            frames: 256,
            ch,
            ..Callback::default()
        }
    }

    fn file(callbacks: Vec<Callback>) -> SpikeFile {
        SpikeFile {
            sample_rate: 48_000,
            callbacks,
            ..SpikeFile::default()
        }
    }

    /// Two decks side by side: A on the worker, B on the audio thread.
    fn calm() -> Callback {
        callback(vec![channel(0, 2_100, 1, 18), channel(1, 2_200, 0, 0)])
    }

    #[test]
    fn a_worker_that_starts_a_millisecond_late_waited_for_a_core() {
        let usual = usual_runs(&file(vec![calm(); 5]));
        let waited = callback(vec![channel(0, 2_150, 1, 2_153), channel(1, 4_306, 0, 0)]);
        assert_eq!(one_core(&waited, &usual), Some(OneCore::Late));
        assert_eq!(one_core(&calm(), &usual), None);
    }

    #[test]
    fn a_channel_stretched_by_the_worker_s_run_shared_its_core() {
        let usual = usual_runs(&file(vec![calm(); 5]));
        // Measured on the iPad: B took 4178 us, A 2039 us on time.
        let shared = callback(vec![channel(0, 2_039, 1, 20), channel(1, 4_178, 0, 0)]);
        assert_eq!(one_core(&shared, &usual), Some(OneCore::Stretched));
    }

    #[test]
    fn a_slow_channel_that_does_not_match_the_worker_is_not_counted() {
        let usual = usual_runs(&file(vec![calm(); 5]));
        // Both lanes a third slower together: the clock, not a shared core.
        let slower = callback(vec![channel(0, 2_800, 1, 20), channel(1, 2_900, 0, 0)]);
        assert_eq!(one_core(&slower, &usual), None);
        // A stretch far beyond the worker's run is something else.
        let other = callback(vec![channel(0, 400, 1, 20), channel(1, 4_000, 0, 0)]);
        assert_eq!(one_core(&other, &usual), None, "1800 us against 400");
    }

    #[test]
    fn the_usual_run_leaves_the_late_callbacks_out() {
        let mut callbacks = vec![calm(); 3];
        callbacks.extend(vec![
            callback(vec![
                channel(0, 2_150, 1, 2_153),
                channel(1, 4_306, 0, 0)
            ]);
            4
        ]);
        let usual = usual_runs(&file(callbacks));
        assert_eq!(usual.get(&(true, 1, 0b11)), Some(&2_200));
    }

    #[test]
    fn a_keylock_s_heavier_block_is_usual_not_a_shared_core() {
        // Light keylock: most blocks 450 us, one in four 1250 us; the worker
        // renders two decks of 450 us.
        let block = |b: u32| callback(vec![channel(0, 900, 1, 18), channel(1, b, 0, 0)]);
        let runs: Vec<Callback> = (0..40)
            .map(|i| block(if i % 4 == 0 { 1_250 } else { 450 }))
            .collect();
        let usual = usual_runs(&file(runs));
        assert_eq!(one_core(&block(1_250), &usual), None);
        assert_eq!(
            one_core(&block(2_150), &usual),
            Some(OneCore::Stretched),
            "the heavier block plus the worker's 900 us"
        );
    }

    #[test]
    fn a_channel_never_seen_on_time_has_no_usual_run() {
        let usual = usual_runs(&file(vec![]));
        let lone = callback(vec![channel(0, 2_039, 1, 20), channel(1, 4_178, 0, 0)]);
        assert_eq!(one_core(&lone, &usual), None);
    }
}

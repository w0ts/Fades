//! The Diagnose recorder's audio side: the last seconds of callbacks, one
//! record each, in a ring made when the engine is built.
//!
//! While the Diagnose switch is on ([`set_enabled`]) the engine's real
//! callback writes a record at its end: when it started on the shared clock
//! ([`now_ns`], which the app's own events use too), how long it took, and
//! for each channel how long its rendering took, how late a worker started
//! it and which thread ran it, with the deck's state word
//! (`fades_deck::activity`). While the device test's engine renders inside
//! it (`Command::Shadow`), that engine's time and its channels are recorded
//! too, beside this engine's own (`nested`). Off, the callback pays one
//! relaxed load.
//!
//! One writer (the engine's callback), any number of readers. Every slot is
//! a small sequence lock made of atomics: the writer marks the slot, writes
//! it, then stamps it with the record's number; a reader that copied a slot
//! while it was being written finds the stamp changed and drops the copy.
//! Nothing here allocates or locks on the audio thread.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};
use std::time::{Duration, Instant};

use crate::SLOTS;

/// Records kept: at 48 kHz, 4096 callbacks are 22 s of 256-frame blocks
/// and still 4 s of 48-frame ones, more than the 3 s a spike file takes.
pub const CAPACITY: usize = 4096;

/// The channel plays a sample deck (bit 14 of a channel's state word; the
/// deck's own bits stop at 13).
pub const SAMPLE_DECK: u16 = 1 << 14;
/// The channel plays a live input.
pub const LIVE_INPUT: u16 = 1 << 15;

/// Words of a record: the callback's six, then two per channel of this
/// engine and two per channel of the nested one.
const WORDS: usize = 6 + 4 * SLOTS;
/// Where the nested engine's channels start in a record's words.
const NESTED_AT: usize = 6 + 2 * SLOTS;

static ENABLED: AtomicBool = AtomicBool::new(false);
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Turns the recording on or off (the Diagnose switch). Not for the audio
/// thread the first time: it sets the shared clock's start.
pub fn set_enabled(on: bool) {
    epoch();
    ENABLED.store(on, Ordering::Relaxed);
}

/// Whether the callbacks are recorded: one relaxed load.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

fn epoch() -> Instant {
    *EPOCH.get_or_init(Instant::now)
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// Now on the shared clock, in nanoseconds since it started.
pub fn now_ns() -> u64 {
    nanos(epoch().elapsed())
}

/// `instant` on the shared clock (0 when it is before the clock started).
pub fn at_ns(instant: Instant) -> u64 {
    nanos(instant.saturating_duration_since(epoch()))
}

/// `at_ns` for the audio thread: `None` until the clock has started (it is
/// never started there).
fn at_ns_started(instant: Instant) -> Option<u64> {
    EPOCH
        .get()
        .map(|epoch| nanos(instant.saturating_duration_since(*epoch)))
}

/// A duration in nanoseconds, kept in 32 bits (4.29 s at most).
pub(crate) fn ns32(d: Duration) -> u32 {
    u32::try_from(d.as_nanos()).unwrap_or(u32::MAX)
}

/// One channel in one callback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChannelRecord {
    /// Rendering its source and stem controls, in ns (0: nothing rendered).
    pub run_ns: u32,
    /// How late a worker started this one, in ns (0: rendered on the audio
    /// thread): from the audio thread sending the block's channels for the
    /// worker's first channel (its wake), from its previous channel's end
    /// for a later one (`worker_times::start_delay`).
    pub wake_ns: u32,
    /// The thread that rendered it: 0 the audio thread, n worker n - 1.
    pub ran_by: u8,
    /// The deck's state word (`fades_deck::activity`), or
    /// [`SAMPLE_DECK`] / [`LIVE_INPUT`].
    pub activity: u16,
    /// The deck's prepared keylock starts in the block
    /// (`fades_deck::handover`: awaited, handed over, made in place).
    pub prepare: u8,
}

/// One callback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallbackRecord {
    /// When it started, on the shared clock ([`now_ns`]).
    pub start_ns: u64,
    pub took_ns: u32,
    pub frames: u32,
    /// The channels' part: sending them to workers, the audio thread's own
    /// share and its wait for the rest. The remainder of `took_ns` is the
    /// nested engine (`nested_ns`), then the effects, the mixer and the
    /// master.
    pub channels_ns: u32,
    /// The audio thread's wait for the workers.
    pub wait_ns: u32,
    /// The channels sent to workers (bit n: channel n).
    pub side_by_side: u8,
    /// The workers' work interval (`workgroup`, Apple platforms): bit n,
    /// worker n is a member; bit 4 + n, its last instance did not open.
    pub workgroup: u8,
    /// The device's dropouts and the streamed decks' misses so far (low 32
    /// bits): a rise between two records happened between them.
    pub xruns: u32,
    pub misses: u32,
    /// Keylock starts made in place by decks a preparer serves, so far
    /// (`fades_deck::prepare::fallbacks`, low 32 bits).
    pub fallbacks: u32,
    pub channels: [ChannelRecord; SLOTS],
    /// The device test's engine rendered inside this callback
    /// (`Command::Shadow`): its whole time, part of `took_ns`, and its
    /// channels' part of that, in ns (0: none rendered).
    pub nested_ns: u32,
    pub nested_channels_ns: u32,
    /// The nested engine's channels, as `channels`.
    pub nested: [ChannelRecord; SLOTS],
}

impl CallbackRecord {
    /// The time the block's frames last at `sample_rate`, in ns.
    pub fn budget_ns(&self, sample_rate: u32) -> u64 {
        u64::from(self.frames) * 1_000_000_000 / u64::from(sample_rate.max(1))
    }

    /// The callback's load in permille of its budget.
    pub fn load_permille(&self, sample_rate: u32) -> u64 {
        u64::from(self.took_ns) * 1000 / self.budget_ns(sample_rate).max(1)
    }
}

fn pair(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

fn halves(word: u64) -> (u32, u32) {
    (word as u32, (word >> 32) as u32)
}

/// Writes `channels` two words each from `words[at]` on.
fn encode_channels(channels: &[ChannelRecord; SLOTS], words: &mut [u64; WORDS], at: usize) {
    for (i, c) in channels.iter().enumerate() {
        words[at + 2 * i] = pair(c.run_ns, c.wake_ns);
        words[at + 1 + 2 * i] =
            u64::from(c.ran_by) | (u64::from(c.activity) << 8) | (u64::from(c.prepare) << 24);
    }
}

fn decode_channels(words: &[u64; WORDS], at: usize) -> [ChannelRecord; SLOTS] {
    std::array::from_fn(|i| {
        let (run_ns, wake_ns) = halves(words[at + 2 * i]);
        let tail = words[at + 1 + 2 * i];
        ChannelRecord {
            run_ns,
            wake_ns,
            ran_by: tail as u8,
            activity: (tail >> 8) as u16,
            prepare: (tail >> 24) as u8,
        }
    })
}

fn encode(r: &CallbackRecord) -> [u64; WORDS] {
    let mut words = [0u64; WORDS];
    words[0] = r.start_ns;
    words[1] = pair(r.took_ns, r.frames);
    words[2] = pair(r.channels_ns, r.wait_ns);
    words[3] = pair(r.xruns, r.misses);
    words[4] = pair(
        u32::from(r.side_by_side) | (u32::from(r.workgroup) << 8),
        r.fallbacks,
    );
    words[5] = pair(r.nested_ns, r.nested_channels_ns);
    encode_channels(&r.channels, &mut words, 6);
    encode_channels(&r.nested, &mut words, NESTED_AT);
    words
}

fn decode(words: &[u64; WORDS]) -> CallbackRecord {
    let (took_ns, frames) = halves(words[1]);
    let (channels_ns, wait_ns) = halves(words[2]);
    let (xruns, misses) = halves(words[3]);
    let (nested_ns, nested_channels_ns) = halves(words[5]);
    CallbackRecord {
        start_ns: words[0],
        took_ns,
        frames,
        channels_ns,
        wait_ns,
        side_by_side: words[4] as u8,
        workgroup: (words[4] >> 8) as u8,
        fallbacks: (words[4] >> 32) as u32,
        xruns,
        misses,
        channels: decode_channels(words, 6),
        nested_ns,
        nested_channels_ns,
        nested: decode_channels(words, NESTED_AT),
    }
}

/// A record's place: its stamp (the record's number plus one; 0 while it
/// is written or before the first) and its words.
#[derive(Debug)]
struct Slot {
    stamp: AtomicU64,
    words: [AtomicU64; WORDS],
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            stamp: AtomicU64::new(0),
            words: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

/// The last [`CAPACITY`] callbacks of one engine.
#[derive(Debug)]
pub struct CallbackRing {
    sample_rate: u32,
    /// Records written so far.
    written: AtomicU64,
    slots: Box<[Slot]>,
}

impl CallbackRing {
    /// Allocates: never on the audio thread.
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            written: AtomicU64::new(0),
            slots: (0..CAPACITY).map(|_| Slot::default()).collect(),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Records written since the ring was made.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    /// Adds a record. One writer only: the engine's callback (a test may
    /// write its own ring).
    pub fn push(&self, record: &CallbackRecord) {
        let n = self.written.load(Ordering::Relaxed);
        let slot = &self.slots[(n % CAPACITY as u64) as usize];
        slot.stamp.store(0, Ordering::Relaxed);
        fence(Ordering::Release);
        for (word, value) in slot.words.iter().zip(encode(record)) {
            word.store(value, Ordering::Relaxed);
        }
        slot.stamp.store(n + 1, Ordering::Release);
        self.written.store(n + 1, Ordering::Release);
    }

    /// Appends to `out` the records numbered from `after` on that are still
    /// in the ring and were not being overwritten while copied, oldest
    /// first; returns the count written so far, for the next call.
    pub fn read_after(&self, after: u64, out: &mut Vec<CallbackRecord>) -> u64 {
        let end = self.written();
        let start = after.max(end.saturating_sub(CAPACITY as u64));
        for n in start..end {
            let slot = &self.slots[(n % CAPACITY as u64) as usize];
            let stamp = slot.stamp.load(Ordering::Acquire);
            if stamp != n + 1 {
                continue;
            }
            let words: [u64; WORDS] =
                std::array::from_fn(|i| slot.words[i].load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            if slot.stamp.load(Ordering::Relaxed) == stamp {
                out.push(decode(&words));
            }
        }
        end
    }
}

/// What the engine's callback hands the ring at its end.
#[derive(Debug)]
pub(crate) struct Callback {
    pub started: Instant,
    pub took: Duration,
    pub frames: usize,
}

/// Writes `callback`'s record, `fill` adding the channels' part.
pub(crate) fn record(
    ring: &CallbackRing,
    callback: &Callback,
    fill: impl FnOnce(&mut CallbackRecord),
) {
    let Some(start_ns) = at_ns_started(callback.started) else {
        return;
    };
    let mut record = CallbackRecord {
        start_ns,
        took_ns: ns32(callback.took),
        frames: u32::try_from(callback.frames).unwrap_or(u32::MAX),
        ..CallbackRecord::default()
    };
    fill(&mut record);
    ring.push(&record);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn sample(n: u64) -> CallbackRecord {
        let mut r = CallbackRecord {
            start_ns: 1_000_000 * n,
            took_ns: 4_000_000 + n as u32,
            frames: 256,
            channels_ns: 3_000_000,
            wait_ns: 700_000,
            side_by_side: 0b11,
            workgroup: 0b1001_0011,
            xruns: 2,
            misses: u32::MAX,
            fallbacks: 0xDEAD_BEEF,
            ..CallbackRecord::default()
        };
        r.channels[1] = ChannelRecord {
            run_ns: 2_650_000,
            wake_ns: 719_000,
            ran_by: 1,
            activity: 0xBEEF,
            prepare: 0b101,
        };
        r.nested_ns = 1_900_000;
        r.nested_channels_ns = 1_500_000;
        r.nested[3] = ChannelRecord {
            run_ns: 1_400_000,
            wake_ns: 33_000,
            ran_by: 2,
            activity: 0x0F0F,
            prepare: 0xFF,
        };
        r
    }

    #[test]
    fn a_record_comes_back_as_it_went_in() {
        let r = sample(7);
        assert_eq!(decode(&encode(&r)), r);
    }

    #[test]
    fn a_reader_gets_each_record_once_and_only_those_still_kept() {
        let ring = CallbackRing::new(48_000);
        let mut out = Vec::new();
        assert_eq!(ring.read_after(0, &mut out), 0);
        for n in 0..10 {
            ring.push(&sample(n));
        }
        let seen = ring.read_after(0, &mut out);
        assert_eq!((seen, out.len()), (10, 10));
        assert_eq!(out[3], sample(3));
        out.clear();
        ring.push(&sample(10));
        assert_eq!(ring.read_after(seen, &mut out), 11);
        assert_eq!(out, vec![sample(10)], "only the new one");
        // Past a full turn, the oldest are gone.
        for n in 11..(CAPACITY as u64 + 20) {
            ring.push(&sample(n));
        }
        out.clear();
        let end = ring.read_after(0, &mut out);
        assert_eq!(out.len(), CAPACITY);
        assert_eq!(out[0], sample(end - CAPACITY as u64));
    }

    #[test]
    fn a_reader_beside_the_writer_never_gets_a_torn_record() {
        let ring = Arc::new(CallbackRing::new(48_000));
        let writer = {
            let ring = Arc::clone(&ring);
            std::thread::spawn(move || {
                for n in 0..200_000u64 {
                    ring.push(&sample(n));
                }
            })
        };
        let mut out = Vec::new();
        let mut seen = 0u64;
        while !writer.is_finished() {
            seen = ring.read_after(seen.saturating_sub(64), &mut out);
        }
        writer.join().unwrap();
        assert_ne!(out.len(), 0, "the reader got records");
        for r in &out {
            let n = r.start_ns / 1_000_000;
            assert_eq!(*r, sample(n), "whole");
        }
    }

    #[test]
    fn the_load_is_against_the_blocks_own_time() {
        let r = CallbackRecord {
            took_ns: 4_266_666,
            frames: 256,
            ..CallbackRecord::default()
        };
        assert_eq!(r.budget_ns(48_000), 5_333_333);
        assert_eq!(r.load_permille(48_000), 799);
    }

    #[test]
    fn the_shared_clock_counts_from_its_start() {
        set_enabled(enabled());
        let before = Instant::now();
        let at = at_ns(before);
        assert!(now_ns() >= at);
        assert_eq!(at_ns_started(before), Some(at));
    }
}

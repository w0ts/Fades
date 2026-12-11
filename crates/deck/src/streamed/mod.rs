//! A deck that plays from a raw file on flash instead of memory, when the
//! device is short of it.
//!
//! The file (`RawFile`) holds every layer in the form it has in memory, so
//! the output is the same, bit for bit. The audio thread reads from a fixed
//! pool of slots, each holding one block of the layers it plays as `f32`
//! bits in atomics (the workspace denies `unsafe`; a relaxed atomic load is
//! a plain load): one atomic look-up a frame, no allocation, no lock, no
//! I/O. A reader thread (`reader`) fills the slots around the playhead, the
//! loop and the cues (`wanted`), as the deck tells it where it is (`Want`).
//!
//! A slot is reused only once no render is under way on its material: the
//! deck brackets every `process` and `handle` with `enter` and `leave`, and
//! the reader takes a block out of the map, then waits for the count of
//! renders under way to be zero before it writes over the slot. A render
//! that starts later finds the block gone (silence, counted as a miss).

mod hints;
pub mod layout;
pub mod raw;
mod read_hook;
mod reader;
pub mod wanted;

use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use layout::{BLOCK, Form, Layout};
pub use raw::RawFile;
pub use read_hook::set_read_hook;
pub use reader::watch;
pub use wanted::{Want, wanted_blocks};

use hints::Hints;
use raw::{f32_at, i16_at};

/// Slots of a deck's pool. `wanted_blocks` asks for at most 57 blocks at
/// speed 1 at 44.1 kHz with every cue set (three seconds ahead and one
/// behind: 25; three blocks for a jump on its way, the loop start, the cue
/// and each of 8 hot cues: 33, less what they share); 64 leaves a little
/// room for a faster tempo (beyond, the far stretch comes last). At 8,192
/// frames a block that is 4 MiB a layer: 16 MiB for four stems, against
/// 440 MiB for five minutes of them at 48 kHz.
pub const SLOTS: usize = 64;

/// No slot: the block is not in the pool.
const NONE: u32 = u32::MAX;

/// How long the reader waits for the renders under way on a material to
/// end before it gives up reusing a slot this time round.
const IDLE_WAIT: Duration = Duration::from_millis(50);

/// Renders that found a block missing, render chunks held for a block,
/// blocks read, the slowest read since the last look (ns), and the bytes
/// the pools hold.
static MISSES: AtomicU64 = AtomicU64::new(0);
static HOLDS: AtomicU64 = AtomicU64::new(0);
static READS: AtomicU64 = AtomicU64::new(0);
static WORST_READ_NS: AtomicU64 = AtomicU64::new(0);
static POOL_BYTES: AtomicU64 = AtomicU64::new(0);
static POOLS: AtomicU64 = AtomicU64::new(0);

/// What streaming did, for the log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// Decks (materials) streaming now, and the bytes their pools hold.
    pub pools: u64,
    pub pool_bytes: u64,
    /// Raw files there now and their bytes; bytes written since the start.
    pub files: u64,
    pub file_bytes: u64,
    pub written_bytes: u64,
    /// Blocks read since the start, and the slowest read since the last
    /// call (µs).
    pub reads: u64,
    pub worst_read_us: u64,
    /// Renders that found a block missing (they played silence there), and
    /// render chunks a deck held for a block to come, since the start.
    pub misses: u64,
    pub holds: u64,
}

/// The counters; the slowest read starts again from zero.
pub fn counters() -> Counters {
    let (files, file_bytes) = raw::files();
    Counters {
        pools: POOLS.load(Ordering::Relaxed),
        pool_bytes: POOL_BYTES.load(Ordering::Relaxed),
        files,
        file_bytes,
        written_bytes: raw::written_bytes(),
        reads: READS.load(Ordering::Relaxed),
        worst_read_us: WORST_READ_NS.swap(0, Ordering::Relaxed) / 1_000,
        misses: MISSES.load(Ordering::Relaxed),
        holds: HOLDS.load(Ordering::Relaxed),
    }
}

/// Renders that found a block missing, since the start (the audio timing
/// line tells how many each second).
pub fn misses() -> u64 {
    MISSES.load(Ordering::Relaxed)
}

pub struct Streamed {
    raw: Arc<RawFile>,
    played: Range<usize>,
    /// Samples a slot holds: every played layer's block, interleaved.
    stride: usize,
    samples: Box<[AtomicU32]>,
    /// Per block of the file: its slot, or `NONE`.
    map: Box<[AtomicU32]>,
    /// Renders under way on this material.
    active: AtomicU32,
    /// A read found its block missing during the render under way.
    missed: AtomicBool,
    hints: Hints,
    /// The reader's side (never locked by the audio thread).
    pool: Mutex<Pool>,
}

impl std::fmt::Debug for Streamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Streamed")
            .field("layout", self.raw.layout())
            .field("played", &self.played)
            .field("slots", &(self.samples.len() / self.stride.max(1)))
            .finish_non_exhaustive()
    }
}

struct Pool {
    /// The block each slot holds.
    held: Vec<Option<usize>>,
    buf: Vec<u8>,
}

impl Streamed {
    /// Plays layers `played` of `raw` from a pool of `slots` slots (fewer
    /// when the track has fewer blocks). A `Stems16` file plays all four
    /// stems. Allocates the pool: never on the audio thread. The reader
    /// fills it once it `watch`es it (or `step` does, in a test).
    pub fn new(raw: Arc<RawFile>, played: Range<usize>, slots: usize) -> Self {
        let layout = *raw.layout();
        let played = match layout.form {
            Form::F32 => played.start.min(layout.layers)..played.end.min(layout.layers),
            Form::Stems16 => 0..layout.layers,
        };
        let slots = slots.min(layout.blocks()).max(1);
        let stride = played.len() * 2 * BLOCK;
        let samples: Box<[AtomicU32]> = (0..slots * stride).map(|_| AtomicU32::new(0)).collect();
        POOLS.fetch_add(1, Ordering::Relaxed);
        POOL_BYTES.fetch_add(4 * samples.len() as u64, Ordering::Relaxed);
        Self {
            map: (0..layout.blocks()).map(|_| AtomicU32::new(NONE)).collect(),
            samples,
            stride,
            played,
            raw,
            active: AtomicU32::new(0),
            missed: AtomicBool::new(false),
            hints: Hints::default(),
            pool: Mutex::new(Pool {
                held: vec![None; slots],
                buf: Vec::new(),
            }),
        }
    }

    pub fn raw(&self) -> &Arc<RawFile> {
        &self.raw
    }

    pub fn sample_rate(&self) -> u32 {
        self.raw.layout().rate
    }

    pub fn frames(&self) -> usize {
        self.raw.layout().frames
    }

    /// The layers the deck plays.
    pub fn layers(&self) -> usize {
        self.played.len()
    }

    /// The bytes the pool holds.
    pub fn pool_bytes(&self) -> usize {
        4 * self.samples.len()
    }

    /// Frame `index` of played layer `layer`: silent outside the track and
    /// where its block is not in the pool (a miss). The audio thread's read.
    #[inline]
    pub fn frame(&self, layer: usize, index: isize) -> [f32; 2] {
        let Ok(i) = usize::try_from(index) else {
            return [0.0; 2];
        };
        if i >= self.frames() {
            return [0.0; 2];
        }
        let b = i / BLOCK;
        let slot = self.map.get(b).map_or(NONE, |m| m.load(Ordering::SeqCst));
        if slot == NONE {
            self.missed.store(true, Ordering::Relaxed);
            return [0.0; 2];
        }
        let at = slot as usize * self.stride + layer * 2 * BLOCK + 2 * (i - b * BLOCK);
        self.samples.get(at..at + 2).map_or([0.0; 2], |s| {
            [
                f32::from_bits(s[0].load(Ordering::Relaxed)),
                f32::from_bits(s[1].load(Ordering::Relaxed)),
            ]
        })
    }

    pub fn is_resident(&self, b: usize) -> bool {
        self.map
            .get(b)
            .is_some_and(|m| m.load(Ordering::SeqCst) != NONE)
    }

    /// Whether every frame from `from` to `to` is in the pool (fractional
    /// frames; outside the track counts as there: it is silent).
    pub fn resident_between(&self, from: f64, to: f64) -> bool {
        let last = self.map.len();
        let block = |f: f64| ((f.max(0.0) as usize) / BLOCK).min(last);
        (block(from.min(to))..=block(from.max(to)))
            .take_while(|&b| b < last)
            .all(|b| self.is_resident(b))
    }

    /// A render starts reading this material (the audio thread).
    #[inline]
    pub fn enter(&self) {
        self.active.fetch_add(1, Ordering::SeqCst);
    }

    /// The render ends; `want` says where the deck is now.
    #[inline]
    pub fn leave(&self, want: Option<&Want>) {
        if let Some(want) = want {
            self.hints.store(want);
        }
        if self.missed.swap(false, Ordering::Relaxed) {
            MISSES.fetch_add(1, Ordering::Relaxed);
        }
        self.active.fetch_sub(1, Ordering::SeqCst);
    }

    /// Tells the reader where a deck is before the deck plays this
    /// material (stems moved to flash while the deck plays them in
    /// memory): their place is read in before the deck switches over.
    pub fn hint(&self, want: &Want) {
        self.hints.store(want);
    }

    /// The deck holds still for a block to come.
    #[inline]
    pub fn note_hold(&self) {
        HOLDS.fetch_add(1, Ordering::Relaxed);
    }

    /// Where the deck said it is last.
    pub fn want(&self) -> Want {
        self.hints.load()
    }

    /// One round of the reader: reads the wanted blocks that are written
    /// and not in the pool, most needed first, into free slots or slots
    /// holding blocks no longer wanted. Returns how many it read.
    pub fn step(&self) -> usize {
        let Ok(mut pool) = self.pool.lock() else {
            return 0;
        };
        let layout = *self.raw.layout();
        let wanted = wanted_blocks(&self.want(), layout.rate, layout.frames, pool.held.len());
        let mut read = 0;
        for &b in &wanted {
            if self.is_resident(b) || !self.raw.is_written(b) {
                continue;
            }
            let Some(slot) = self.free_slot(&mut pool, &wanted) else {
                break;
            };
            if let Err(e) = self.fill(&mut pool, slot, b) {
                log::warn!(
                    "streaming: cannot read block {b} of {}: {e}",
                    self.raw.path().display()
                );
                break;
            }
            read += 1;
        }
        read
    }

    /// A slot to fill: a free one, else one holding a block not wanted,
    /// taken out of the map once no render is under way.
    fn free_slot(&self, pool: &mut Pool, wanted: &[usize]) -> Option<usize> {
        if let Some(s) = pool.held.iter().position(Option::is_none) {
            return Some(s);
        }
        let victim = pool
            .held
            .iter()
            .position(|h| h.is_some_and(|b| !wanted.contains(&b)))?;
        let old = pool.held[victim].take()?;
        self.map[old].store(NONE, Ordering::SeqCst);
        if self.wait_idle() {
            return Some(victim);
        }
        // Untouched: it can go back.
        self.map[old].store(victim as u32, Ordering::SeqCst);
        pool.held[victim] = Some(old);
        None
    }

    /// Waits until no render is under way here (every render that could
    /// still hold a slot taken out of the map has ended).
    fn wait_idle(&self) -> bool {
        let start = Instant::now();
        while self.active.load(Ordering::SeqCst) != 0 {
            if start.elapsed() > IDLE_WAIT {
                return false;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        true
    }

    /// Reads block `b` into `slot` and maps it.
    fn fill(&self, pool: &mut Pool, slot: usize, b: usize) -> io::Result<()> {
        let layout = *self.raw.layout();
        let n = layout.block_frames(b).len();
        let started = Instant::now();
        let reading = read_hook::Reading::begin();
        self.raw
            .read(b, layout.layer_bytes(n, self.played.clone()), &mut pool.buf)?;
        drop(reading);
        let took = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        READS.fetch_add(1, Ordering::Relaxed);
        WORST_READ_NS.fetch_max(took, Ordering::Relaxed);
        let base = slot * self.stride;
        let buf = &pool.buf;
        for l in 0..self.layers() {
            let to = &self.samples[base + l * 2 * BLOCK..][..2 * n];
            match layout.form {
                Form::F32 => {
                    for (i, s) in to.iter().enumerate() {
                        s.store(
                            f32_at(buf, 4 * (l * 2 * n + i)).to_bits(),
                            Ordering::Relaxed,
                        );
                    }
                }
                Form::Stems16 => {
                    let gain = f32_at(buf, 4 * l);
                    let base = 4 * layout.layers;
                    for (i, s) in to.iter().enumerate() {
                        let q = i16_at(buf, base + 2 * (l * 2 * n + i));
                        s.store((f32::from(q) * gain).to_bits(), Ordering::Relaxed);
                    }
                }
            }
        }
        self.map[b].store(slot as u32, Ordering::SeqCst);
        pool.held[slot] = Some(b);
        Ok(())
    }
}

impl Drop for Streamed {
    fn drop(&mut self) {
        POOLS.fetch_sub(1, Ordering::Relaxed);
        POOL_BYTES.fetch_sub(4 * self.samples.len() as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;

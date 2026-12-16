//! What the DVS log notices on a timecode deck, one block at a time: a
//! pure function of what the block showed, run on the audio thread only
//! while the log is on (`log`). No allocation: it fills a fixed list.

use super::policy::{Correction, Drive, Motion};

/// A playhead move this far (seconds of track) beyond the move the block
/// asked for, plus that move itself, is a jump.
pub const JUMP_S: f64 = 0.15;
/// A jump this soon after the User's jump in the app or the record's own
/// seek (a needle drop) is that one landing after its fade.
pub const ASKED_S: f64 = 0.35;
/// Two locked reads in a row this far apart (seconds of record), beyond
/// the record's motion between them, disagree.
pub const CODE_JUMP_S: f64 = 0.05;
/// Bits arriving within this long: the record's signal is there.
pub const BITS_S: f64 = 0.05;
/// The signal is weak under this level (line input; a phono input's
/// decoder threshold is 32 times lower, so is this)...
pub const WEAK_LEVEL: f64 = 0.02;
/// ...for at least this long; it is fine again above this share of it.
pub const WEAK_S: f64 = 0.25;
pub const WEAK_BACK: f64 = 1.5;
/// A raw input sample at or above this is clipped.
pub const CLIP_PEAK: f32 = 0.999;
/// One entry of a kind per deck at most this often; every one is counted.
pub const MIN_GAP_S: f64 = 0.5;
/// A summary of each deck this often.
pub const SUMMARY_S: f64 = 1.0;

/// What the log notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The playhead jumped forward, not asked for.
    Skip,
    /// The playhead jumped back, not asked for.
    JumpBack,
    /// The record asked for a seek: a needle drop (absolute mode).
    NeedleDrop,
    /// The position code went, with no bits arriving (the needle lifted
    /// or the signal gone).
    LockLost,
    /// The position code went while bits still arrive: the decoder lost
    /// the code and reads it again.
    Resync,
    /// The position code reads again.
    LockBack,
    /// Two locked reads in a row disagree with the record's motion.
    CodeJump,
    /// The signal is too weak.
    Weak,
    /// The input clips.
    Clipped,
    /// The once-a-second summary.
    Summary,
}

impl Kind {
    /// Every kind that is counted (all but the summary), in `Counts` order.
    pub const COUNTED: [Kind; 9] = [
        Kind::Skip,
        Kind::JumpBack,
        Kind::NeedleDrop,
        Kind::LockLost,
        Kind::Resync,
        Kind::LockBack,
        Kind::CodeJump,
        Kind::Weak,
        Kind::Clipped,
    ];

    fn index(self) -> usize {
        Kind::COUNTED
            .iter()
            .position(|k| *k == self)
            .unwrap_or(Kind::COUNTED.len())
    }

    /// A problem worth an audio clip: the jumps, the code going wrong
    /// and the level (a lifted needle and the lock coming back are not).
    pub fn wants_clip(self) -> bool {
        !matches!(self, Kind::LockLost | Kind::LockBack | Kind::Summary)
    }
}

/// How many of each kind, in `Kind::COUNTED` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts(pub [u32; 9]);

impl Counts {
    pub fn add(&mut self, kind: Kind) {
        if let Some(n) = self.0.get_mut(kind.index()) {
            *n = n.saturating_add(1);
        }
    }

    pub fn get(&self, kind: Kind) -> u32 {
        self.0.get(kind.index()).copied().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|n| *n == 0)
    }
}

/// The numbers an entry is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Detail {
    /// A position (seconds of track, or of record for `CodeJump`) where
    /// it should have been and where it is.
    Moved { from: f64, to: f64 },
    /// The lock: the last read before it went, the read now, and how
    /// long it was off.
    Lock {
        last: Option<f64>,
        now: Option<f64>,
        off_s: f64,
    },
    /// The signal's level and the block's raw peak.
    Level { level: f64, peak: f32 },
    /// The summary: the second's counts and the highest raw peak.
    Summary { counts: Counts, peak: f32 },
}

/// What one block showed of a deck.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent facts of one block
pub struct Block {
    pub dt: f64,
    /// The playhead at the block's start, before the record moved it.
    pub position_s: Option<f64>,
    pub track: u64,
    /// A loop is on: its wraps are the deck's own jumps.
    pub looping: bool,
    /// The User made the deck jump in the app since the last block.
    pub user_jump: bool,
    /// The deck's own rate (tempo while playing, 0 paused).
    pub deck_rate: f64,
    /// The decoder's locked read (seconds of record), if any.
    pub record_s: Option<f64>,
    pub pitch: f64,
    pub since_last_bit: f64,
    pub level: f64,
    /// The highest raw input sample of the block.
    pub peak: f32,
    /// The input is at phono level.
    pub phono: bool,
    /// What the record did to the deck this block.
    pub drive: Drive,
}

/// What a block found: at most one of each kind.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Found {
    items: [Option<(Kind, Detail)>; 10],
    len: usize,
}

impl Found {
    fn push(&mut self, kind: Kind, detail: Detail) {
        if let Some(slot) = self.items.get_mut(self.len) {
            *slot = Some((kind, detail));
            self.len += 1;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (Kind, Detail)> + '_ {
        self.items[..self.len].iter().flatten().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// A deck's watch between blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Watch {
    /// Seconds watched.
    time_s: f64,
    position: Option<f64>,
    track: Option<u64>,
    /// The playhead move the last block asked for.
    expect_s: f64,
    /// Since the last jump asked for (the User's or the record's seek).
    asked_s: f64,
    record: Option<f64>,
    pitch: f64,
    locked: bool,
    /// The last read before the lock went, and when it went.
    last_read: Option<f64>,
    lost_at: f64,
    weak_s: f64,
    weak: bool,
    /// When each kind was last given out.
    given: [f64; 9],
    counts: Counts,
    summary_s: f64,
    /// Bits arrived in this second.
    heard: bool,
    peak: f32,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            time_s: 0.0,
            position: None,
            track: None,
            expect_s: 0.0,
            asked_s: f64::INFINITY,
            record: None,
            pitch: 0.0,
            locked: false,
            last_read: None,
            lost_at: 0.0,
            weak_s: 0.0,
            weak: false,
            given: [f64::NEG_INFINITY; 9],
            counts: Counts::default(),
            summary_s: 0.0,
            heard: false,
            peak: 0.0,
        }
    }
}

/// The playhead move a block asks for, in track seconds.
fn expected_move(b: &Block) -> f64 {
    match b.drive.motion {
        Motion::Roll { speed } => speed * b.dt,
        Motion::Handle { delta_s } => delta_s,
        Motion::Synced { .. } | Motion::Free => b.deck_rate * b.dt,
    }
}

/// Whether the playhead's move `moved` is a jump against `expect`.
pub fn jumped(moved: f64, expect: f64) -> bool {
    (moved - expect).abs() > JUMP_S + expect.abs()
}

/// Whether a locked read `now` disagrees with the one before (`before`,
/// `dt` earlier, the record turning at `pitch_before` then and `pitch`
/// now).
pub fn code_disagrees(before: f64, now: f64, pitch_before: f64, pitch: f64, dt: f64) -> bool {
    let expect = before + f64::midpoint(pitch_before, pitch) * dt;
    (now - expect).abs() > CODE_JUMP_S
}

/// The weak level for an input at phono level or not.
pub fn weak_level(phono: bool) -> f64 {
    if phono { WEAK_LEVEL / 32.0 } else { WEAK_LEVEL }
}

impl Watch {
    /// One block: what it found, each kind given out at most once per
    /// `MIN_GAP_S` (all counted), and the summary once per `SUMMARY_S`
    /// (skipped for a quiet second: no bits and nothing counted).
    pub fn step(&mut self, b: &Block) -> Found {
        let mut raw = Found::default();
        self.time_s += b.dt;
        self.watch_playhead(b, &mut raw);
        self.watch_code(b, &mut raw);
        self.watch_level(b, &mut raw);
        let mut found = Found::default();
        for (kind, detail) in raw.iter() {
            self.counts.add(kind);
            let i = kind.index();
            if self.time_s - self.given[i] >= MIN_GAP_S {
                self.given[i] = self.time_s;
                found.push(kind, detail);
            }
        }
        self.heard |= b.since_last_bit < BITS_S;
        self.peak = self.peak.max(b.peak);
        self.summary_s += b.dt;
        if self.summary_s >= SUMMARY_S {
            if self.heard || !self.counts.is_empty() {
                found.push(
                    Kind::Summary,
                    Detail::Summary {
                        counts: self.counts,
                        peak: self.peak,
                    },
                );
            }
            self.summary_s -= SUMMARY_S;
            self.counts = Counts::default();
            self.heard = false;
            self.peak = 0.0;
        }
        found
    }

    fn watch_playhead(&mut self, b: &Block, found: &mut Found) {
        let same_track = self.track == Some(b.track);
        self.asked_s += b.dt;
        if let (Some(before), Some(now), true) = (self.position, b.position_s, same_track) {
            let moved = now - before;
            if !b.looping && self.asked_s > ASKED_S && !b.user_jump && jumped(moved, self.expect_s)
            {
                let kind = if moved < self.expect_s {
                    Kind::JumpBack
                } else {
                    Kind::Skip
                };
                let from = before + self.expect_s;
                found.push(kind, Detail::Moved { from, to: now });
            }
        }
        if b.user_jump {
            self.asked_s = 0.0;
        }
        if let Correction::Seek(to) = b.drive.correction {
            self.asked_s = 0.0;
            if let Some(from) = b.position_s {
                found.push(Kind::NeedleDrop, Detail::Moved { from, to });
            }
        }
        self.position = b.position_s;
        self.track = Some(b.track);
        self.expect_s = expected_move(b);
    }

    fn watch_code(&mut self, b: &Block, found: &mut Found) {
        match (self.locked, b.record_s) {
            (true, None) => {
                self.locked = false;
                self.last_read = self.record;
                self.lost_at = self.time_s;
                let kind = if b.since_last_bit < BITS_S {
                    Kind::Resync
                } else {
                    Kind::LockLost
                };
                let detail = Detail::Lock {
                    last: self.record,
                    now: None,
                    off_s: 0.0,
                };
                found.push(kind, detail);
            }
            (false, Some(now)) => {
                self.locked = true;
                let detail = Detail::Lock {
                    last: self.last_read,
                    now: Some(now),
                    off_s: self.time_s - self.lost_at,
                };
                found.push(Kind::LockBack, detail);
            }
            (true, Some(now)) => {
                if let Some(before) = self.record
                    && code_disagrees(before, now, self.pitch, b.pitch, b.dt)
                {
                    let from = before + f64::midpoint(self.pitch, b.pitch) * b.dt;
                    found.push(Kind::CodeJump, Detail::Moved { from, to: now });
                }
            }
            (false, None) => {}
        }
        self.record = b.record_s;
        self.pitch = b.pitch;
    }

    fn watch_level(&mut self, b: &Block, found: &mut Found) {
        let weak = weak_level(b.phono);
        let bits = b.since_last_bit < BITS_S;
        if bits && b.level < weak {
            self.weak_s += b.dt;
            if self.weak_s >= WEAK_S && !self.weak {
                self.weak = true;
                found.push(
                    Kind::Weak,
                    Detail::Level {
                        level: b.level,
                        peak: b.peak,
                    },
                );
            }
        } else {
            self.weak_s = 0.0;
            if !bits || b.level > weak * WEAK_BACK {
                self.weak = false;
            }
        }
        if b.peak >= CLIP_PEAK {
            found.push(
                Kind::Clipped,
                Detail::Level {
                    level: b.level,
                    peak: b.peak,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests;

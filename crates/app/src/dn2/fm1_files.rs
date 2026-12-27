//! An FM-1's open project as a file, read and written over its MIDI port:
//! reading it is a snapshot (unsaved edits included), writing it a recall.
//! One question at a time, each asked again when no answer comes. Before a
//! recall the open project is read too and handed over to be kept: nothing
//! is written until it is (`Transfer::kept`).

use std::time::{Duration, Instant};

/// The frame's first bytes, before packing.
const MARK: [u8; 2] = [0x00, 0x59];
const FILES: u8 = 0x61;
const NAME: &str = "OPENPRJ";

const LIST: u8 = 0;
const READ: u8 = 1;
const SUM: u8 = 2;
const BEGIN: u8 = 3;
const DATA: u8 = 4;
const COMMIT: u8 = 5;

const OK: u8 = 0;
const BUSY: u8 = 1;
const OUT_OF_RANGE: u8 = 4;
const REFUSED: u8 = 6;
const OUT_OF_ORDER: u8 = 7;

const READ_CHUNK: u16 = 256;
const WRITE_CHUNK: usize = 512;
/// The largest project taken in.
const MOST: usize = 256 * 1024;

const ANSWER_WAIT: Duration = Duration::from_secs(1);
const TRIES: u32 = 3;
/// Making a recall the open project takes the box longer; it is not asked
/// twice.
const COMMIT_WAIT: Duration = Duration::from_secs(8);
/// A box that is busy is asked again this often, for this long.
const BUSY_AGAIN: Duration = Duration::from_millis(100);
const BUSY_FOR: Duration = Duration::from_secs(15);
/// How often a project that changed while it was read is read again, and a
/// recall that lost its place begun again.
const ROUNDS: u32 = 4;

/// CRC-32 as zlib has it.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, b| {
        (0..8).fold(crc ^ u32::from(*b), |c, _| {
            c >> 1 ^ if c & 1 == 1 { 0xEDB8_8320 } else { 0 }
        })
    })
}

/// Bytes `from` bits wide regrouped `to` bits wide, low bits first. What is
/// left at the end goes out when `rest` is set.
fn regroup(data: &[u8], from: u32, to: u32, rest: bool) -> Vec<u8> {
    let (mut held, mut bits) = (0u32, 0);
    let mut out = Vec::with_capacity(data.len() * 8 / 7 + 1);
    for b in data {
        held |= u32::from(*b) << bits;
        bits += from;
        while bits >= to {
            out.push((held & ((1 << to) - 1)) as u8);
            held >>= to;
            bits -= to;
        }
    }
    if rest && bits > 0 {
        out.push(held as u8);
    }
    out
}

fn check(body: &[u8]) -> u8 {
    !body.iter().fold(0u8, |a, b| a.wrapping_add(*b))
}

fn frame(cmd: u8, body: &[u8]) -> Vec<u8> {
    let len = (body.len() as u32).to_le_bytes();
    let plain = [&MARK[..], &[cmd], &len[..3], body, &[check(body)]].concat();
    [&[0xF0], &regroup(&plain, 8, 7, true)[..], &[0xF7]].concat()
}

/// The command and body of a message in this framing.
fn unframe(message: &[u8]) -> Option<(u8, Vec<u8>)> {
    let packed = message.strip_prefix(&[0xF0])?.strip_suffix(&[0xF7])?;
    let plain = regroup(packed, 7, 8, false);
    let rest = plain.strip_prefix(&MARK)?;
    let (cmd, rest) = rest.split_first()?;
    let (len, rest) = rest.split_at_checked(3)?;
    let len = usize::from(len[0]) | usize::from(len[1]) << 8 | usize::from(len[2]) << 16;
    let body = rest.get(..len)?;
    (*rest.get(len)? == check(body)).then(|| (*cmd, body.to_vec()))
}

fn u32_at(body: &[u8], at: usize) -> Option<u32> {
    let bytes = body.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn u16_at(body: &[u8], at: usize) -> Option<u16> {
    let bytes = body.get(at..at + 2)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

/// Why it did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The box does not answer.
    Silent,
    /// The box's firmware has no such file.
    Missing,
    /// It cannot give or take a project now.
    NotNow,
    /// The project kept changing while it was read.
    Changing,
    /// No room for it, or not a project it takes.
    Refused,
    /// It never said whether the recall is open now.
    Unconfirmed,
    Broken,
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The open project.
    Read(Vec<u8>),
    /// The recall is the open project.
    Written,
    Failed {
        why: Why,
        /// The project that was open may not be on the box any more.
        lost: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Find(u16),
    Sum,
    Read,
    /// The open project is to be kept before anything is written.
    Keep,
    Begin,
    Data,
    Commit,
    /// After a recall that broke off: is the project from before still there?
    Look,
    Done,
}

/// One snapshot or recall.
#[derive(Debug)]
pub struct Transfer {
    step: Step,
    index: u16,
    /// What is sent, for a recall.
    recall: Option<Vec<u8>>,
    /// The open project: its size and sum as the box says, and its bytes so
    /// far.
    size: usize,
    sum: u32,
    open: Vec<u8>,
    /// How much of the recall the box has.
    written: usize,
    /// The box went on with a write from before.
    resumed: bool,
    /// Why the recall broke off, while the box is asked what is open.
    broke: Option<Why>,
    sent: Option<Instant>,
    /// Nothing is asked before.
    not_before: Option<Instant>,
    busy_since: Option<Instant>,
    tries: u32,
    rounds: u32,
    end: Option<End>,
}

impl Transfer {
    fn new(recall: Option<Vec<u8>>) -> Self {
        Self {
            step: Step::Find(0),
            index: 0,
            recall,
            size: 0,
            sum: 0,
            open: Vec::new(),
            written: 0,
            resumed: false,
            broke: None,
            sent: None,
            not_before: None,
            busy_since: None,
            tries: 0,
            rounds: 0,
            end: None,
        }
    }

    pub fn snapshot() -> Self {
        Self::new(None)
    }

    pub fn recall(data: Vec<u8>) -> Self {
        Self::new(Some(data))
    }

    /// It replaces the box's project: the box stands meanwhile.
    pub fn is_recall(&self) -> bool {
        self.recall.is_some()
    }

    /// An answer is due: nothing else may be asked.
    pub fn is_waiting(&self) -> bool {
        self.sent.is_some()
    }

    /// The project a recall is about to replace, once: keep it, then say so
    /// (`kept`).
    pub fn take_open(&mut self) -> Option<Vec<u8>> {
        (self.step == Step::Keep && !self.open.is_empty()).then(|| std::mem::take(&mut self.open))
    }

    /// The open project is safe: the recall may be written.
    pub fn kept(&mut self) {
        if self.step == Step::Keep {
            self.go(Step::Begin);
        }
    }

    pub fn take_end(&mut self) -> Option<End> {
        self.end.take()
    }

    /// How far it is (0..1), once known. A recall reads as much as it
    /// writes.
    pub fn fraction(&self) -> Option<f32> {
        let of = |n: usize, all: usize| n as f32 / all.max(1) as f32;
        let read = of(self.open.len(), self.size);
        match (self.step, &self.recall) {
            (Step::Read, None) => Some(read),
            (Step::Read, Some(_)) => Some(read / 2.0),
            (Step::Begin | Step::Data | Step::Commit, Some(r)) => {
                Some(0.5 + of(self.written, r.len()) / 2.0)
            }
            _ => None,
        }
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.sent = None;
        self.tries = 0;
        self.busy_since = None;
        self.not_before = None;
    }

    fn finish(&mut self, end: End) {
        self.go(Step::Done);
        self.end = Some(end);
    }

    /// Another round of `step`, unless there were too many.
    fn again(&mut self, step: Step, why: Why) {
        self.rounds += 1;
        if self.rounds >= ROUNDS {
            self.fail(why);
        } else {
            self.go(step);
        }
    }

    fn fail(&mut self, why: Why) {
        let begun = matches!(self.step, Step::Data | Step::Commit | Step::Begin);
        match (self.broke, begun) {
            // The first time a recall breaks off: what is open now?
            (None, true) => {
                self.broke = Some(why);
                self.go(Step::Look);
            }
            (Some(first), _) => self.finish(End::Failed {
                why: first,
                lost: true,
            }),
            (None, false) => self.finish(End::Failed { why, lost: false }),
        }
    }

    /// The box cannot now: the same again a little later.
    fn later(&mut self, now: Instant) {
        let since = *self.busy_since.get_or_insert(now);
        if now.saturating_duration_since(since) > BUSY_FOR {
            self.fail(Why::NotNow);
            return;
        }
        (self.sent, self.tries) = (None, 0);
        self.not_before = Some(now + BUSY_AGAIN);
    }

    fn request(&self) -> Option<Vec<u8>> {
        let ask = |op: u8, index: u16, rest: &[&[u8]]| {
            let head = [&[op][..], &index.to_le_bytes()].concat();
            frame(FILES, &[&head[..], &rest.concat()].concat())
        };
        let recall = self.recall.as_deref().unwrap_or_default();
        Some(match self.step {
            Step::Find(i) => ask(LIST, i, &[]),
            Step::Sum | Step::Look => ask(SUM, self.index, &[]),
            Step::Read => {
                let at = (self.open.len() as u32).to_le_bytes();
                ask(READ, self.index, &[&at, &READ_CHUNK.to_le_bytes()])
            }
            Step::Begin => {
                let size = (recall.len() as u32).to_le_bytes();
                ask(BEGIN, self.index, &[&size, &crc32(recall).to_le_bytes()])
            }
            Step::Data => {
                let at = (self.written as u32).to_le_bytes();
                ask(DATA, self.index, &[&at, self.chunk()])
            }
            Step::Commit => ask(COMMIT, self.index, &[]),
            Step::Keep | Step::Done => return None,
        })
    }

    fn chunk(&self) -> &[u8] {
        let rest = self
            .recall
            .as_deref()
            .and_then(|r| r.get(self.written..))
            .unwrap_or_default();
        &rest[..rest.len().min(WRITE_CHUNK)]
    }

    /// Call often: the next message for the box, if one is due.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.not_before.is_some_and(|t| now < t) {
            return None;
        }
        if let Some(sent) = self.sent {
            let (wait, tries) = if self.step == Step::Commit {
                (COMMIT_WAIT, 1)
            } else {
                (ANSWER_WAIT, TRIES)
            };
            if now.saturating_duration_since(sent) < wait {
                return None;
            }
            if self.tries >= tries {
                self.fail(if self.step == Step::Commit {
                    Why::Unconfirmed
                } else {
                    Why::Silent
                });
            }
        }
        let message = self.request()?;
        self.sent = Some(now);
        self.tries += 1;
        Some(message)
    }

    /// A message from the box; anything but the answer waited for is
    /// passed over.
    pub fn on_message(&mut self, message: &[u8], now: Instant) {
        if self.sent.is_none() {
            return;
        }
        let Some((FILES, body)) = unframe(message) else {
            return;
        };
        let (Some([op, status]), Some(index)) = (body.first_chunk::<2>(), u16_at(&body, 2)) else {
            return;
        };
        let rest = &body[4..];
        let (awaited, of) = match self.step {
            Step::Find(i) => (LIST, i),
            Step::Sum | Step::Look => (SUM, self.index),
            Step::Read => (READ, self.index),
            Step::Begin => (BEGIN, self.index),
            Step::Data => (DATA, self.index),
            Step::Commit => (COMMIT, self.index),
            Step::Keep | Step::Done => return,
        };
        if (*op, index) != (awaited, of) {
            return;
        }
        match (self.step, *status) {
            (Step::Find(i), status) => self.on_listed(i, status, rest),
            (_, BUSY) => self.later(now),
            (Step::Begin | Step::Data | Step::Commit, OUT_OF_ORDER) => {
                self.again(Step::Begin, Why::Broken);
            }
            // It had given up the write it went on with: from the start.
            (Step::Data | Step::Commit, REFUSED) if self.resumed => {
                self.again(Step::Begin, Why::Refused);
            }
            // The project is shorter than it was, or not to be had now.
            (Step::Read, OUT_OF_RANGE) => self.again(Step::Sum, Why::Changing),
            (_, REFUSED) => self.fail(Why::Refused),
            (Step::Sum | Step::Look, OK) => self.on_sum(rest, now),
            (Step::Read, OK) => self.on_read(rest),
            (Step::Begin | Step::Data, OK) => self.on_written(rest),
            (Step::Commit, OK) => self.finish(End::Written),
            _ => self.fail(Why::Broken),
        }
    }

    fn on_listed(&mut self, i: u16, status: u8, rest: &[u8]) {
        let count = u16_at(rest, 0).unwrap_or(0);
        // count, kind, flags, size, room, then the name
        let name = rest.get(12..).and_then(|n| n.split(|b| *b == 0).next());
        if status == OK && name == Some(NAME.as_bytes()) {
            self.index = i;
            self.go(Step::Sum);
        } else if status == OK && i + 1 < count {
            self.go(Step::Find(i + 1));
        } else {
            self.fail(Why::Missing);
        }
    }

    fn on_sum(&mut self, rest: &[u8], now: Instant) {
        let (Some(size), Some(sum)) = (u32_at(rest, 0), u32_at(rest, 4)) else {
            self.fail(Why::Broken);
            return;
        };
        let size = size as usize;
        if size == 0 {
            self.later(now);
        } else if self.step == Step::Look {
            self.on_looked(size, sum);
        } else if size > MOST {
            self.fail(Why::Broken);
        } else {
            (self.size, self.sum) = (size, sum);
            self.open.clear();
            self.go(Step::Read);
        }
    }

    /// What is open after a recall that broke off.
    fn on_looked(&mut self, size: usize, sum: u32) {
        let recall = self.recall.as_deref().unwrap_or_default();
        let end = if (size, sum) == (recall.len(), crc32(recall)) {
            End::Written
        } else {
            End::Failed {
                why: self.broke.unwrap_or(Why::Broken),
                lost: (size, sum) != (self.size, self.sum),
            }
        };
        self.finish(end);
    }

    fn on_read(&mut self, rest: &[u8]) {
        let (Some(at), Some(bytes)) = (u32_at(rest, 0), rest.get(4..)) else {
            self.fail(Why::Broken);
            return;
        };
        if at as usize != self.open.len() {
            return;
        }
        if bytes.is_empty() || self.open.len() + bytes.len() > self.size {
            self.again(Step::Sum, Why::Changing);
            return;
        }
        self.open.extend_from_slice(bytes);
        if self.open.len() < self.size {
            self.go(Step::Read);
        } else if crc32(&self.open) != self.sum {
            self.again(Step::Sum, Why::Changing);
        } else if self.recall.is_some() {
            self.rounds = 0;
            self.go(Step::Keep);
        } else {
            let read = std::mem::take(&mut self.open);
            self.finish(End::Read(read));
        }
    }

    /// Where the box wants the next bytes from.
    fn on_written(&mut self, rest: &[u8]) {
        let all = self.recall.as_ref().map_or(0, Vec::len);
        let next = u32_at(rest, 0).map_or(usize::MAX, |n| n as usize);
        if next > all {
            self.fail(Why::Broken);
            return;
        }
        // The answer to the bytes before, a second time.
        if self.step == Step::Data && next <= self.written {
            return;
        }
        if self.step == Step::Begin {
            self.resumed = next > 0;
        }
        self.written = next;
        self.go(if next == all {
            Step::Commit
        } else {
            Step::Data
        });
    }
}

#[cfg(test)]
#[path = "fm1_files_tests.rs"]
mod tests;

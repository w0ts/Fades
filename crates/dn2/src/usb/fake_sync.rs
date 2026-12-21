// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A Digitone II that follows the sync messages, for tests: its steps
//! written down a second time and apart from `follow.rs`. Its sequencer
//! clicks on every quarter note. What it cannot show: the time from the
//! step to the sound, and anything read wrongly in both places.

use super::blocks::{FRAMES_PER_BLOCK, IN_CHANNELS, PRIVATE_LEN};
use std::collections::VecDeque;

const PERIOD: i64 = 32;
const QUARTER: i64 = 21_600_000;
pub const CLICK: f32 = 0.5;

#[derive(Debug, Clone, Copy)]
struct Slot {
    set: i64,
    value: i64,
    due: i64,
    first: bool,
}

#[derive(Debug)]
pub struct FakeSync {
    /// Blocks on their way into the DN2: the header's second byte and the private bytes.
    queue: VecDeque<(u8, [u8; PRIVATE_LEN])>,
    block: Option<(u8, [u8; PRIVATE_LEN])>,
    block_at: usize,
    words: Option<Vec<u8>>,
    began: i64,
    /// Frame counter, a multiple of 32.
    now: i64,
    tempo: i64,
    pub state: u8,
    alive: u32,
    slots: [Slot; 2],
    since: i64,
    behind: i64,
    phase: i64,
    /// The phase of the pattern's first step.
    origin: Option<i64>,
    pulse_at: Option<i64>,
    clicks: VecDeque<i64>,
    /// Audio waiting to go out, `late` frames behind.
    pub messages: u64,
    /// Broken ones, and any outside the limits `follow.rs` keeps.
    pub bad: u64,
    pub starts: u64,
    /// At every restart of a running pattern: how many frames after it the old clock's tick (1/96 quarter) would come.
    pub old_clock: Vec<i64>,
    /// When each start's first step (the pattern's top) is heard: frames of its own counter.
    pub tops: Vec<i64>,
    count: Option<u16>,
    moment: Option<i64>,
}

impl FakeSync {
    /// `queued` blocks of silence are already on their way in (the DN2's own buffer).
    pub fn new(queued: usize) -> FakeSync {
        let none = Slot {
            set: 0,
            value: 0,
            due: 0,
            first: false,
        };
        FakeSync {
            queue: std::iter::repeat_n((0xff, [0; PRIVATE_LEN]), queued).collect(),
            block: None,
            block_at: 0,
            words: None,
            began: 0,
            now: 0,
            tempo: 14_400,
            state: 0,
            alive: 0,
            slots: [none; 2],
            since: 0,
            behind: 0,
            phase: 0,
            origin: None,
            pulse_at: None,
            clicks: VecDeque::new(),
            messages: 0,
            bad: 0,
            starts: 0,
            old_clock: vec![],
            tops: vec![],
            count: None,
            moment: None,
        }
    }

    pub fn feed(&mut self, mark: u8, private: [u8; PRIVATE_LEN]) {
        self.queue.push_back((mark, private));
    }

    /// The next 32 frames of the DN2's USB audio.
    pub fn period(&mut self, out: &mut Vec<f32>) {
        // the blocks of this period: a message ends in at most one place
        let mut done = None;
        let mut k = 0;
        while k < PERIOD as usize {
            if self.block.is_none() {
                self.block = self.queue.pop_front();
                self.block_at = 0;
            }
            let Some((mark, private)) = self.block else {
                break;
            };
            let n = (FRAMES_PER_BLOCK - self.block_at).min(PERIOD as usize - k);
            let mut from = self.block_at;
            if self.words.is_none() && mark < 0x80 {
                let at = (mark >> 2) as usize;
                if (self.block_at..self.block_at + n).contains(&at) {
                    self.words = Some(Vec::new());
                    self.began = self.now + (k + at - self.block_at) as i64;
                    from = at;
                }
            }
            if let Some(w) = self.words.as_mut() {
                for f in from..self.block_at + n {
                    w.extend_from_slice(&private[4 * f..4 * f + 4]);
                    if w.len() == 80 {
                        done = self.words.take();
                        break;
                    }
                }
            }
            self.block_at += n;
            k += n;
            if self.block_at == FRAMES_PER_BLOCK {
                self.block = None;
            }
        }
        let (t0, p0) = (self.now, self.phase);
        match done {
            Some(m) => self.act(&m, self.began - self.now + PERIOD),
            None if self.alive > 0 => {
                self.alive -= 1;
                if self.alive == 0 {
                    self.state = 0;
                }
            }
            None => {}
        }
        let step = self.advance();
        self.phase += step;
        if let (Some(o), true) = (self.origin, step > 0) {
            let mut beat = (p0 - o).div_euclid(QUARTER) * QUARTER + o;
            while beat < self.phase {
                if beat >= p0 && beat >= o {
                    let heard = t0 + (beat - p0) * PERIOD / step + super::follow::SOUND_AFTER;
                    if beat == o {
                        self.tops.push(heard);
                    }
                    self.clicks.push_back(heard);
                }
                beat += QUARTER;
            }
        }
        for t in t0..t0 + PERIOD {
            let mut v = 0.0;
            if self.clicks.front() == Some(&t) {
                self.clicks.pop_front();
                v = CLICK;
            }
            if let Some(p) = self.pulse_at {
                match t - p {
                    0..32 => v = 1.0,
                    32..1024 => v = 0.0,
                    _ => {}
                }
            }
            out.extend(std::iter::repeat_n(v, IN_CHANNELS));
        }
        self.now += PERIOD;
    }

    fn act(&mut self, m: &[u8], at: i64) {
        self.messages += 1;
        if m[0] != 0xec {
            self.bad += 1;
            return;
        }
        self.alive = 100;
        let count = u16::from_be_bytes([m[14], m[15]]);
        if self.count.is_some_and(|c| c.wrapping_add(1) != count) {
            self.bad += 1;
        }
        self.count = Some(count);
        let tempo = i64::from(u16::from_be_bytes([m[2], m[3]]));
        let moment = self.now + at;
        let near = self
            .moment
            .replace(moment)
            .is_some_and(|b| moment - b < 3 * PERIOD);
        if near
            || !((3_600..=36_000).contains(&tempo) || tempo == 0 && m[13] < 2)
            || m[12] != 0
            || m[13] > 3
            || !matches!(m[1], 0x20 | 0x60)
        {
            self.bad += 1;
        }
        let due = self.now + at + i64::from(m[12] as i8);
        if m[1] & 0x20 != 0 {
            let state = m[13];
            if state != self.state {
                match state {
                    2 => self.origin = None,
                    3 => {
                        self.slots[0] = Slot {
                            set: 2,
                            value: self.slots[0].value,
                            due,
                            first: true,
                        };
                        let here = self.phase + (due - self.now) * (tempo >> 4);
                        if let Some(old) = self.origin {
                            let to_tick = (old - here).rem_euclid(QUARTER / 96);
                            self.old_clock.push(to_tick / (tempo >> 4).max(1));
                        }
                        self.origin = Some(here);
                        self.starts += 1;
                    }
                    _ => {}
                }
                self.state = state;
            }
            if tempo > 0 {
                self.tempo = tempo;
            }
            let value = i64::from(u32::from_be_bytes([m[8], m[9], m[10], m[11]]));
            if value != 0 {
                let s = &mut self.slots[usize::from(self.slots[0].set == 1)];
                (s.set, s.value, s.due) = (1, value, due);
            }
        }
        if m[1] & 0x40 != 0 {
            self.pulse_at = Some(self.now + at + 35);
        }
    }

    fn advance(&mut self) -> i64 {
        let end = self.now + PERIOD;
        let corrected = self.state == 3;
        let Some(s) = self
            .slots
            .iter_mut()
            .find(|s| corrected && s.set != 0 && s.due < end)
        else {
            self.since += 2 * self.tempo;
            return 2 * self.tempo;
        };
        let rest = (self.tempo / 16) * (PERIOD - (s.due - self.now));
        s.set = 0;
        let mut step = if std::mem::take(&mut s.first) {
            self.behind = 0;
            2 * self.tempo
        } else {
            s.value - self.since + rest + std::mem::take(&mut self.behind)
        };
        if step < 0 {
            self.behind = step;
            step = 0;
        }
        self.since = rest;
        step
    }
}

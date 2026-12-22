//! Where the sequencer is: the Digitone's own MIDI clock while it ticks,
//! else the host's beat; the phase learnt from the notes it pushes.

use super::{Clock, Head, RT_ALIVE_MS, Steps, TICKS_PER_STEP, byte};
use crate::live::types::PAGE_STEPS;

/// MIDI real-time bytes.
const RT_CLOCK: u8 = 0xF8;
const RT_START: u8 = 0xFA;
const RT_CONTINUE: u8 = 0xFB;
const RT_STOP: u8 = 0xFC;

fn wide(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

impl Steps {
    /// The clock the playhead goes by, in sixteenths, and which one.
    fn base16(&self, now_ms: u32) -> Option<(Clock, usize)> {
        if self.rt.run && now_ms.wrapping_sub(self.rt.last_ms) < RT_ALIVE_MS {
            return Some((Clock::Unit, wide(self.rt.ticks / TICKS_PER_STEP)));
        }
        self.clock.map(|t| (Clock::Session, wide(t)))
    }

    /// Where `step` is in the loop (the steps the sequencer cycles
    /// through), `None` outside it.
    fn loop_index(&self, len: usize, step: usize) -> Option<usize> {
        let (lo, n) = self.loop_range(len);
        (step >= lo && step < lo + n).then(|| step - lo)
    }

    /// A pushed note of `track` played step `step` (absolute, 0..127).
    pub fn on_push(&mut self, track: u8, step: u8, now_ms: u32) {
        let len = self.pattern_len();
        let s = usize::from(step);
        if self
            .page_of(s / PAGE_STEPS, track)
            .is_some_and(|p| p.step[s % PAGE_STEPS].trig == 0)
        {
            self.stale = true;
        }
        self.head = Some(Head {
            track,
            step,
            ms: now_ms,
        });
        let at = self.loop_index(len, s);
        if let (Some((src, base)), Some(at)) = (self.base16(now_ms), at)
            && len > 0
            && s < len
        {
            let (_, n) = self.loop_range(len);
            self.offset = byte((at + n - base % n) % n);
            self.offset_src = Some(src);
        }
    }

    /// A real-time byte the Digitone sent (Start, Continue, Stop, clock).
    pub fn on_rt(&mut self, b: u8, now_ms: u32) {
        let rt = &mut self.rt;
        match b {
            RT_START => {
                rt.run = true;
                rt.ticks = 0;
                rt.starts = rt.starts.wrapping_add(1);
            }
            RT_CONTINUE => rt.run = true,
            RT_STOP => {
                rt.run = false;
                rt.stops = rt.stops.wrapping_add(1);
            }
            RT_CLOCK => {
                rt.clocks = rt.clocks.wrapping_add(1);
                rt.last_ms = now_ms;
                if rt.run {
                    rt.ticks = rt.ticks.wrapping_add(1);
                }
            }
            _ => {}
        }
    }

    /// The host's transport: running, and its clock in sixteenths.
    pub fn set_clock(&mut self, running: bool, tick16: u32) {
        self.clock = running.then_some(tick16);
    }

    /// The step the sequencer is at by the clock (absolute), `None` when
    /// no clock is known.
    pub(super) fn playhead(&self, now_ms: u32) -> Option<usize> {
        let (src, base) = self.base16(now_ms)?;
        let len = self.pattern_len();
        if len == 0 {
            return None;
        }
        let (lo, n) = self.loop_range(len);
        let off = if self.offset_src == Some(src) {
            usize::from(self.offset)
        } else {
            0
        };
        Some(lo + (base + off) % n)
    }
}

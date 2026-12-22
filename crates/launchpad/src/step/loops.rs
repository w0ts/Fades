//! The right quadrant: the loop selector, a pad = a block of `BLOCK`
//! steps, pad i = (3 - y) * 4 + (x - 4) in reading order.

use super::{BLOCK, BLOCKS, Ctx, Ext, Loops, Refuse, Steps, TAP_MS, byte, loop_valid};
use crate::act::{Act, ActKind};
use crate::live::types::PAGE_STEPS;

impl Steps {
    /// The blocks of the pattern.
    pub(super) fn clip_blocks(&self) -> usize {
        self.pattern_len().div_ceil(BLOCK)
    }

    /// The pads that can be pressed: the pattern's, then (a unit that
    /// lengthens it) up to its longest pattern.
    pub(super) fn reach_blocks(&self, c: &Ctx) -> usize {
        let m = match c.unit.loops {
            Loops::Extend { max } => usize::from(max).div_ceil(BLOCK).min(BLOCKS),
            _ => 0,
        };
        m.max(self.clip_blocks())
    }

    /// Blocks `lo..=hi` become the loop (all of the pattern: no loop). A
    /// range that ends past the pattern lengthens it to that block's end.
    /// Asks the unit and shows it at once; a range the unit would play
    /// wrongly asks nothing and flashes its two pads.
    fn loop_set(&mut self, c: &Ctx, lo: usize, hi: usize, out: &mut Vec<Act>) {
        let mut len = self.pattern_len();
        let (start, mut end) = (lo * BLOCK, (hi + 1) * BLOCK);
        let v0 = self.view();
        let mut ext = 0;
        if hi >= self.clip_blocks() {
            ext = end;
            len = end;
        }
        end = end.min(len);
        let n = end - start;
        let whole = start == 0 && n >= len;
        if !whole && c.unit.whole && !loop_valid(len, start, n) {
            self.refuse = Some(Refuse {
                ms: c.now_ms,
                a: lo,
                b: hi,
            });
            self.tap = None;
            return;
        }
        let (ls, ll) = if whole {
            (0, 0)
        } else {
            (byte(start), byte(n))
        };
        let mut act = Act::new(ActKind::Loop, c.notes.track, ls);
        act.vel = ll;
        act.len = byte(ext);
        out.push(act);
        if ext > 0 {
            self.ext = Some(Ext {
                len: byte(ext),
                ms: c.now_ms,
            });
            self.pages_known = self.pages_known.max(byte(ext.div_ceil(PAGE_STEPS)));
        }
        if ls != self.loop_start || ll != self.loop_len {
            self.offset_src = None;
        }
        self.loop_start = ls;
        self.loop_len = ll;
        self.win = 0;
        self.loop_ms = Some(c.now_ms);
        self.tap = None;
        if self.view() != v0 {
            self.edit_ms = None;
        }
    }

    /// Loop pad `i` pressed (`value` > 0) or let go.
    pub(super) fn loop_pad(&mut self, c: &Ctx, i: usize, value: u8, out: &mut Vec<Act>) {
        let bit = 1u16 << i;
        if value == 0 {
            self.loop_down &= !bit;
            return;
        }
        if i >= self.reach_blocks(c) || self.loop_down & bit != 0 {
            return;
        }
        let looping = c.unit.loops != Loops::ViewOnly;
        if looping && self.loop_down != 0 {
            let partner = if self.loop_down >> self.loop_anchor & 1 != 0 {
                self.loop_anchor
            } else {
                self.loop_down.trailing_zeros() as usize
            };
            self.loop_down |= bit;
            self.loop_set(c, partner.min(i), partner.max(i), out);
            return;
        }
        let twice = self
            .tap
            .is_some_and(|(p, ms)| p == i && c.now_ms.wrapping_sub(ms) < TAP_MS);
        if looping {
            self.loop_down |= bit;
            self.loop_anchor = i;
            if twice {
                self.loop_set(c, i, i, out);
                return;
            }
            self.tap = Some((i, c.now_ms));
        }
        if i >= self.clip_blocks() {
            return;
        }
        if !self.paged {
            self.view_window_to(i);
        } else if self.page_in_loop(i / 2) {
            self.view_to(byte(i / 2));
        }
    }
}

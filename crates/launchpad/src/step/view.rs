//! Which steps the top rows show: the active section (the loop, or the
//! whole pattern), from its first block; or, for a unit that carries out
//! no loop, two pages picked with the page pads.

use super::{BLOCK, LOOP_HOLD_MS, Steps, VIEW_STEPS, byte};
use crate::live::types::PAGE_STEPS;

/// A loop of `n` steps from `start` in a pattern of `len` steps (the
/// length after an extension) for a unit that needs whole repeats: `n`
/// (cut to the pattern) must divide `len`. The whole pattern is always
/// allowed (it clears the loop); refused when `len` or `n` is 0 or `start`
/// is past `len`.
pub fn loop_valid(len: usize, start: usize, n: usize) -> bool {
    if len == 0 || n == 0 || start >= len {
        return false;
    }
    if start == 0 && n >= len {
        return true;
    }
    len.is_multiple_of(n.min(len - start))
}

impl Steps {
    /// The loop in a pattern of `len` steps: its first step and its length
    /// (the whole pattern when there is no loop or it starts past the end;
    /// a loop past the end is cut).
    pub(super) fn loop_range(&self, len: usize) -> (usize, usize) {
        let (lo, ln) = (usize::from(self.loop_start), usize::from(self.loop_len));
        if ln == 0 || lo >= len {
            return (0, len);
        }
        (lo, ln.min(len - lo))
    }

    /// A real loop, not the whole pattern.
    pub(super) fn loop_is_set(&self, len: usize) -> bool {
        let (lo, n) = self.loop_range(len);
        lo != 0 || n != len
    }

    /// Paged view: the pads show pages `page` and the next.
    pub(super) fn view_to(&mut self, page: u8) {
        if page == self.first_page {
            return;
        }
        self.first_page = page;
        self.drop_pages();
        self.edit_ms = None;
    }

    /// A section longer than the pads: the window of `VIEW_STEPS` that
    /// holds block `i`, counted from the section's first block.
    pub(super) fn view_window_to(&mut self, i: usize) {
        let (from, to) = self.section();
        let (step, base) = (i * BLOCK, from & !(BLOCK - 1));
        if step < base || step >= to {
            return;
        }
        let w = (step - base) / VIEW_STEPS;
        if w == self.win {
            return;
        }
        self.win = w;
        self.drop_pages();
        self.edit_ms = None;
        self.hold = None;
    }

    /// A page holds a loop step (no loop: every page does).
    pub(super) fn page_in_loop(&self, page: usize) -> bool {
        let len = self.pattern_len();
        let (lo, n) = self.loop_range(len);
        !self.loop_is_set(len) || (page >= lo / PAGE_STEPS && page <= (lo + n - 1) / PAGE_STEPS)
    }

    /// The paged view may only be where the loop is: else the loop's
    /// first page.
    fn view_into_loop(&mut self) {
        let len = self.pattern_len();
        let (lo, _) = self.loop_range(len);
        if !self.loop_is_set(len)
            || self.page_in_loop(usize::from(self.first_page))
            || lo / PAGE_STEPS >= usize::from(self.pages_known)
        {
            return;
        }
        self.view_to(byte(lo / PAGE_STEPS));
    }

    /// The steps the top rows may show: the loop, or the whole pattern
    /// (paged: the whole pattern).
    pub(super) fn section(&self) -> (usize, usize) {
        let len = self.pattern_len();
        if self.paged {
            return (0, len);
        }
        let (lo, n) = self.loop_range(len);
        (lo, lo + n)
    }

    /// The step of the top left pad.
    pub(super) fn view(&self) -> usize {
        if self.paged {
            return usize::from(self.first_page) * PAGE_STEPS;
        }
        let (from, to) = self.section();
        let from = from & !(BLOCK - 1);
        let at = from + self.win * VIEW_STEPS;
        if at < to { at } else { from }
    }

    /// The step is on a lit pad: in the window and in the section.
    pub(super) fn shown(&self, step: usize) -> bool {
        let v = self.view();
        let (from, to) = self.section();
        step >= v && step < v + VIEW_STEPS && step >= from && step < to
    }

    /// The loop the unit reports for the shown track, in steps (`len` 0:
    /// none). A loop a gesture just asked for holds for `LOOP_HOLD_MS`.
    pub fn set_loop(&mut self, start: u8, len: u8, now_ms: u32) {
        if self
            .loop_ms
            .is_some_and(|ms| now_ms.wrapping_sub(ms) < LOOP_HOLD_MS)
        {
            return;
        }
        self.loop_ms = None;
        let v0 = self.view();
        let start = if len == 0 { 0 } else { start };
        if start != self.loop_start || len != self.loop_len {
            self.loop_start = start;
            self.loop_len = len;
            self.offset_src = None;
            self.win = 0;
        }
        if self.paged {
            self.view_into_loop();
        }
        if self.view() != v0 {
            self.edit_ms = None;
        }
    }
}

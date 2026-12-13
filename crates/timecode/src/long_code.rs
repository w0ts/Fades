// SPDX-License-Identifier: GPL-3.0-only
//
// Part of the timecode crate (see lib.rs), written for Fades: GPL-3.0-only
// like the rest of the crate.

//! The 110-bit shift register of the records whose bits ride on an offset
//! (see `offset.rs`), and its position table.
//!
//! A state holds the bits of 110 cycles, the oldest in bit 0. Played
//! forward, the next cycle's bit is `s[n] = s[n-40] ^ s[n-70] ^ s[n-75] ^
//! s[n-110]`.

use std::collections::HashMap;

/// Bits in the register.
pub(crate) const BITS: u32 = 110;
const MASK: u128 = (1 << BITS) - 1;

/// Positions kept in the table: one state every `STRIDE` cycles; a lookup
/// steps the register forward at most `STRIDE - 1` times.
const STRIDE: u32 = 64;

/// The bit that comes after `state`, played forward.
pub(crate) fn next_bit(state: u128) -> u128 {
    // s[n-110], s[n-75], s[n-70] and s[n-40] sit at bits 0, 35, 40 and 70.
    (state ^ (state >> 35) ^ (state >> 40) ^ (state >> 70)) & 1
}

/// The state one cycle forward.
pub(crate) fn fwd(state: u128) -> u128 {
    (state >> 1) | (next_bit(state) << (BITS - 1))
}

/// The bit that came before `state` (its oldest bit's predecessor).
pub(crate) fn previous_bit(state: u128) -> u128 {
    // s[n-110] = s[n] ^ s[n-40] ^ s[n-70] ^ s[n-75], with s[n] at bit 109.
    ((state >> 109) ^ (state >> 69) ^ (state >> 39) ^ (state >> 34)) & 1
}

/// The state one cycle back.
pub(crate) fn rev(state: u128) -> u128 {
    ((state << 1) & MASK) | previous_bit(state)
}

/// A long code's positions: every `STRIDE`th state of the record, by state.
#[derive(Debug)]
pub(crate) struct LongTable {
    marks: HashMap<u128, u32>,
}

impl LongTable {
    /// The table of the `length` cycles from `seed`.
    pub(crate) fn build(seed: u128, length: u32) -> Self {
        let mut marks = HashMap::with_capacity((length / STRIDE + 1) as usize);
        let mut state = seed;
        for n in 0..length {
            // The last state is a mark too, so the stretch after the last
            // regular mark is found.
            if n % STRIDE == 0 || n + 1 == length {
                marks.insert(state, n);
            }
            state = fwd(state);
        }
        LongTable { marks }
    }

    /// The position of `state`, if it is on the record. Does not allocate.
    pub(crate) fn lookup(&self, state: u128) -> Option<u32> {
        let mut probe = state;
        for steps in 0..STRIDE {
            if let Some(&mark) = self.marks.get(&probe) {
                // Before the first mark: not on the record.
                return mark.checked_sub(steps);
            }
            probe = fwd(probe);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: u128 = 0x1c00_0000_0000_0038_000f_8000;

    #[test]
    fn reverse_undoes_forward() {
        let mut state = SEED;
        for _ in 0..10_000 {
            let next = fwd(state);
            assert_eq!(rev(next), state);
            assert_eq!(next & !MASK, 0);
            state = next;
        }
    }

    #[test]
    fn each_new_bit_follows_the_recurrence() {
        // The bits as played, oldest first, then the recurrence on them.
        let mut state = SEED;
        let mut bits: Vec<u128> = (0..BITS).map(|n| (SEED >> n) & 1).collect();
        for _ in 0..2_000 {
            state = fwd(state);
            bits.push(state >> (BITS - 1));
        }
        for n in 110..bits.len() {
            assert_eq!(
                bits[n],
                bits[n - 40] ^ bits[n - 70] ^ bits[n - 75] ^ bits[n - 110]
            );
        }
    }

    #[test]
    fn the_table_finds_every_position_and_nothing_past_the_end() {
        let length = 10_000;
        let table = LongTable::build(SEED, length);
        let mut state = SEED;
        for n in 0..length {
            assert_eq!(table.lookup(state), Some(n), "{n}");
            state = fwd(state);
        }
        assert_eq!(table.lookup(state), None, "just past the end");
        assert_eq!(table.lookup(rev(SEED)), None, "just before the start");
        assert_eq!(table.lookup(0), None);
    }
}

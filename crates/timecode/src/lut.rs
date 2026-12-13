// SPDX-License-Identifier: GPL-3.0-only
//
// Copyright (C) 2026 Mark Hills <mark@xwax.org>
//
// This file is part of "xwax".
//
// "xwax" is free software; you can redistribute it and/or modify it
// under the terms of the GNU General Public License, version 3 as
// published by the Free Software Foundation.
//
// "xwax" is distributed in the hope that it will be useful, but
// WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
// General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program; if not, see <https://www.gnu.org/licenses/>.
//
// Modified 2026-12-06 for Fades: xwax 1.10 `lut.c`/`lut.h` and the
// table building of `timecoder.c`, ported to Rust. These changes are
// under the same licence (GPL-3.0-only).

//! The lookup table from a timecode value to its position: a hash of the
//! low bits into chains of slots. Built once (it allocates), then read
//! without allocating.

use crate::format::{Definition, Format, fwd, rev};
use crate::long_code::LongTable;

/// The number of bits that form the hash, which sets the size of the hash
/// table and so the amount of chaining.
const HASH_BITS: u32 = 16;
const NO_SLOT: u32 = u32::MAX;

fn hash(timecode: u32) -> usize {
    (timecode & ((1 << HASH_BITS) - 1)) as usize
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    timecode: u32,
    /// Next slot with the same hash.
    next: u32,
}

/// Timecode value to position, for one format.
#[derive(Debug)]
pub(crate) struct Lut {
    slots: Vec<Slot>,
    /// Hash to first slot.
    table: Vec<u32>,
}

impl Lut {
    /// An empty table for `nslots` values.
    fn with_capacity(nslots: usize) -> Self {
        Lut {
            slots: Vec::with_capacity(nslots),
            table: vec![NO_SLOT; 1 << HASH_BITS],
        }
    }

    /// Stores `timecode` at the next position.
    fn push(&mut self, timecode: u32) {
        let slot_no = self.slots.len() as u32;
        let h = hash(timecode);
        self.slots.push(Slot {
            timecode,
            next: self.table[h],
        });
        self.table[h] = slot_no;
    }

    /// The position of `timecode`, if it is on the record.
    pub(crate) fn lookup(&self, timecode: u32) -> Option<u32> {
        let mut slot_no = self.table[hash(timecode)];
        while slot_no != NO_SLOT {
            let slot = self.slots[slot_no as usize];
            if slot.timecode == timecode {
                return Some(slot_no);
            }
            slot_no = slot.next;
        }
        None
    }
}

/// A format's definition with its lookup table. Building it takes a few
/// tens of milliseconds and up to about 17 MB (the longest format); share
/// one between decoders of the same format.
#[derive(Debug)]
pub struct Table {
    def: &'static Definition,
    codes: Codes,
}

/// The positions of a format's values, by the width of its register.
#[derive(Debug)]
enum Codes {
    Short(Lut),
    Long(LongTable),
}

impl Table {
    /// Builds the table of `format`: every value of its sequence, from the
    /// seed, for the length of the record.
    pub fn build(format: Format) -> Self {
        let def = format.definition();
        if def.offset() {
            let codes = Codes::Long(LongTable::build(def.long_seed, def.length));
            return Table { def, codes };
        }
        let mut lut = Lut::with_capacity(def.length as usize);
        // One bit per possible value, to check that the sequence does not
        // wrap within the record.
        let mut seen = vec![0u64; (1usize << def.bits).div_ceil(64)];
        let mut current = def.seed;
        for _ in 0..def.length {
            let word = &mut seen[(current / 64) as usize];
            let bit = 1u64 << (current % 64);
            assert!(*word & bit == 0, "timecode {} wraps", def.name);
            *word |= bit;
            lut.push(current);
            let next = fwd(current, def);
            assert_eq!(rev(next, def), current, "shift register asymmetry");
            current = next;
        }
        Table {
            def,
            codes: Codes::Short(lut),
        }
    }

    /// The definition this table was built for.
    pub fn definition(&self) -> &'static Definition {
        self.def
    }

    /// The position of a value of a register of up to 32 bits.
    pub(crate) fn lookup(&self, timecode: u32) -> Option<u32> {
        match &self.codes {
            Codes::Short(lut) => lut.lookup(timecode),
            Codes::Long(_) => None,
        }
    }

    /// The position of a value of the 110-bit register.
    pub(crate) fn lookup_long(&self, state: u128) -> Option<u32> {
        match &self.codes {
            Codes::Long(table) => table.lookup(state),
            Codes::Short(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_map_to_their_positions() {
        let table = Table::build(Format::MixvibesV2);
        let def = table.definition();
        let mut code = def.seed;
        for n in 0..def.length {
            if n % 997 == 0 || n + 1 == def.length {
                assert_eq!(table.lookup(code), Some(n));
            }
            code = fwd(code, def);
        }
        // The value right after the end is not on the record.
        assert_eq!(table.lookup(code), None);
        assert_eq!(table.lookup(0), None);
    }

    #[test]
    fn chains_hold_colliding_values() {
        let mut lut = Lut::with_capacity(3);
        lut.push(0x1_0005);
        lut.push(0x2_0005);
        lut.push(0x0_0005);
        assert_eq!(lut.lookup(0x1_0005), Some(0));
        assert_eq!(lut.lookup(0x2_0005), Some(1));
        assert_eq!(lut.lookup(0x0_0005), Some(2));
        assert_eq!(lut.lookup(0x3_0005), None);
    }
}

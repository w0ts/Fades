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
// Modified 2026-12-06 for Fades: the timecode definitions and the
// LFSR functions of xwax 1.10 `timecoder.c`, ported to Rust. These
// changes are under the same licence (GPL-3.0-only).

//! The timecode definitions and the shift register that generates their
//! bit sequences.

/// Tone phase difference of 270 (not 90) degrees.
pub(crate) const SWITCH_PHASE: u8 = 0x1;
/// Use the left channel (not the right) as primary.
pub(crate) const SWITCH_PRIMARY: u8 = 0x2;
/// Read bit values in negative (not positive).
pub(crate) const SWITCH_POLARITY: u8 = 0x4;
/// The bits ride on an offset common to both tones, not on the peaks, and
/// come from the 110-bit register (`long_code.rs`). Added for Fades.
pub(crate) const SWITCH_OFFSET: u8 = 0x8;

/// One timecode: how its bits are generated and read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definition {
    /// Short name, stable (for settings).
    pub name: &'static str,
    /// Human-readable description.
    pub description: &'static str,
    /// Number of bits in the shift register.
    pub bits: u32,
    /// Wave cycles per second at the reference speed (one bit per cycle).
    pub resolution: u32,
    pub(crate) flags: u8,
    /// Shift register value at timecode zero.
    pub seed: u32,
    /// The 110-bit register's value at timecode zero, for an offset
    /// timecode (`seed` and `taps` are then unused).
    pub long_seed: u128,
    /// Central taps, excluding the end taps.
    pub taps: u32,
    /// Length of the timecode, in cycles.
    pub length: u32,
    /// Last 'safe' timecode number: beyond it the needle is near the label.
    pub safe: u32,
}

impl Definition {
    /// The left channel is the primary one (the bits are read on it).
    pub fn left_primary(&self) -> bool {
        self.flags & SWITCH_PRIMARY != 0
    }

    /// The bits are read on the negative peaks.
    pub fn negative_polarity(&self) -> bool {
        self.flags & SWITCH_POLARITY != 0
    }

    /// The tones are 270 degrees apart, not 90.
    pub fn phase_270(&self) -> bool {
        self.flags & SWITCH_PHASE != 0
    }

    /// The bits ride on an offset of both tones (the 110-bit register).
    pub fn offset(&self) -> bool {
        self.flags & SWITCH_OFFSET != 0
    }

    /// The mask of a `bits`-wide value.
    pub(crate) fn mask(&self) -> u32 {
        (1 << self.bits) - 1
    }
}

/// The timecodes this decoder reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Serato2A,
    Serato2B,
    SeratoCd,
    TraktorA,
    TraktorB,
    MixvibesV2,
    Mixvibes7Inch,
    PioneerA,
    PioneerB,
    TraktorMk2A,
    TraktorMk2B,
}

impl Format {
    /// Every format, in the order of the definition table.
    pub const ALL: [Format; 11] = [
        Format::Serato2A,
        Format::Serato2B,
        Format::SeratoCd,
        Format::TraktorA,
        Format::TraktorB,
        Format::MixvibesV2,
        Format::Mixvibes7Inch,
        Format::PioneerA,
        Format::PioneerB,
        Format::TraktorMk2A,
        Format::TraktorMk2B,
    ];

    /// The definition of this format.
    pub fn definition(self) -> &'static Definition {
        &TIMECODES[self as usize]
    }

    /// The format with this short name.
    pub fn from_name(name: &str) -> Option<Format> {
        Format::ALL
            .into_iter()
            .find(|f| f.definition().name == name)
    }
}

static TIMECODES: [Definition; 11] = [
    Definition {
        name: "serato_2a",
        description: "Serato 2nd Ed., side A",
        resolution: 1000,
        flags: 0,
        bits: 20,
        seed: 0x59017,
        long_seed: 0,
        taps: 0x361e4,
        length: 712_000,
        safe: 707_000,
    },
    Definition {
        name: "serato_2b",
        description: "Serato 2nd Ed., side B",
        resolution: 1000,
        flags: 0,
        bits: 20,
        seed: 0x8f3c6,
        long_seed: 0,
        taps: 0x4f0d8, // reverse of side A
        length: 922_000,
        safe: 917_000,
    },
    Definition {
        name: "serato_cd",
        description: "Serato CD",
        resolution: 1000,
        flags: 0,
        bits: 20,
        seed: 0xd8b40,
        long_seed: 0,
        taps: 0x34d54,
        length: 950_000,
        safe: 940_000,
    },
    Definition {
        name: "traktor_a",
        description: "Traktor Scratch, side A",
        resolution: 2000,
        flags: SWITCH_PRIMARY | SWITCH_POLARITY | SWITCH_PHASE,
        bits: 23,
        seed: 0x0013_4503,
        long_seed: 0,
        taps: 0x0004_1040,
        length: 1_500_000,
        safe: 1_480_000,
    },
    Definition {
        name: "traktor_b",
        description: "Traktor Scratch, side B",
        resolution: 2000,
        flags: SWITCH_PRIMARY | SWITCH_POLARITY | SWITCH_PHASE,
        bits: 23,
        seed: 0x0032_066c,
        long_seed: 0,
        taps: 0x0004_1040, // same as side A
        length: 2_110_000,
        safe: 2_090_000,
    },
    Definition {
        name: "mixvibes_v2",
        description: "MixVibes V2",
        resolution: 1300,
        flags: SWITCH_PHASE,
        bits: 20,
        seed: 0x22c90,
        long_seed: 0,
        taps: 0x00008,
        length: 950_000,
        safe: 923_000,
    },
    Definition {
        name: "mixvibes_7inch",
        description: "MixVibes 7\"",
        resolution: 1300,
        flags: SWITCH_PHASE,
        bits: 20,
        seed: 0x22c90,
        long_seed: 0,
        taps: 0x00008,
        length: 312_000,
        safe: 310_000,
    },
    Definition {
        name: "pioneer_a",
        description: "Pioneer RekordBox DVS Control Vinyl, side A",
        resolution: 1000,
        flags: SWITCH_POLARITY,
        bits: 20,
        seed: 0x78370,
        long_seed: 0,
        taps: 0x7933a,
        length: 635_000,
        safe: 614_000,
    },
    Definition {
        name: "pioneer_b",
        description: "Pioneer RekordBox DVS Control Vinyl, side B",
        resolution: 1000,
        flags: SWITCH_POLARITY,
        bits: 20,
        seed: 0xf7012,
        long_seed: 0,
        taps: 0x2ef1c,
        length: 918_500,
        safe: 913_000,
    },
    // Added for Fades: the two sides of the record whose bits ride on an
    // offset. One sequence: side B's code starts 2 273 815 cycles after
    // side A's seed.
    // Side A's seed is the sparsest state of its stretch, taken as its
    // start; side B's start is 4 s before the first bit recorded. The
    // lengths reach past what was recorded (A at least 1.79 M cycles, B at
    // least 2.27 M) and keep A's table short of B's start; `safe` is where
    // the recording of side A ended, B's an estimate.
    Definition {
        name: "traktor_mk2_a",
        description: "Traktor Scratch MK2, side A",
        resolution: 2500,
        flags: SWITCH_OFFSET,
        bits: crate::long_code::BITS,
        seed: 0,
        long_seed: 0x1c00_0000_0000_0038_000f_8000,
        taps: 0,
        length: 2_250_000,
        safe: 1_780_000,
    },
    Definition {
        name: "traktor_mk2_b",
        description: "Traktor Scratch MK2, side B",
        resolution: 2500,
        flags: SWITCH_OFFSET,
        bits: crate::long_code::BITS,
        seed: 0,
        long_seed: 0x3f8f_8300_3fc0_0c03_1f3f_ff83_e3e7,
        taps: 0,
        length: 2_700_000,
        safe: 2_550_000,
    },
];

/// The shift register's feedback bit: the parity of the tapped bits.
pub(crate) fn lfsr(code: u32, taps: u32) -> u32 {
    (code & taps).count_ones() & 0x1
}

/// The shift register in the forward direction. New bits are added at
/// the most significant bit; the value shifts right by one.
pub(crate) fn fwd(current: u32, def: &Definition) -> u32 {
    let l = lfsr(current, def.taps | 0x1);
    (current >> 1) | (l << (def.bits - 1))
}

/// The shift register in the reverse direction. New bits are added at
/// the least significant bit; the value shifts left by one and is masked.
pub(crate) fn rev(current: u32, def: &Definition) -> u32 {
    let l = lfsr(current, (def.taps >> 1) | (0x1 << (def.bits - 1)));
    ((current << 1) & def.mask()) | l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_matches_the_enum() {
        for (n, f) in Format::ALL.into_iter().enumerate() {
            assert_eq!(*f.definition(), TIMECODES[n]);
            assert_eq!(Format::from_name(f.definition().name), Some(f));
        }
        assert_eq!(Format::from_name("nope"), None);
    }

    #[test]
    fn reverse_undoes_forward() {
        for f in Format::ALL.into_iter().filter(|f| !f.definition().offset()) {
            let def = f.definition();
            let mut code = def.seed;
            for _ in 0..10_000 {
                let next = fwd(code, def);
                assert_eq!(rev(next, def), code, "{}", def.name);
                assert_eq!(next & !def.mask(), 0);
                code = next;
            }
        }
    }

    #[test]
    fn feedback_is_the_parity_of_the_taps() {
        assert_eq!(lfsr(0b1011, 0b0011), 0);
        assert_eq!(lfsr(0b1011, 0b1010), 0);
        assert_eq!(lfsr(0b1011, 0b1001), 0);
        assert_eq!(lfsr(0b1011, 0b0001), 1);
        assert_eq!(lfsr(0b1011, 0b1011), 1);
        assert_eq!(lfsr(0, 0xffff_ffff), 0);
    }
}

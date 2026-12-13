// SPDX-License-Identifier: GPL-3.0-only
//
// Part of the timecode crate (see lib.rs), written for Fades: GPL-3.0-only
// like the rest of the crate.

//! Which record is playing: every format's decoder reads the same signal;
//! the one whose code verifies and is found on its record for a while
//! names the record, and its pitch tells 33 from 45 rpm. Off the audio
//! thread (it holds every format's table).

use std::sync::Arc;

use crate::decoder::{Config, SPEED_45, Timecoder};
use crate::format::Format;
use crate::lut::Table;

/// Frames per decoding step.
const BLOCK: usize = 256;
/// A format wins once it has been locked for this many blocks in a row
/// (about 50 ms at 48 kHz) and no other format is locked then.
const LOCKED_BLOCKS: u32 = 10;
/// The pitch changes by less than this share per block when the platter is
/// up to speed (a start changes it by about 0.3 % per block).
const STEADY: f64 = 0.002;
/// A pitch (relative to 33 1/3 rpm) above this is a record at 45 rpm:
/// halfway between +8 % at 33 and -8 % at 45.
const RPM_45_ABOVE: f64 = f64::midpoint(1.08, SPEED_45 * 0.92);

/// What the detector found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection {
    pub format: Format,
    /// The record turns at 45 rpm.
    pub rpm_45: bool,
    /// The input reads as inverted.
    pub inverted: bool,
    /// The pitch it read, relative to 33 1/3 rpm.
    pub pitch: f64,
}

/// One format's decoder in the detector, as it stands (diagnostics).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub format: Format,
    /// Blocks in a row it has been locked with the platter steady.
    pub run: u32,
    /// Bits in a row that verified.
    pub valid_bits: u32,
    /// The code verifies and is on its record: where, in cycles.
    pub cycle: Option<u32>,
    /// The pitch it reads, relative to 33 1/3 rpm.
    pub pitch: f64,
    pub inverted: bool,
}

/// Every format's decoder on one input.
#[derive(Debug)]
pub struct Detector {
    decoders: Vec<(Format, Timecoder, u32)>,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl Detector {
    /// A detector over every format at `sample_rate`. Builds every table:
    /// a few tens of megabytes and up to a second; run it off the audio
    /// thread.
    pub fn new(sample_rate: u32) -> Self {
        let tables = Format::ALL.map(|f| Arc::new(Table::build(f)));
        Self::with_tables(&tables, sample_rate, false)
    }

    /// A detector over the formats of `tables`.
    pub fn with_tables(tables: &[Arc<Table>], sample_rate: u32, phono: bool) -> Self {
        let decoders = tables
            .iter()
            .filter_map(|table| {
                let format = Format::from_name(table.definition().name)?;
                let mut config = Config::new(sample_rate);
                config.phono = phono;
                Some((format, Timecoder::new(Arc::clone(table), config), 0))
            })
            .collect();
        Detector {
            decoders,
            left: Vec::with_capacity(BLOCK),
            right: Vec::with_capacity(BLOCK),
        }
    }

    /// Feeds interleaved stereo frames (left, right, ...); the record, once
    /// one format has been locked alone for long enough.
    pub fn feed(&mut self, frames: &[f32]) -> Option<Detection> {
        let mut found = None;
        for &[l, r] in frames.as_chunks::<2>().0 {
            self.left.push(l);
            self.right.push(r);
            if self.left.len() == BLOCK {
                found = found.or(self.step());
                self.left.clear();
                self.right.clear();
            }
        }
        found
    }

    /// Every format's decoder as it stands now: what each one reads.
    pub fn candidates(&self) -> Vec<Candidate> {
        self.decoders
            .iter()
            .map(|(format, decoder, run)| {
                let out = decoder.output();
                Candidate {
                    format: *format,
                    run: *run,
                    valid_bits: out.valid_bits,
                    cycle: out.position.map(|p| p.cycle),
                    pitch: out.pitch,
                    inverted: out.inverted,
                }
            })
            .collect()
    }

    fn step(&mut self) -> Option<Detection> {
        let mut locked = Vec::new();
        for (format, decoder, run) in &mut self.decoders {
            let before = decoder.pitch();
            let out = decoder.process(&self.left, &self.right);
            // Locked, and the platter up to speed (not starting: the
            // speed would not tell 33 from 45 yet).
            let steady = (out.pitch - before).abs() < STEADY * out.pitch.abs();
            *run = if out.position.is_some() && steady {
                *run + 1
            } else {
                0
            };
            if *run > 0 {
                locked.push((*format, *run, out));
            }
        }
        // Two records with the same code (a 12" and a 7" of one maker) both
        // lock where the short one ends: the longer names them.
        let same_code = |a: Format, b: Format| {
            let (a, b) = (a.definition(), b.definition());
            (a.seed, a.long_seed, a.taps, a.bits, a.resolution)
                == (b.seed, b.long_seed, b.taps, b.bits, b.resolution)
        };
        let longer_locked = |f: Format| {
            locked.iter().any(|&(g, _, _)| {
                g != f && same_code(f, g) && g.definition().length > f.definition().length
            })
        };
        let locked: Vec<_> = locked
            .iter()
            .copied()
            .filter(|&(f, _, _)| !longer_locked(f))
            .collect();
        match locked.as_slice() {
            [(format, run, out)] if *run >= LOCKED_BLOCKS => Some(Detection {
                format: *format,
                rpm_45: out.pitch.abs() > RPM_45_ABOVE,
                inverted: out.inverted,
                pitch: out.pitch,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Generator;

    fn signal(format: Format, pitch: f64, seconds: f64, rate: u32) -> Vec<f32> {
        let def = format.definition();
        let generator = Generator::new(format, 1000, 1000 + 3 * def.resolution * 2);
        (0..(seconds * f64::from(rate)) as usize)
            .flat_map(|n| {
                let at = 2000.0 + n as f64 * pitch * f64::from(def.resolution) / f64::from(rate);
                let (l, r) = generator.frame(at);
                [l, r]
            })
            .collect()
    }

    #[test]
    fn names_the_record_and_its_speed_within_a_second() {
        let rate = 44_100;
        let tables = Format::ALL.map(|f| Arc::new(Table::build(f)));
        for format in Format::ALL {
            for (pitch, rpm_45) in [(1.0, false), (1.04, false), (SPEED_45 * 0.97, true)] {
                let mut detector = Detector::with_tables(&tables, rate, false);
                let input = signal(format, pitch, 1.0, rate);
                let found = input
                    .chunks(512)
                    .find_map(|chunk| detector.feed(chunk))
                    .unwrap_or_else(|| panic!("{format:?} at {pitch}: not found"));
                // The 7" carries the 12"'s code: named as the 12".
                let expected = match format {
                    Format::Mixvibes7Inch => Format::MixvibesV2,
                    f => f,
                };
                assert_eq!(found.format, expected);
                assert_eq!(found.rpm_45, rpm_45, "{format:?} at {pitch}");
            }
        }
    }

    #[test]
    fn silence_names_nothing() {
        let tables = [Arc::new(Table::build(Format::Serato2A))];
        let mut detector = Detector::with_tables(&tables, 48_000, false);
        assert_eq!(detector.feed(&vec![0.0; 96_000]), None);
    }
}

//! The saved loops blob (`loops`): NOT packed, and little-endian. A count, then per slot a
//! one-byte label length and the label, start and end in samples (-1 when unset), a byte
//! each saying start and end are set, and the colour as alpha, red, green, blue.

use super::bytes::{In, Out};
use crate::Result;

/// Slots a player shows.
pub const SLOTS: usize = 8;

/// One loop slot.
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    pub label: String,
    pub start: f64,
    pub end: f64,
    pub start_set: bool,
    pub end_set: bool,
    pub argb: [u8; 4],
}

impl Loop {
    pub fn empty() -> Self {
        Self {
            label: String::new(),
            start: -1.0,
            end: -1.0,
            start_set: false,
            end_set: false,
            argb: [0; 4],
        }
    }

    pub fn is_set(&self) -> bool {
        self.start_set && self.end_set
    }
}

pub fn encode(loops: &[Loop]) -> Vec<u8> {
    let mut o = Out::default();
    o.i64_le(loops.len() as i64);
    for l in loops {
        o.label(&l.label);
        o.f64_le(l.start);
        o.f64_le(l.end);
        o.u8(u8::from(l.start_set));
        o.u8(u8::from(l.end_set));
        for b in l.argb {
            o.u8(b);
        }
    }
    o.0
}

pub fn decode(blob: &[u8]) -> Result<Vec<Loop>> {
    if blob.is_empty() {
        return Ok(Vec::new());
    }
    let mut r = In::new(blob);
    let n = r.i64_le()?;
    let n = r.count(n, 23)?;
    (0..n)
        .map(|_| {
            Ok(Loop {
                label: r.label()?,
                start: r.f64_le()?,
                end: r.f64_le()?,
                start_set: r.u8()? != 0,
                end_set: r.u8()? != 0,
                argb: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut loops = vec![Loop::empty(); SLOTS];
        loops[2] = Loop {
            label: "Intro".into(),
            start: 1000.0,
            end: 89_200.0,
            start_set: true,
            end_set: true,
            argb: [0xFF, 0, 0xC4, 0xFF],
        };
        let blob = encode(&loops);
        assert_eq!(&blob[..8], &8i64.to_le_bytes());
        assert_eq!(blob.len(), 8 + 8 * 23 + 5);
        let back = decode(&blob).expect("decode");
        assert_eq!(back, loops);
        assert!(back[2].is_set() && !back[0].is_set());
        assert_eq!(decode(&[]).expect("empty"), Vec::new());
    }
}

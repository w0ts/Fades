//! The hot cue blob (`quickCues`, packed, big-endian): a count, then per slot a one-byte
//! label length and the label, the position in samples (-1 for an empty slot) and the
//! colour as alpha, red, green, blue; then the main cue: its adjusted position, a byte
//! saying it was adjusted, and its analysed position.

use super::bytes::{In, Out, pack, unpack};
use crate::Result;

/// Slots a player shows.
pub const SLOTS: usize = 8;
/// The position of an empty slot.
pub const UNSET: f64 = -1.0;

/// One hot cue slot.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickCue {
    pub label: String,
    pub sample: f64,
    /// Alpha, red, green, blue.
    pub argb: [u8; 4],
}

impl QuickCue {
    pub fn empty() -> Self {
        Self {
            label: String::new(),
            sample: UNSET,
            argb: [0; 4],
        }
    }

    pub fn is_set(&self) -> bool {
        self.sample >= 0.0
    }
}

/// What the blob holds.
#[derive(Debug, Clone, PartialEq)]
pub struct QuickCues {
    pub cues: Vec<QuickCue>,
    pub adjusted_main: f64,
    pub main_adjusted: bool,
    pub default_main: f64,
}

pub fn encode(d: &QuickCues) -> Vec<u8> {
    let mut o = Out::default();
    o.i64_be(d.cues.len() as i64);
    for c in &d.cues {
        o.label(&c.label);
        o.f64_be(c.sample);
        for b in c.argb {
            o.u8(b);
        }
    }
    o.f64_be(d.adjusted_main);
    o.u8(u8::from(d.main_adjusted));
    o.f64_be(d.default_main);
    pack(&o.0)
}

pub fn decode(blob: &[u8]) -> Result<QuickCues> {
    let raw = unpack(blob)?;
    let mut r = In::new(&raw);
    let n = r.i64_be()?;
    let n = r.count(n, 13)?;
    let cues = (0..n)
        .map(|_| {
            Ok(QuickCue {
                label: r.label()?,
                sample: r.f64_be()?,
                argb: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(QuickCues {
        cues,
        adjusted_main: r.f64_be()?,
        main_adjusted: r.u8()? != 0,
        default_main: r.f64_be()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut cues = vec![QuickCue::empty(); SLOTS];
        cues[1] = QuickCue {
            label: "Drop ↓".into(),
            sample: 441_000.0,
            argb: [0xFF, 0xFF, 0x80, 0],
        };
        let d = QuickCues {
            cues,
            adjusted_main: 1234.0,
            main_adjusted: true,
            default_main: 1234.0,
        };
        let back = decode(&encode(&d)).expect("decode");
        assert_eq!(back, d);
        assert!(back.cues[1].is_set() && !back.cues[0].is_set());
    }
}

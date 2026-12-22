//! What a Launchpad's pads and buttons send, decoded.

use super::frame::{Ev, EvKind};
use super::model::Model;

/// The X's (and the Mini MK3's and Pro's) top buttons' first CC.
const TOP_CC: u8 = 91;
/// The MK2's top buttons' first CC.
const MK2_TOP_CC: u8 = 104;

impl Model {
    /// `msg` is one whole 3-byte Note On, Note Off or Control Change (any
    /// channel); `Some` when it is a pad or a button. Every model decodes
    /// the same way: the MK2's top CCs (104..111) and side Notes are read
    /// on any model.
    pub fn decode(&self, msg: &[u8]) -> Option<Ev> {
        decode(msg)
    }
}

/// See [`Model::decode`]: the same for every model.
pub fn decode(msg: &[u8]) -> Option<Ev> {
    let &[status, n, v] = msg else {
        return None;
    };
    let kind = status & 0xF0;
    let note = kind == 0x80 || kind == 0x90;
    if !note && kind != 0xB0 {
        return None;
    }
    // 0-based; a 0 wraps to 255, which no check below takes.
    let row = (n / 10).wrapping_sub(1);
    let col = (n % 10).wrapping_sub(1);
    let value = if kind == 0x80 { 0 } else { v };
    let ev = Ev {
        value,
        ..Ev::default()
    };
    if row < 8 && col < 8 && note {
        Some(Ev {
            kind: EvKind::Pad,
            row,
            col,
            ..ev
        })
    } else if row < 8 && col == 8 {
        // A CC, or the MK2's Note.
        Some(Ev {
            kind: EvKind::Side,
            idx: 7 - row,
            ..ev
        })
    } else if !note && n.wrapping_sub(TOP_CC) < 8 {
        Some(Ev {
            kind: EvKind::Top,
            idx: n - TOP_CC,
            ..ev
        })
    } else if !note && n.wrapping_sub(MK2_TOP_CC) < 8 {
        Some(Ev {
            kind: EvKind::Top,
            idx: n - MK2_TOP_CC,
            ..ev
        })
    } else {
        None
    }
}

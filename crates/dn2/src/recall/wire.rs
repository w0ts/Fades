// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The project on the parameter channel: the `e1` bodies of a copy (GET
//! `20 1d`) and a load (`50 0b`, then SET `10 1d`), and what the box sends
//! back.
//!
//! Body = `e1 02 00 00 00 seq | u32 BE request | u32 BE offset | piece
//! header (14) | data`; the piece header is `TT 1d 00 00 | u32 BE: bit 31 =
//! packed, the rest the total | u16 BE piece length | u16 BE sum of ALL data
//! bytes | 00 00`.

use super::project::{MAX_WIRE, too_full};

pub const OBJ_PROJECT: u8 = 0x1d;
/// One piece's data: 28 + 995 = 1,023 B, one USB transfer that ends short.
const PIECE: usize = 995;
pub const HEAD: usize = 28;
/// A transfer that is a multiple of the USB packet size would need a
/// zero-length packet after it.
pub const USB_PACKET: usize = 512;
const PACKED: u32 = 0x8000_0000;

/// The session commands Fades may send. Nothing else of the session: no
/// command that blocks the box's keys or opens its recall menu, and never
/// one that saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    /// Write this id into the project's header, so the loaded project is
    /// not taken for the one loaded before it.
    Mark(u32),
    /// The box will accept a load (state 11).
    Restore,
    Close,
}

/// Session states (`30 2b`) Fades acts on.
pub const STATE_READY: u8 = 0x0b;
pub const STATE_LOADED: u8 = 0x02;
pub const STATE_CANCELLED: [u8; 2] = [0x03, 0x01];

fn sum(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |s, b| s.wrapping_add(u16::from(*b)))
}

fn body(seq: u8, offset: u32, class: [u8; 2], total: u32, sum: u16, data: &[u8]) -> Vec<u8> {
    let mut b = vec![0xe1, 0x02, 0x00, 0x00, 0x00, seq, 0xff, 0xff, 0xff, 0xff];
    b.extend_from_slice(&offset.to_be_bytes());
    b.extend_from_slice(&[class[0], class[1], 0, 0]);
    b.extend_from_slice(&total.to_be_bytes());
    b.extend_from_slice(&(data.len() as u16).to_be_bytes());
    b.extend_from_slice(&sum.to_be_bytes());
    b.extend_from_slice(&[0, 0]);
    b.extend_from_slice(data);
    b
}

/// The request for the project (a copy). It reads only.
pub fn get_body(seq: u8) -> Vec<u8> {
    let mut r = vec![
        0xe1, 0x02, 0x00, 0x00, 0x00, seq, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0,
    ];
    r.extend_from_slice(&[
        0x20,
        OBJ_PROJECT,
        0x00,
        0,
        0x00,
        0x00,
        0x00,
        0x08,
        0x00,
        0x08,
    ]);
    r.extend_from_slice(&[0u8; 12]);
    r
}

pub fn session_body(seq: u8, what: Session) -> Vec<u8> {
    let (cmd, id) = match what {
        Session::Mark(id) => (0x04, id),
        Session::Restore => (0x0b, 0),
        Session::Close => (0x03, 0),
    };
    let i = id.to_be_bytes();
    let data = [cmd, i[0], i[1], i[2], i[3]];
    body(seq, 0, [0x50, 0x00], data.len() as u32, sum(&data), &data)
}

/// The bodies of one load. `wire` comes from `Project::to_wire`, the only
/// checked source.
pub fn set_bodies(seq: u8, wire: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    if wire.is_empty() || wire.len() > MAX_WIRE {
        return Err(format!(
            "refused: a project of {} bytes (1..{MAX_WIRE})",
            wire.len()
        ));
    }
    // the last transfer must end short: one byte less per piece moves it
    // off the packet size
    let size = (PIECE / 4..=PIECE)
        .rev()
        .find(|p| {
            wire.chunks(*p)
                .all(|c| !(HEAD + c.len()).is_multiple_of(USB_PACKET))
        })
        .ok_or_else(|| "no piece size fits".to_string())?;
    let (total, sum) = (PACKED | wire.len() as u32, sum(wire));
    Ok(wire
        .chunks(size)
        .enumerate()
        .map(|(i, c)| body(seq, (i * size) as u32, [0x10, OBJ_PROJECT], total, sum, c))
        .collect())
}

/// The session state of a `30 2b` body.
pub fn session_state(b: &[u8]) -> Option<u8> {
    (b.len() == 34 && b[0] == 0xe0 && b[14..16] == [0x30, 0x2b]).then(|| b[33])
}

/// Whether `b` is a piece of a project answer.
pub fn is_answer_piece(b: &[u8]) -> bool {
    b.get(14..16) == Some(&[0x21, OBJ_PROJECT])
}

/// What a box sends, for fakes: a copy's answer in 992-byte pieces.
pub fn answer_bodies(request: u32, wire: &[u8]) -> Vec<Vec<u8>> {
    let total = PACKED | wire.len() as u32;
    wire.chunks(992)
        .enumerate()
        .map(|(i, c)| {
            let mut b = body(
                0x18,
                (i * 992) as u32,
                [0x21, OBJ_PROJECT],
                total,
                sum(wire),
                c,
            );
            b[6..10].copy_from_slice(&request.to_be_bytes());
            b
        })
        .collect()
}

/// What a box sends, for fakes: a session state.
pub fn state_body(s: u8) -> Vec<u8> {
    let mut b = vec![
        0xe0, 0x02, 0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0x30, 0x2b, 0, 0, 0, 0, 0, 6,
        0, 6, 0, s,
    ];
    b.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, s]);
    b
}

/// How far a copy's answer has come: bytes joined, of the total.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Arrived {
    pub bytes: usize,
    pub total: usize,
}

/// Joins the pieces of one copy's answer. Pieces must come in order
/// without a hole: the box drops data when nobody reads, and still ends
/// normally.
#[derive(Debug, Default)]
pub struct Assembler {
    request: Option<[u8; 4]>,
    data: Vec<u8>,
    total: usize,
    /// The answer already reported as lost: its other pieces are skipped.
    lost: Option<[u8; 4]>,
}

impl Assembler {
    /// Feed any body. `Ok(Some)` = the whole answer, its sum checked. An
    /// error means: this answer is lost (said once; the rest of it is
    /// skipped).
    pub fn add(&mut self, b: &[u8]) -> Result<Option<Vec<u8>>, String> {
        if b.len() <= HEAD || b[0] != 0xe1 || !is_answer_piece(b) {
            return Ok(None);
        }
        let request = [b[6], b[7], b[8], b[9]];
        if self.lost == Some(request) && b[10..14] != [0; 4] {
            return Ok(None);
        }
        let r = self.piece(b);
        if !matches!(r, Ok(None)) {
            *self = Self {
                lost: r.is_err().then_some(request),
                ..Self::default()
            };
        }
        r
    }

    /// How far the answer under way has come.
    pub fn arrived(&self) -> Arrived {
        Arrived {
            bytes: self.data.len(),
            total: self.total,
        }
    }

    fn piece(&mut self, b: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let lost = |why: String| format!("project answer: {why}");
        let request = [b[6], b[7], b[8], b[9]];
        let offset = u32::from_be_bytes([b[10], b[11], b[12], b[13]]) as usize;
        let field = u32::from_be_bytes([b[18], b[19], b[20], b[21]]);
        let total = (field & !PACKED) as usize;
        let data = &b[HEAD..];
        if field & PACKED != 0 && total > MAX_WIRE {
            return Err(too_full(total));
        }
        if field & PACKED == 0 {
            return Err(lost(format!(
                "a length of {total} bytes (field {field:08x})"
            )));
        }
        if data.len() != u16::from_be_bytes([b[22], b[23]]) as usize {
            return Err(lost("a piece has the wrong length".into()));
        }
        if offset == 0 {
            self.data.clear();
            (self.request, self.lost, self.total) = (Some(request), None, total);
        }
        if self.request != Some(request) || offset != self.data.len() || offset + data.len() > total
        {
            return Err(lost(format!(
                "a piece is missing (at {}, got {offset} of {total})",
                self.data.len()
            )));
        }
        self.data.extend_from_slice(data);
        if self.data.len() < total {
            return Ok(None);
        }
        if sum(&self.data) != u16::from_be_bytes([b[24], b[25]]) {
            return Err(lost("wrong checksum".into()));
        }
        Ok(Some(std::mem::take(&mut self.data)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::project::tests::wire;
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn the_session_commands_and_the_request_are_these() {
        let want = hex(
            "e1 02 00 00 00 7d ff ff ff ff 00 00 00 00 50 00 00 00 00 00 00 05 00 05 00 0b 00 00 0b 00 00 00 00",
        );
        assert_eq!(session_body(0x7d, Session::Restore), want);
        assert_eq!(
            session_body(1, Session::Close)[24..],
            hex("00 03 00 00 03 00 00 00 00")
        );
        assert_eq!(
            session_body(1, Session::Mark(0x0102_0304))[24..],
            hex("00 0e 00 00 04 01 02 03 04")
        );
        assert_eq!(get_body(0x7c)[14..24], hex("20 1d 00 00 00 00 00 08 00 08"));
        assert_eq!(get_body(0x7c).len(), 36);
    }

    #[test]
    fn a_load_is_cut_into_pieces_with_the_total_and_the_sum() {
        let w = wire();
        let b = set_bodies(0x7e, &w).unwrap();
        assert!(b.iter().all(|x| x[14..16] == [0x10, 0x1d] && x[5] == 0x7e));
        assert_eq!(b[0][18..22], (PACKED | w.len() as u32).to_be_bytes());
        assert_eq!(b[0][24..26], sum(&w).to_be_bytes());
        assert_eq!(
            b.iter().flat_map(|x| x[28..].to_vec()).collect::<Vec<_>>(),
            w
        );
    }

    #[test]
    fn no_transfer_is_a_multiple_of_the_usb_packet() {
        for len in (1..3000)
            .chain(65_000..65_400)
            .chain(MAX_WIRE - 20..=MAX_WIRE)
        {
            let data = vec![7u8; len];
            let b = set_bodies(0, &data).unwrap();
            assert!(
                b.iter()
                    .all(|x| x.len() % USB_PACKET != 0 && x.len() <= 1023),
                "{len}"
            );
            assert_eq!(b.iter().map(|x| x.len() - HEAD).sum::<usize>(), len);
        }
        assert!(set_bodies(0, &[]).is_err());
        assert!(set_bodies(0, &vec![0; MAX_WIRE + 1]).is_err());
    }

    #[test]
    fn an_answer_is_joined_between_other_messages() {
        let w = wire();
        let mut a = Assembler::default();
        let mut got = None;
        for p in answer_bodies(0x84, &w) {
            assert!(a.add(&state_body(2)).unwrap().is_none());
            got = a.add(&p).unwrap();
            if got.is_none() {
                assert_eq!(a.arrived().total, w.len());
            }
        }
        assert_eq!(got, Some(w));
    }

    #[test]
    fn holes_mixes_and_wrong_sums_are_errors_and_the_next_answer_works() {
        let w = wire();
        let p = answer_bodies(1, &w);
        assert!(p.len() > 3);
        let mut a = Assembler::default();
        a.add(&p[0]).unwrap();
        assert!(a.add(&p[2]).is_err(), "a hole");
        a.add(&p[0]).unwrap();
        assert!(a.add(&answer_bodies(2, &w)[1]).is_err(), "another answer");
        let mut bad = p.clone();
        bad[3][500] ^= 1;
        let last = bad.iter().map(|x| a.add(x)).last().unwrap();
        assert!(last.is_err(), "the sum");
        assert_eq!(p.iter().map(|x| a.add(x).unwrap()).last().unwrap(), Some(w));
    }

    #[test]
    fn lengths_have_32_bits_and_a_limit() {
        let big: Vec<u8> = (0..1_391_723u32).map(|i| (i * 7 + i / 251) as u8).collect();
        let mut a = Assembler::default();
        let joined = answer_bodies(1, &big)
            .iter()
            .map(|p| a.add(p).unwrap())
            .last()
            .unwrap();
        assert_eq!(joined, Some(big.clone()));
        let set = set_bodies(1, &big).unwrap();
        assert_eq!(set[0][18..22], (PACKED | 0x0015_3c6b).to_be_bytes());
        let mut p = answer_bodies(1, &wire())[0].clone();
        p[19] = 0x20; // over 2,000,000
        assert!(
            Assembler::default()
                .add(&p)
                .unwrap_err()
                .contains("too full")
        );
    }

    #[test]
    fn states_are_read() {
        assert_eq!(session_state(&state_body(0x0b)), Some(STATE_READY));
        let mut other = state_body(2);
        other[15] = 0x2c;
        assert_eq!(session_state(&other), None);
    }
}

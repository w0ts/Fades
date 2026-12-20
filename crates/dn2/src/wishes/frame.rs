// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The framing of the Wishes firmware's `SysEx` channel:
//!
//! ```text
//!     request  F0 00 20 3C 7D 01 <pack7( u16 seq, u8 cmd, args... )> F7
//!     reply    F0 00 20 3C 7D 01 <pack7( u16 seq, u8 cmd | 0x80, u8 status, data... )> F7
//! ```
//!
//! Numbers are big-endian. `pack7`: each group of up to 7 bytes is preceded by one byte holding their top bits (bit 6
//! for the first byte of the group, bit 0 for the seventh); the bytes follow with their top bit cleared.

/// `F0`, Elektron's manufacturer id `00 20 3C`, `7D 01` = dn2-wishes' own channel (`7D 03` is Multitone's).
pub const HEADER: [u8; 6] = [0xF0, 0x00, 0x20, 0x3C, 0x7D, 0x01];
pub const EOX: u8 = 0xF7;

pub fn pack7(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 7 + 1);
    for group in data.chunks(7) {
        let top =
            group.iter().enumerate().fold(
                0u8,
                |t, (k, b)| if b & 0x80 != 0 { t | (0x40 >> k) } else { t },
            );
        out.push(top);
        out.extend(group.iter().map(|b| b & 0x7F));
    }
    out
}

pub fn unpack7(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for group in data.chunks(8) {
        let top = group[0];
        for (k, b) in group[1..].iter().enumerate() {
            out.push((b & 0x7F) | if top & (0x40 >> k) != 0 { 0x80 } else { 0 });
        }
    }
    out
}

/// A whole request message. Private to the crate: only `request::Request`'s allow-listed constructors call it.
pub(crate) fn encode(seq: u16, cmd: u8, args: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(3 + args.len());
    body.extend_from_slice(&seq.to_be_bytes());
    body.push(cmd);
    body.extend_from_slice(args);
    let mut msg = HEADER.to_vec();
    msg.extend(pack7(&body));
    msg.push(EOX);
    msg
}

/// One of the unit's replies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub seq: u16,
    /// The command it answers (the reply's byte with bit 7 cleared).
    pub cmd: u8,
    pub status: u8,
    pub data: Vec<u8>,
}

/// Decodes `F0 .. F7` (or the bytes between: some MIDI layers strip the status bytes). `None`: not one of our
/// replies (another channel's `SysEx`, a request echo, a damaged message).
pub fn decode_reply(msg: &[u8]) -> Option<Reply> {
    let inner = msg.strip_prefix(&HEADER[..1]).unwrap_or(msg);
    let inner = inner.strip_suffix(&[EOX]).unwrap_or(inner);
    let body = inner.strip_prefix(&HEADER[1..])?;
    if body.iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    let d = unpack7(body);
    if d.len() < 4 || d[2] & 0x80 == 0 {
        return None;
    }
    Some(Reply {
        seq: u16::from_be_bytes([d[0], d[1]]),
        cmd: d[2] & 0x7F,
        status: d[3],
        data: d[4..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack7_matches_the_python_client() {
        // dn2-wishes travel.pack7(bytes([0, 1, 0x80, 0xff, 0x7f, 0x81, 2, 3, 0xff]))
        let src = [0u8, 1, 0x80, 0xff, 0x7f, 0x81, 2, 3, 0xff];
        let packed = [
            0x1a, 0x00, 0x01, 0x00, 0x7f, 0x7f, 0x01, 0x02, 0x20, 0x03, 0x7f,
        ];
        assert_eq!(pack7(&src), packed);
        assert_eq!(unpack7(&packed), src);
    }

    #[test]
    fn pack7_round_trips_every_length_and_byte() {
        for n in 0..40usize {
            let src: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            let p = pack7(&src);
            assert!(p.iter().all(|b| b & 0x80 == 0), "n {n}");
            assert_eq!(unpack7(&p), src, "n {n}");
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(unpack7(&pack7(&all)), all);
    }

    #[test]
    fn requests_have_the_python_clients_bytes() {
        // travel.request(0x702, 1, b"") and travel.request(0x701, 13, h0 h1 offset 0)
        assert_eq!(
            encode(0x0702, 1, &[]),
            [
                0xf0, 0x00, 0x20, 0x3c, 0x7d, 0x01, 0x00, 0x07, 0x02, 0x01, 0xf7
            ]
        );
        let args = [0x70, 0x87, 0x26, 0xe7, 0xea, 0x37, 0x46, 0x03, 0x00, 0x00];
        let want = [
            0xf0, 0x00, 0x20, 0x3c, 0x7d, 0x01, 0x05, 0x07, 0x01, 0x0d, 0x70, 0x07, 0x26, 0x67,
            0x40, 0x6a, 0x37, 0x46, 0x03, 0x00, 0x00, 0xf7,
        ];
        assert_eq!(encode(0x0701, 13, &args), want);
    }

    #[test]
    fn replies_decode_and_foreign_sysex_does_not() {
        let mut body = vec![0x07, 0x01, 0x8d, 0x00, 0x00, 0x04, 0x00, 0x00, 0xde, 0xad];
        let mut msg = HEADER.to_vec();
        msg.extend(pack7(&body));
        msg.push(EOX);
        let r = decode_reply(&msg).unwrap();
        assert_eq!(
            (r.seq, r.cmd, r.status, r.data.as_slice()),
            (0x0701, 13, 0, &[0, 4, 0, 0, 0xde, 0xad][..])
        );
        // the same without F0 / F7 (a layer that strips them)
        assert_eq!(decode_reply(&msg[1..msg.len() - 1]), Some(r));
        // a request (bit 7 of the command clear), another channel (7D 03), a data byte over 0x7F
        body[2] = 13;
        let mut req = HEADER.to_vec();
        req.extend(pack7(&body));
        req.push(EOX);
        assert_eq!(decode_reply(&req), None);
        let mut mt = msg.clone();
        mt[5] = 0x03;
        assert_eq!(decode_reply(&mt), None);
        let mut bad = msg.clone();
        bad[8] = 0x81;
        assert_eq!(decode_reply(&bad), None);
    }
}

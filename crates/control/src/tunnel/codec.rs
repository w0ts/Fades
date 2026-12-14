//! The tunnel's framing: `SysEx` frames, 7-bit packing, chunking and joining
//! (tunnel protocol v1). The bridge box's firmware has the same codec in C;
//! both check `vectors.txt`.

use std::collections::HashMap;

pub const VERSION: u8 = 0x01;
const MAGIC: [u8; 4] = [0xF0, 0x7D, 0x46, 0x54];
pub const HEADER_LEN: usize = 9;
pub const FLAG_MORE: u8 = 0x01;
pub const PARTS_MAX: usize = 128;
/// Payload bytes per frame from the box.
pub const FRAME_MAX_UP: usize = 256;

/// A frame's header after the magic and version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub kind: u8,
    pub device: u8,
    pub part: u8,
    pub flags: u8,
}

#[must_use]
pub fn packed_len(len: usize) -> usize {
    len + len.div_ceil(7)
}

/// Each group of up to 7 bytes becomes a byte of their top bits (bit `i`
/// for byte `i`), then the bytes without their top bit.
#[must_use]
pub fn pack(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(packed_len(data.len()));
    for group in data.chunks(7) {
        let top = group
            .iter()
            .enumerate()
            .fold(0u8, |top, (i, b)| top | ((b >> 7) << i));
        out.push(top);
        out.extend(group.iter().map(|b| b & 0x7F));
    }
    out
}

/// The bytes `packed` holds, or `None` when it is malformed: a byte with
/// its top bit set, or a last group of only its top-bits byte.
#[must_use]
pub fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    if packed.len() % 8 == 1 || packed.iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    let mut out = Vec::with_capacity(packed.len());
    for group in packed.chunks(8) {
        let top = group[0];
        out.extend(
            group[1..]
                .iter()
                .enumerate()
                .map(|(i, b)| b | (((top >> i) & 1) << 7)),
        );
    }
    Some(out)
}

/// One whole frame carrying `payload`.
#[must_use]
pub fn frame(header: Header, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + packed_len(payload.len()) + 1);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&[
        VERSION,
        header.kind & 0x7F,
        header.device & 0x7F,
        header.part & 0x7F,
        header.flags & 0x7F,
    ]);
    out.extend(pack(payload));
    out.push(0xF7);
    out
}

/// The header and payload of a whole frame (F0 .. F7), or `None` when it is
/// not a tunnel frame of this version or is malformed.
#[must_use]
pub fn parse(frame: &[u8]) -> Option<(Header, Vec<u8>)> {
    if frame.len() < HEADER_LEN + 1 || frame[..4] != MAGIC || frame[4] != VERSION {
        return None;
    }
    let (&last, body) = frame.split_last()?;
    if last != 0xF7 || frame[5..HEADER_LEN].iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    let header = Header {
        kind: frame[5],
        device: frame[6],
        part: frame[7],
        flags: frame[8],
    };
    Some((header, unpack(&body[HEADER_LEN..])?))
}

/// The frames of one message, `frame_max` payload bytes each at most; empty
/// when the message needs more than [`PARTS_MAX`] frames.
#[must_use]
pub fn frames(kind: u8, device: u8, payload: &[u8], frame_max: usize) -> Vec<Vec<u8>> {
    let frame_max = frame_max.max(1);
    let count = payload.len().div_ceil(frame_max).max(1);
    if count > PARTS_MAX {
        return Vec::new();
    }
    (0..count)
        .map(|part| {
            let start = part * frame_max;
            let end = (start + frame_max).min(payload.len());
            let flags = if part + 1 < count { FLAG_MORE } else { 0 };
            let part = u8::try_from(part).unwrap_or(u8::MAX);
            frame(
                Header {
                    kind,
                    device,
                    part,
                    flags,
                },
                &payload[start..end],
            )
        })
        .collect()
}

/// Gathers whole `SysEx` messages out of a MIDI byte stream, however the
/// system splits it. Real-time bytes inside a `SysEx` are skipped; another
/// status byte ends it unfinished.
#[derive(Debug, Default)]
pub struct SysexReader {
    buf: Vec<u8>,
    inside: bool,
}

/// The largest `SysEx` kept; longer ones are dropped whole.
const SYSEX_MAX: usize = HEADER_LEN + 1 + 2 * FRAME_MAX_UP + 64;

impl SysexReader {
    /// The `SysEx` messages `bytes` completes.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut whole = Vec::new();
        for &b in bytes {
            match b {
                0xF8.. => {}
                0xF0 => {
                    self.buf.clear();
                    self.buf.push(b);
                    self.inside = true;
                }
                0xF7 if self.inside => {
                    self.buf.push(b);
                    self.inside = false;
                    if self.buf.len() <= SYSEX_MAX {
                        whole.push(std::mem::take(&mut self.buf));
                    }
                }
                0x80.. => self.inside = false,
                _ if self.inside && self.buf.len() <= SYSEX_MAX => self.buf.push(b),
                _ => {}
            }
        }
        whole
    }
}

/// What joining a frame gave.
#[derive(Debug, PartialEq, Eq)]
pub enum Joined {
    /// More parts are to come.
    Pending,
    /// A whole message: its kind, device and payload.
    Done(u8, u8, Vec<u8>),
    /// A part was missing: the message was dropped.
    Dropped,
    /// A later part with no message being joined.
    Ignored,
}

/// Joins the parts of messages, per (device, kind).
#[derive(Debug, Default)]
pub struct Joiner {
    partial: HashMap<(u8, u8), (u8, Vec<u8>)>,
}

impl Joiner {
    pub fn push(&mut self, header: Header, payload: Vec<u8>) -> Joined {
        let key = (header.device, header.kind);
        if header.part == 0 {
            self.partial.insert(key, (0, Vec::new()));
        }
        let Some((next, mut joined)) = self.partial.remove(&key) else {
            return Joined::Ignored;
        };
        if header.part != next {
            return Joined::Dropped;
        }
        joined.extend(payload);
        if header.flags & FLAG_MORE == 0 {
            return Joined::Done(header.kind, header.device, joined);
        }
        if usize::from(next) + 1 >= PARTS_MAX {
            return Joined::Dropped;
        }
        self.partial.insert(key, (next + 1, joined));
        Joined::Pending
    }

    /// Forgets every message being joined (the box started again).
    pub fn clear(&mut self) {
        self.partial.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTORS: &str = include_str!("vectors.txt");

    fn hex(text: &str) -> Vec<u8> {
        if text == "-" {
            return Vec::new();
        }
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
            .collect()
    }

    fn byte(text: &str) -> u8 {
        u8::from_str_radix(text, 16).expect("hex byte")
    }

    fn check_chunks(f: &[&str]) {
        let (kind, device) = (byte(f[1]), byte(f[2]));
        let frame_max: usize = f[3].parse().expect("frame_max");
        let payload = hex(f[4]);
        let expected: Vec<Vec<u8>> = f[5..].iter().map(|t| hex(t)).collect();
        assert_eq!(frames(kind, device, &payload, frame_max), expected);
        let mut joiner = Joiner::default();
        let mut last = Joined::Ignored;
        for frame in &expected {
            let (header, part) = parse(frame).expect("frame parses");
            last = joiner.push(header, part);
        }
        assert_eq!(last, Joined::Done(kind, device, payload));
    }

    #[test]
    fn the_shared_vectors_hold() {
        let mut checked = 0;
        for line in VECTORS.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            match f.as_slice() {
                [] => continue,
                [first, ..] if first.starts_with('#') => continue,
                ["pack", raw, packed] => {
                    assert_eq!(pack(&hex(raw)), hex(packed), "{line}");
                    assert_eq!(unpack(&hex(packed)), Some(hex(raw)), "{line}");
                }
                ["frame", kind, device, part, flags, payload, whole] => {
                    let header = Header {
                        kind: byte(kind),
                        device: byte(device),
                        part: byte(part),
                        flags: byte(flags),
                    };
                    assert_eq!(frame(header, &hex(payload)), hex(whole), "{line}");
                    assert_eq!(parse(&hex(whole)), Some((header, hex(payload))), "{line}");
                }
                ["chunks", ..] => check_chunks(&f),
                ["bad", whole] => assert_eq!(parse(&hex(whole)), None, "{line}"),
                ["unpack_bad", packed] => assert_eq!(unpack(&hex(packed)), None, "{line}"),
                _ => panic!("unknown vector line: {line}"),
            }
            checked += 1;
        }
        assert!(checked >= 25, "only {checked} vectors");
    }

    #[test]
    fn packing_round_trips_every_length() {
        let data: Vec<u8> = (0..300u32).map(|i| (i * 37 + 11) as u8).collect();
        for len in 0..=data.len() {
            let packed = pack(&data[..len]);
            assert_eq!(packed.len(), packed_len(len));
            assert!(packed.iter().all(|b| b & 0x80 == 0));
            assert_eq!(unpack(&packed).as_deref(), Some(&data[..len]));
        }
    }

    #[test]
    fn the_reader_takes_sysex_split_anywhere() {
        let whole = frame(
            Header {
                kind: 0x04,
                device: 1,
                part: 0,
                flags: 0,
            },
            &[1, 2, 0x80],
        );
        let mut reader = SysexReader::default();
        assert_eq!(reader.push(&[0x90, 0x40, 0x7F]), Vec::<Vec<u8>>::new());
        let mut got = Vec::new();
        for (i, b) in whole.iter().enumerate() {
            if i == 3 {
                got.extend(reader.push(&[0xF8]));
            }
            got.extend(reader.push(&[*b]));
        }
        assert_eq!(got, vec![whole]);
        assert_eq!(
            reader.push(&[0xF0, 0x01, 0x90, 0xF7]),
            Vec::<Vec<u8>>::new()
        );
    }

    #[test]
    fn a_missing_part_drops_the_message() {
        let mut joiner = Joiner::default();
        let h = |part, flags| Header {
            kind: 0x02,
            device: 3,
            part,
            flags,
        };
        assert_eq!(joiner.push(h(0, FLAG_MORE), vec![1]), Joined::Pending);
        assert_eq!(joiner.push(h(2, 0), vec![2]), Joined::Dropped);
        assert_eq!(joiner.push(h(1, 0), vec![2]), Joined::Ignored);
        // other devices' parts may come between
        assert_eq!(joiner.push(h(0, FLAG_MORE), vec![1]), Joined::Pending);
        let other = Header {
            device: 4,
            ..h(0, 0)
        };
        assert_eq!(joiner.push(other, vec![9]), Joined::Done(0x02, 4, vec![9]));
        assert_eq!(
            joiner.push(h(1, 0), vec![2]),
            Joined::Done(0x02, 3, vec![1, 2])
        );
    }

    #[test]
    fn a_message_too_long_for_128_frames_gives_none() {
        assert_eq!(frames(0x42, 1, &[0; 129], 1), Vec::<Vec<u8>>::new());
        assert_eq!(frames(0x42, 1, &[0; 128], 1).len(), 128);
        assert_eq!(frames(0x41, 0, &[], 256).len(), 1);
    }
}

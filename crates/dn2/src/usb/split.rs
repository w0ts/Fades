// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Cutting the EP 0x82 stream into messages.
//!
//! The box writes its messages into a 1,024-byte stream buffer and flushes it as one IN transfer:
//! one transfer may hold several whole messages, and a message may continue in the next transfer. Every message has
//! the firmware's 28-byte header: `[0]` channel (`e0` / `e1`), `[1..4]` = `02 00 00`, u16 BE at `[22..24]` = the piece
//! length, data from 28. So its length is `28 + piece length` (e0 parameter message: 28 + 6 = 34; e1 answer: 28 + piece).
//! Bytes that cannot start a message are skipped and counted (a resync), never guessed into a message.

/// The firmware's message header (async header 14 + piece/message header 14).
pub const HEADER_LEN: usize = 28;
/// The firmware's IN stream buffer: no piece can be longer.
pub const MAX_PIECE: usize = 1024;
const START: [u8; 3] = [0x02, 0x00, 0x00];

/// True when `b` begins with a message start (`e0 02 00 00` or `e1 02 00 00`).
pub fn is_start(b: &[u8]) -> bool {
    b.len() >= 4 && matches!(b[0], 0xe0 | 0xe1) && b[1..4] == START
}

/// `b` (shorter than 4 bytes) could still become a message start when more bytes arrive.
fn could_start(b: &[u8]) -> bool {
    !b.is_empty() && matches!(b[0], 0xe0 | 0xe1) && b[1..] == START[..b.len() - 1]
}

/// Length of the message starting at `b[0]`; `None` until its header (24 bytes) is there.
pub fn message_len(b: &[u8]) -> Option<usize> {
    if b.len() < 24 {
        return None;
    }
    Some(HEADER_LEN + u16::from_be_bytes([b[22], b[23]]) as usize)
}

/// Keeps the tail of a message cut by a transfer boundary until the rest arrives.
#[derive(Debug, Default)]
pub struct Splitter {
    carry: Vec<u8>,
    /// Bytes dropped because they could not start a message.
    pub skipped: u64,
    pub messages: u64,
}

impl Splitter {
    /// Feed one IN transfer; every complete message is handed to `out` in order.
    pub fn push(&mut self, data: &[u8], out: &mut dyn FnMut(Vec<u8>)) {
        self.carry.extend_from_slice(data);
        let mut pos = 0;
        while pos < self.carry.len() {
            let rest = &self.carry[pos..];
            if rest.len() < 4 {
                if could_start(rest) {
                    break;
                }
                pos += 1;
                self.skipped += 1;
                continue;
            }
            if !is_start(rest) {
                pos += 1;
                self.skipped += 1;
                continue;
            }
            let Some(len) = message_len(rest) else { break };
            if len > HEADER_LEN + MAX_PIECE {
                pos += 1;
                self.skipped += 1;
                continue;
            }
            if rest.len() < len {
                break;
            }
            out(rest[..len].to_vec());
            self.messages += 1;
            pos += len;
        }
        self.carry.drain(..pos);
    }

    /// Bytes waiting for the rest of their message.
    pub fn carried(&self) -> usize {
        self.carry.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    /// A knob message, as the 34-byte body.
    fn knob(v: u8) -> Vec<u8> {
        let mut m = hex(
            "e0 02 00 00 00 01 ff ff ff ff 00 00 00 00 30 05 00 00 00 00 00 06 00 06 00 76 00 00 00 02 01 02 67 0a",
        );
        m[32] = v;
        m
    }

    /// An `e1` answer piece of `n` data bytes, as measured over USB (dir 00, bytes 6..10 = 00 00 00 01).
    fn answer(n: usize) -> Vec<u8> {
        let mut m = hex("e1 02 00 00 00 05 00 00 00 01 00 00 00 00 21 0e 00 00 80 00");
        m.extend_from_slice(&(n as u16).to_be_bytes());
        m.extend_from_slice(&(n as u16).to_be_bytes());
        m.extend_from_slice(&[0x12, 0x34, 0, 0]);
        m.extend((0..n).map(|i| i as u8));
        m
    }

    fn split_all(transfers: &[Vec<u8>]) -> (Vec<Vec<u8>>, Splitter) {
        let mut s = Splitter::default();
        let mut got = Vec::new();
        for t in transfers {
            s.push(t, &mut |m| got.push(m));
        }
        (got, s)
    }

    #[test]
    fn lengths_follow_the_firmware_header() {
        assert_eq!(message_len(&knob(1)), Some(34));
        assert_eq!(message_len(&answer(838)), Some(28 + 838));
        assert_eq!(message_len(&knob(1)[..23]), None);
    }

    #[test]
    fn several_messages_in_one_transfer() {
        let mut t = knob(1);
        t.extend(answer(40));
        t.extend(knob(2));
        let (got, s) = split_all(&[t]);
        assert_eq!(got, vec![knob(1), answer(40), knob(2)]);
        assert_eq!((s.skipped, s.carried(), s.messages), (0, 0, 3));
    }

    #[test]
    fn a_message_across_transfers() {
        let mut all = knob(7);
        all.extend(answer(850));
        all.extend(knob(8));
        // cut inside the answer's header, inside its data, and inside the last knob
        let cuts = [20usize, 34 + 10, 34 + 500, all.len() - 5];
        let mut transfers = Vec::new();
        let mut last = 0;
        for c in cuts {
            transfers.push(all[last..c].to_vec());
            last = c;
        }
        transfers.push(all[last..].to_vec());
        let (got, s) = split_all(&transfers);
        assert_eq!(got, vec![knob(7), answer(850), knob(8)]);
        assert_eq!((s.skipped, s.carried()), (0, 0));
    }

    #[test]
    fn a_start_cut_after_one_byte_waits() {
        let all = knob(3);
        let (got, s) = split_all(&[all[..1].to_vec(), all[1..3].to_vec(), all[3..].to_vec()]);
        assert_eq!(got, vec![knob(3)]);
        assert_eq!(s.skipped, 0);
    }

    #[test]
    fn junk_is_skipped_and_counted() {
        // the first IN of a session is empty; padding or unknown bytes must not swallow the next message
        let mut t = vec![0u8; 6];
        t.extend(knob(4));
        t.extend([0x00, 0xfe, 0xfd, 0xfc]); // an echo answer is not framed
        t.extend(knob(5));
        let (got, s) = split_all(&[Vec::new(), t]);
        assert_eq!(got, vec![knob(4), knob(5)]);
        assert_eq!(s.skipped, 10);
    }

    #[test]
    fn an_impossible_length_is_not_waited_for() {
        let mut bad = answer(10);
        bad[22..24].copy_from_slice(&0xffffu16.to_be_bytes());
        bad.truncate(28);
        let mut t = bad;
        t.extend(knob(6));
        let (got, s) = split_all(&[t]);
        assert_eq!(got, vec![knob(6)]);
        assert_eq!(s.skipped, 28);
    }
}

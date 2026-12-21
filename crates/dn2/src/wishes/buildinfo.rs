// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! What a Wishes box is running: one BUILDINFO question on Wishes' `SysEx`
//! channel, asked once the box is known to run Wishes. It reads only.
//! Its answer says the OS version, the build's label and version, and
//! whether the firmware sends its own data with a project copy and takes
//! it back at a load (capability bit 15). No answer = none of that is
//! known, and the firmware's data is never sent back.

use std::time::{Duration, Instant};

use super::frame::{self, Reply};

pub const CMD_BUILDINFO: u8 = 33;
/// Capability bit 15: a project's copy carries the firmware's own data
/// behind the image, and a load takes it back.
pub const CAP_RECALL: u32 = 0x8000;
/// The question's own sequence number (the Wishes detection uses 0x5C00).
const SEQ: u16 = 0x5D00;
/// How long the answer is waited for.
pub const WAIT: Duration = Duration::from_millis(1500);

/// The answer, as far as Fades needs it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildInfo {
    /// The box's OS version, e.g. "1.12".
    pub os: String,
    pub capabilities: u32,
    /// The build's label, e.g. "remoteui-6".
    pub label: String,
    /// The firmware's own version, when the build says it.
    pub version: String,
}

impl BuildInfo {
    /// The firmware takes its own data back with a project.
    pub fn takes_trailers(&self) -> bool {
        self.capabilities & CAP_RECALL != 0
    }

    pub fn decode(reply: &Reply) -> Option<Self> {
        let d = &reply.data;
        if reply.cmd != CMD_BUILDINFO || reply.status != 0 || !d.starts_with(b"DTB1") {
            return None;
        }
        let caps = d.get(8..12)?;
        let text = |r: std::ops::Range<usize>| {
            d.get(r).map_or_else(String::new, |b| {
                let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
                String::from_utf8_lossy(&b[..end]).trim().to_string()
            })
        };
        Some(Self {
            os: format!("{:x}.{:02x}", d[6], d[7]),
            capabilities: u32::from_be_bytes([caps[0], caps[1], caps[2], caps[3]]),
            label: text(16..32),
            version: text(37..45),
        })
    }
}

/// Asks once and waits for the answer.
#[derive(Debug, Clone, Default)]
pub struct BuildInfoAsk {
    sent_at: Option<Instant>,
    /// The answer came, or the wait is over.
    done: bool,
    info: Option<BuildInfo>,
}

impl BuildInfoAsk {
    /// The answer came, or nothing came in time.
    pub fn done(&self) -> bool {
        self.done
    }

    /// The answer, once it came (`None` also while waiting).
    pub fn info(&self) -> Option<&BuildInfo> {
        self.info.as_ref()
    }

    /// The question to send now (the first call), or nothing.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.done {
            return None;
        }
        match self.sent_at {
            None => {
                self.sent_at = Some(now);
                Some(frame::encode(SEQ, CMD_BUILDINFO, &[]))
            }
            Some(at) => {
                if now - at >= WAIT {
                    self.done = true;
                }
                None
            }
        }
    }

    pub fn on_reply(&mut self, reply: &Reply) {
        if !self.done && self.sent_at.is_some() && reply.seq == SEQ && reply.cmd == CMD_BUILDINFO {
            self.info = BuildInfo::decode(reply);
            self.done = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(caps: u32) -> Vec<u8> {
        let mut d = [&b"DTB1\x00\x01\x01\x12"[..], &caps.to_be_bytes(), &[0; 4]].concat();
        d.extend(b"remoteui-6\0\0\0\0\0\0");
        d.extend([0; 5]);
        d.extend(b"2.0\0\0\0\0\0");
        d
    }

    fn reply(seq: u16, status: u8, data: Vec<u8>) -> Reply {
        Reply {
            seq,
            cmd: CMD_BUILDINFO,
            status,
            data,
        }
    }

    #[test]
    fn the_question_is_command_33_without_arguments() {
        let mut a = BuildInfoAsk::default();
        let q = a.tick(Instant::now()).unwrap();
        assert_eq!(frame::unpack7(&q[6..q.len() - 1]), [0x5d, 0x00, 33]);
        assert!(a.tick(Instant::now()).is_none(), "once");
    }

    #[test]
    fn only_bit_15_makes_the_firmware_s_data_go_back() {
        let d = |caps| BuildInfo::decode(&reply(SEQ, 0, info(caps))).unwrap();
        assert!(d(0xffff).takes_trailers());
        assert!(!d(0x7fff).takes_trailers());
        let b = d(0x8000);
        assert_eq!(
            (b.os.as_str(), b.label.as_str(), b.version.as_str()),
            ("1.12", "remoteui-6", "2.0")
        );
        assert!(
            BuildInfo::decode(&reply(SEQ, 2, info(0x8000))).is_none(),
            "status"
        );
        assert!(BuildInfo::decode(&reply(SEQ, 0, info(0x8000)[..11].to_vec())).is_none());
        let other = [&b"XXXX"[..], &info(0x8000)[4..]].concat();
        assert!(BuildInfo::decode(&reply(SEQ, 0, other)).is_none());
        let short = BuildInfo::decode(&reply(SEQ, 0, info(0)[..12].to_vec())).unwrap();
        assert_eq!(short.label, "", "an older build's shorter answer");
    }

    #[test]
    fn silence_is_known_after_the_wait_and_others_answers_do_not_count() {
        let t = Instant::now();
        let mut a = BuildInfoAsk::default();
        a.on_reply(&reply(SEQ, 0, info(0x8000)));
        assert!(!a.done(), "nothing asked yet");
        a.tick(t);
        a.on_reply(&reply(0x5C00, 0, info(0x8000)));
        assert!(!a.done());
        a.tick(t + WAIT);
        assert!(a.done() && a.info().is_none());
        let mut a = BuildInfoAsk::default();
        a.tick(t);
        a.on_reply(&reply(SEQ, 0, info(0x8000)));
        assert!(a.done() && a.info().unwrap().takes_trailers());
    }
}

//! Tests of the host link against a fake Digitone (it answers live
//! control's framed requests) and a fake Launchpad (it answers the
//! Programmer mode messages).

use fades_dn2::wishes::frame::{EOX, HEADER, pack7, unpack7};

use super::{Host, Out, PadPort, Session};
use crate::live::NOTES;
use crate::live::types::{CMD_LIVE, CMD_PLAY, CMD_TRACK};
use crate::lpx::{Model, find};
use crate::prefs::Prefs;

mod dn2;
mod e2e;
mod pad;

/// The Launchpad X.
pub(super) fn x() -> &'static Model {
    find("Launchpad X").expect("the X is a model")
}

/// A frame from the Digitone: header, pack7(u16 seq, cmd byte, status,
/// data), F7.
pub(super) fn frame(seq: u16, cmd_byte: u8, status: u8, data: &[u8]) -> Vec<u8> {
    let mut body = seq.to_be_bytes().to_vec();
    body.extend_from_slice(&[cmd_byte, status]);
    body.extend_from_slice(data);
    let mut f = HEADER.to_vec();
    f.extend(pack7(&body));
    f.push(EOX);
    f
}

/// A request's body: u16 seq, cmd, arguments.
pub(super) fn body(msg: &[u8]) -> Vec<u8> {
    assert!(msg.len() >= 8 && msg[..6] == HEADER && msg[msg.len() - 1] == EOX);
    unpack7(&msg[6..msg.len() - 1])
}

/// A fake Digitone: the LIVE ON bits it holds (all hosts'), and the
/// requests it got.
#[derive(Debug, Default)]
pub(super) struct FakeDn2 {
    pub(super) push: u8,
    /// Every request's body, in order.
    pub(super) got: Vec<Vec<u8>>,
}

impl FakeDn2 {
    /// Its answer to a request: LIVE (STATUS with the bits held, ON and
    /// OFF taken), PLAY and TRACK answered 0, anything else unanswered.
    fn answer(&mut self, msg: &[u8]) -> Option<Vec<u8>> {
        let b = body(msg);
        self.got.push(b.clone());
        let seq = u16::from_be_bytes([b[0], b[1]]);
        let cmd = b[2];
        match cmd {
            CMD_LIVE => {
                match b[3] {
                    0 => {
                        let mut st = vec![0u8; 31];
                        st[1] = self.push;
                        st[2] = 10;
                        return Some(frame(seq, cmd | 0x80, 0, &st));
                    }
                    1 => self.push = b[4],
                    2 => self.push = 0,
                    _ => {}
                }
                Some(frame(seq, cmd | 0x80, 0, &[]))
            }
            CMD_PLAY | CMD_TRACK => Some(frame(seq, cmd | 0x80, 0, &[])),
            _ => None,
        }
    }
}

/// The host, the fake Digitone, and what went to the Launchpad and the
/// host's deck.
pub(super) struct Rig {
    pub(super) host: Host,
    pub(super) dn2: FakeDn2,
    pub(super) pad: Vec<(PadPort, Vec<u8>)>,
    pub(super) sessions: Vec<Session>,
}

impl Rig {
    pub(super) fn new() -> Self {
        Self {
            host: Host::new(x(), Prefs::default()),
            dn2: FakeDn2::default(),
            pad: Vec::new(),
            sessions: Vec::new(),
        }
    }

    /// What came out: the Digitone answers its requests at once.
    pub(super) fn take(&mut self, out: Out, t: u32) {
        for m in &out.dn2 {
            if let Some(reply) = self.dn2.answer(m) {
                self.host.from_dn2(&reply, t);
            }
        }
        self.pad.extend(out.pad);
        self.sessions.extend(out.session);
    }

    pub(super) fn pump(&mut self, t: u32) {
        let out = self.host.pump(t);
        self.take(out, t);
    }

    /// Requests of `cmd` since request number `from`.
    pub(super) fn sent(&self, from: usize, cmd: u8) -> usize {
        self.dn2.got[from..].iter().filter(|b| b[2] == cmd).count()
    }

    /// The last request of `cmd`: its arguments.
    pub(super) fn last(&self, cmd: u8) -> Option<Vec<u8>> {
        self.dn2
            .got
            .iter()
            .rev()
            .find(|b| b[2] == cmd)
            .map(|b| b[3..].to_vec())
    }

    /// Live control up at `t` (LIVE STATUS, then LIVE ON).
    pub(super) fn go_live(&mut self, t: u32) {
        self.pump(t);
        self.pump(t + 10);
        assert!(self.host.live().is_live());
        assert_eq!(self.last(CMD_LIVE), Some(vec![1, self.dn2.push]));
        assert_ne!(self.dn2.push & NOTES, 0);
    }
}

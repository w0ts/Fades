//! Tests of the live-control client: what it sends and when, how the
//! Digitone's answers move it, the note push, the request rates, and the
//! rules for sharing one Digitone with other hosts.

use fades_dn2::wishes::frame::{EOX, HEADER, pack7, unpack7};

use super::client::NOTES;
use super::types::CMD_LIVE;
use super::{Input, Live};

mod connect;
mod hosts;
mod mixer;
mod patterns;
mod rate;
mod sim;
mod status;
mod steps;
mod track;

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

/// What a request says: u16 seq, cmd, arguments.
pub(super) fn body(msg: &[u8]) -> Vec<u8> {
    assert!(msg.len() >= 8 && msg[..6] == HEADER && msg[msg.len() - 1] == EOX);
    unpack7(&msg[6..msg.len() - 1])
}

/// The request's cmd and arguments (without the number).
pub(super) fn cmd_args(msg: &[u8]) -> Vec<u8> {
    body(msg)[2..].to_vec()
}

/// A reply with data to request number `seq`; it must be read as a reply.
pub(super) fn reply_to(d: &mut Live, seq: u16, cmd: u8, status: u8, data: &[u8]) {
    assert_eq!(d.input(&frame(seq, cmd | 0x80, status, data)), Input::Reply);
}

/// A reply with no data to the last request.
pub(super) fn reply(d: &mut Live, cmd: u8, status: u8) {
    let seq = d.seq;
    reply_to(d, seq, cmd, status, &[]);
}

/// A LIVE STATUS's data: `len` bytes, protocol, the LIVE ON bits held.
pub(super) fn status_bytes(proto: u8, push: u8, len: usize) -> Vec<u8> {
    let mut st = vec![0u8; len.max(31)];
    st.truncate(len);
    st[0] = proto;
    st[1] = push;
    st[2] = 10;
    st
}

/// The client brought up at `t`: LIVE STATUS (no bits held), then LIVE ON.
pub(super) fn live(t: u32) -> Live {
    let mut d = Live::new();
    let ask = d.poll(t).expect("the first ask");
    assert_eq!(cmd_args(&ask), [CMD_LIVE, 0]);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(0, 0, 31));
    assert!(!d.is_live());
    let on = d.poll(t).expect("LIVE ON");
    assert_eq!(cmd_args(&on), [CMD_LIVE, 1, NOTES]);
    reply(&mut d, CMD_LIVE, 0);
    assert!(d.is_live());
    d
}

/// A LIVE STATUS asked by the poll at `t` (when it sends one) and answered
/// with `st`.
pub(super) fn status_at(d: &mut Live, t: u32, st: &[u8]) {
    let _ = d.poll(t);
    let seq = d.seq;
    reply_to(d, seq, CMD_LIVE, 0, st);
}

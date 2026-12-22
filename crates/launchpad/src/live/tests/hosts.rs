//! Sharing one Digitone with other hosts: this client's numbers, and the
//! LIVE ON bits that are one set for all of them.

use super::super::types::{CMD_LIVE, CMD_MIXER, CMD_TRACK, KEEPALIVE_MS, State};
use super::super::{Input, Live, NOTES};
use super::{cmd_args, frame, live, reply, reply_to, status_bytes};

/// Another host's bits: the cue pair and the app.
const CUE_PAIR: u8 = 0x20;
const APP: u8 = 0x10;

#[test]
fn replies_to_other_hosts_numbers_are_ignored() {
    let mut d = live(0);
    let _ = d.track_read(10);
    for other in [0x5B00u16, 0x5A10, 0x7B00, 0x0001, 0x7000, 0x5FFF] {
        let f = frame(other, CMD_TRACK | 0x80, 0, &[5]);
        assert_eq!(d.input(&f), Input::Ignored, "seq {other:#x}");
        let f = frame(other, CMD_LIVE | 0x80, 4, &[]);
        assert_eq!(d.input(&f), Input::Ignored, "seq {other:#x}");
    }
    assert!(d.is_live() && d.take_active().is_none());
    // a status of another host's lease says nothing to this client
    let f = frame(0x5B01, CMD_LIVE | 0x80, 0, &status_bytes(21, CUE_PAIR, 31));
    assert_eq!(d.input(&f), Input::Ignored);
    assert_eq!(d.status().push, 0);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_TRACK, 0, &[5]);
    assert_eq!(d.take_active(), Some(5));
}

#[test]
fn the_push_is_taken_whatever_its_number() {
    let mut d = live(0);
    let f = frame(0x0102, 0xAF, 0, &[0, 0, 0]);
    assert_eq!(d.input(&f), Input::Push(vec![]));
}

#[test]
fn live_on_keeps_the_other_hosts_bits() {
    let mut d = Live::new();
    let ask = d.poll(0).unwrap();
    assert_eq!(cmd_args(&ask), [CMD_LIVE, 0]); // never LIVE ON before a status
    let seq = d.seq;
    reply_to(
        &mut d,
        seq,
        CMD_LIVE,
        0,
        &status_bytes(21, CUE_PAIR | APP, 31),
    );
    let on = d.poll(1).unwrap();
    assert_eq!(cmd_args(&on), [CMD_LIVE, 1, CUE_PAIR | APP | NOTES]);
    let seq = d.seq;
    reply_to(
        &mut d,
        seq,
        CMD_LIVE,
        0,
        &status_bytes(21, CUE_PAIR | APP | NOTES, 31),
    );
    assert!(d.is_live());
}

#[test]
fn a_status_without_this_clients_bit_asks_live_on_again() {
    let mut d = live(0);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(21, NOTES, 31));
    assert!(d.poll(10).is_none());
    // another host's LIVE ON set its own bit only
    let k = d.poll(KEEPALIVE_MS).unwrap();
    assert_eq!(cmd_args(&k), [CMD_LIVE, 0]);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(21, CUE_PAIR, 31));
    assert!(d.is_live()); // live control is on (another host's bit): requests go
    let on = d.poll(KEEPALIVE_MS + 1).unwrap();
    assert_eq!(cmd_args(&on), [CMD_LIVE, 1, CUE_PAIR | NOTES]);
    let seq = d.seq;
    reply_to(
        &mut d,
        seq,
        CMD_LIVE,
        0,
        &status_bytes(21, CUE_PAIR | NOTES, 31),
    );
    assert!(d.poll(KEEPALIVE_MS + 2).is_none()); // once is enough
}

#[test]
fn a_status_older_than_the_last_live_on_does_not_ask_again() {
    let mut d = live(0);
    let k = d.poll(KEEPALIVE_MS).unwrap();
    assert_eq!(cmd_args(&k), [CMD_LIVE, 0]);
    let old = d.seq;
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(21, CUE_PAIR, 31));
    let _ = d.poll(KEEPALIVE_MS + 1).unwrap(); // LIVE ON again
    reply(&mut d, CMD_LIVE, 0);
    reply_to(&mut d, old, CMD_LIVE, 0, &status_bytes(21, CUE_PAIR, 31)); // late, again
    assert!(d.poll(KEEPALIVE_MS + 2).is_none());
}

#[test]
fn a_status_with_no_bit_is_live_control_off() {
    let mut d = live(0);
    let _ = d.poll(KEEPALIVE_MS);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(21, 0, 31));
    assert_eq!(d.state(), State::Asking);
    let on = d.poll(KEEPALIVE_MS + 1).unwrap();
    assert_eq!(cmd_args(&on), [CMD_LIVE, 1, NOTES]);
}

#[test]
fn leaving_keeps_the_other_hosts_bits() {
    let mut d = live(0);
    let seq = d.seq;
    reply_to(
        &mut d,
        seq,
        CMD_LIVE,
        0,
        &status_bytes(21, CUE_PAIR | NOTES, 31),
    );
    let bye = d.end().unwrap();
    assert_eq!(cmd_args(&bye), [CMD_LIVE, 1, CUE_PAIR]);
    assert!(!d.is_live());
    assert!(d.poll(KEEPALIVE_MS * 10).is_none()); // no request flow after it
    assert!(d.track(1, 2).is_none() && d.mixer_read(1).is_none());
    assert!(d.end().is_none());
    d.restart();
    assert!(d.poll(KEEPALIVE_MS * 10).is_some());
}

#[test]
fn leaving_alone_is_live_off() {
    let mut d = live(0);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(21, NOTES, 31));
    assert_eq!(cmd_args(&d.end().unwrap()), [CMD_LIVE, 2]);
}

#[test]
fn leaving_before_live_sends_nothing() {
    let mut d = Live::new();
    let _ = d.poll(0);
    assert!(d.end().is_none());
    assert!(d.poll(10_000).is_none());
}

#[test]
fn a_late_reply_of_another_host_cannot_end_live_control() {
    let mut d = live(0);
    let _ = d.mixer_read(10);
    let f = frame(0x5B02, CMD_MIXER | 0x80, 7, &[]);
    assert_eq!(d.input(&f), Input::Ignored);
    assert!(d.is_live());
}

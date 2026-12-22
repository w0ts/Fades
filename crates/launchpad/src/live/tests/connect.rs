//! Asking for live control, the lease, the keep-alive, the push, noise.

use super::super::seq;
use super::super::types::{
    ASK_MS, CMD_LIVE, CMD_PLAY, CMD_TRACK, IDLE_ASK_MS, KEEPALIVE_MS, NOTES_MAX, Note, PlayOp,
    State,
};
use super::super::{Input, Live, NOTES};
use super::{body, cmd_args, frame, live, reply, reply_to, status_bytes};

#[test]
fn it_asks_the_status_then_live_on_until_answered() {
    let mut d = Live::new();
    assert_eq!(d.state(), State::Down);
    assert!(!d.is_live() && !d.can_play());
    let ask = d.poll(1000).unwrap();
    assert_eq!(cmd_args(&ask), [CMD_LIVE, 0]);
    assert_eq!(d.state(), State::Asking);
    assert!(d.poll(1000 + ASK_MS - 1).is_none());
    let again = d.poll(1000 + ASK_MS).unwrap();
    assert_eq!(cmd_args(&again), [CMD_LIVE, 0]); // nothing answered: asked again
    assert!(d.track(5000, 3).is_none());
    assert!(d.play(5000, 3, PlayOp::On, 60, 100).is_none()); // nothing else until live
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(7, 0, 31));
    assert!(!d.is_live()); // a status is not live control
    assert_eq!(cmd_args(&d.poll(1000 + ASK_MS).unwrap()), [CMD_LIVE, 1, 1]); // LIVE ON at once
    reply(&mut d, CMD_LIVE, 0);
    assert!(d.is_live() && d.can_play());
}

#[test]
fn the_numbers_stay_in_this_clients_range() {
    let mut d = live(1000);
    d.seq = seq::LAST - 1;
    let a = d.track(2000, 1).unwrap();
    assert_eq!(body(&a)[..2], seq::LAST.to_be_bytes());
    let b = d.track(2100, 2).unwrap();
    assert_eq!(body(&b)[..2], seq::FIRST.to_be_bytes()); // wraps inside the range
    assert_eq!(b[6] & 0x40, 0); // the pause bit is never set
    assert_eq!(seq::next(0), seq::FIRST);
    assert_eq!(seq::next(0x5B10), seq::FIRST);
    assert_eq!(seq::next(seq::LAST), seq::FIRST);
    assert_eq!(seq::after(seq::FIRST, seq::LAST), 1);
    assert_eq!(seq::after(0x6005, 0x6003), 2);
    assert!(!seq::is_after(0x6003, 0x6005));
}

#[test]
fn the_keepalive_while_live() {
    let mut d = live(0);
    assert!(d.poll(KEEPALIVE_MS - 1).is_none());
    let k = d.poll(KEEPALIVE_MS).unwrap();
    assert_eq!(cmd_args(&k), [CMD_LIVE, 0]);
    reply(&mut d, CMD_LIVE, 0);
    assert!(d.poll(KEEPALIVE_MS + 100).is_none());
    assert!(d.poll(2 * KEEPALIVE_MS).is_some());
}

#[test]
fn track_and_play_are_requests_and_keep_the_lease() {
    let mut d = live(0);
    assert_eq!(cmd_args(&d.track(3000, 7).unwrap()), [CMD_TRACK, 7]);
    assert!(d.poll(3000 + KEEPALIVE_MS - 1).is_none());
    assert!(d.poll(3000 + KEEPALIVE_MS).is_some());
    assert!(d.track(9000, 16).is_none());
    let p = d.play(9000, 255, PlayOp::On, 60, 100).unwrap();
    assert_eq!(cmd_args(&p), [CMD_PLAY, 255, 1, 60, 100]);
    let p = d.play(9001, 0, PlayOp::Default, 0, 0).unwrap();
    assert_eq!(cmd_args(&p)[1..3], [0, 2]);
    let p = d.play(9002, 15, PlayOp::Off, 255, 0).unwrap();
    assert_eq!(cmd_args(&p)[1..4], [15, 0, 255]);
    let p = d.play(9003, 255, PlayOp::AllOff, 0, 0).unwrap();
    assert_eq!(cmd_args(&p)[2], 3);
    assert!(d.play(9004, 16, PlayOp::On, 60, 100).is_none());
}

#[test]
fn play_refused_by_a_digitone_without_it() {
    let mut d = live(0);
    assert!(d.can_play());
    assert!(d.play(10, 0, PlayOp::On, 60, 100).is_some());
    reply(&mut d, CMD_PLAY, 2);
    assert!(d.is_live() && !d.can_play());
    assert!(d.play(20, 0, PlayOp::On, 60, 100).is_none());
    assert!(d.track(20, 1).is_some());
}

#[test]
fn remote_control_off() {
    let mut d = Live::new();
    let _ = d.poll(0);
    reply(&mut d, CMD_LIVE, 7);
    assert!(d.state() == State::RemoteOff && !d.is_live());
    assert!(d.poll(ASK_MS * 2).is_none()); // not every second now
    assert!(d.poll(IDLE_ASK_MS - 1).is_none());
    let ask = d.poll(IDLE_ASK_MS).unwrap();
    assert_eq!(cmd_args(&ask), [CMD_LIVE, 0]); // the status first: none known yet
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(7, 0, 31));
    assert_eq!(
        cmd_args(&d.poll(IDLE_ASK_MS + 1).unwrap()),
        [CMD_LIVE, 1, 1]
    );
    reply(&mut d, CMD_LIVE, 0);
    assert!(d.is_live());
}

#[test]
fn a_digitone_without_live_control() {
    let mut d = Live::new();
    let _ = d.poll(0);
    reply(&mut d, CMD_LIVE, 2);
    assert!(d.state() == State::NoLive && !d.is_live() && !d.can_play());
    assert!(d.poll(100).is_none());
    assert!(d.poll(IDLE_ASK_MS).is_some()); // it asks again, seldom
}

#[test]
fn the_lease_running_out_asks_live_on_at_once() {
    let mut d = live(0);
    let _ = d.track(100, 2);
    reply(&mut d, CMD_TRACK, 4);
    assert!(d.state() == State::Asking && !d.is_live());
    let on = d.poll(101).unwrap();
    assert_eq!(cmd_args(&on), [CMD_LIVE, 1, 1]); // a status came 100 ms ago: no new one
}

#[test]
fn an_old_status_is_asked_again_before_live_on() {
    let mut d = live(0);
    let _ = d.track(10_000, 2);
    reply(&mut d, CMD_TRACK, 4);
    let ask = d.poll(10_001).unwrap();
    assert_eq!(cmd_args(&ask), [CMD_LIVE, 0]); // the last status is 10 s old
}

#[test]
fn a_stranger_and_noise_are_ignored() {
    let mut d = live(0);
    assert_eq!(d.input(&[0xF0, 0x7E, 0x00, 0xF7]), Input::Ignored);
    assert_eq!(d.input(&[]), Input::Ignored);
    let peek = frame(seq::FIRST, 0x23 | 0x80, 0, &[]); // not a live-control command
    assert_eq!(d.input(&peek), Input::Ignored);
    assert!(d.is_live());
}

fn push_frame(notes: &[Note], lost: u16, status: u8) -> Vec<u8> {
    let mut data = vec![u8::try_from(notes.len()).unwrap()];
    data.extend_from_slice(&lost.to_be_bytes());
    for n in notes {
        data.extend_from_slice(&[n.track, n.step, n.note, n.vel, n.length, n.flags]);
    }
    frame(0x1234, 0xAF, status, &data)
}

fn note(track: u8, step: u8, note: u8, vel: u8, length: u8, flags: u8) -> Note {
    Note {
        track,
        step,
        note,
        vel,
        length,
        flags,
    }
}

#[test]
fn the_note_push() {
    let mut d = live(0);
    let three = [
        note(0, 4, 60, 100, 8, 0),
        note(5, 5, 64, 90, 9, 1),
        note(15, 127, 36, 127, 1, 12),
    ];
    assert_eq!(
        d.input(&push_frame(&three, 7, 0)),
        Input::Push(three.to_vec())
    );
    assert!(d.is_live()); // a push is not a reply
    assert_eq!(d.input(&push_frame(&[], 0, 0)), Input::Push(vec![]));
    let mut full = [Note::default(); NOTES_MAX];
    full[15].note = 99;
    assert_eq!(
        d.input(&push_frame(&full, 0, 0)),
        Input::Push(full.to_vec())
    );
    assert_eq!(d.input(&push_frame(&three, 0, 5)), Input::Ignored); // a status: not a push
    let mut data = vec![2, 0, 0, 0, 0, 60, 100, 8, 0]; // says 2, holds 1
    assert_eq!(d.input(&frame(1, 0xAF, 0, &data)), Input::Ignored);
    data[0] = 17;
    assert_eq!(d.input(&frame(1, 0xAF, 0, &data)), Input::Ignored);
    assert_eq!(d.input(&frame(1, 0xAF, 0, &data[..2])), Input::Ignored);
}

#[test]
fn the_clock_wrapping() {
    let t = 0xFFFF_FC00u32;
    let mut d = live(t);
    assert!(d.poll(t.wrapping_add(KEEPALIVE_MS - 1)).is_none());
    assert!(d.poll(t.wrapping_add(KEEPALIVE_MS)).is_some());
}

#[test]
fn the_digitones_own_counters() {
    let mut d = live(0);
    let st: [u8; 31] = [
        3, 1, 9, 64, 16, 0, 0, 0, 100, 0, 0, 0, 96, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 30, 0, 0, 0,
        7, 1, 2,
    ];
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &st);
    let s = *d.status();
    assert!(s.valid == 1 && s.proto == 3 && s.push == 1 && s.lease == 9);
    assert!(s.made == 100 && s.sent == 96 && s.lost == 4 && s.dropped == 2);
    assert!(s.msgs == 30 && s.waited == 7 && d.is_live());
    let mut big = st.to_vec();
    big[7] = 1;
    big[8] = 0;
    big.extend_from_slice(&[0xFF; 3]);
    reply_to(&mut d, seq, CMD_LIVE, 0, &big); // longer: the first 31 read the same
    assert!(d.status().made == 256 && d.status().lost == 4);
    reply_to(&mut d, seq, CMD_LIVE, 0, &st[..30]); // short: not taken
    assert_eq!(d.status().made, 256);
}

#[test]
fn live_on_carries_only_this_clients_bit_when_none_other_is_held() {
    let mut d = Live::new();
    let _ = d.poll(0);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &status_bytes(21, 0, 31));
    assert_eq!(cmd_args(&d.poll(1).unwrap()), [CMD_LIVE, 1, NOTES]);
}

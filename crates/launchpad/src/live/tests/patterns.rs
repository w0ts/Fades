//! RECORD, PATTERNS, PATTERN, TRANSPORT, CHAIN, LOOP, LENGTH, MESSAGE.

use super::super::Live;
use super::super::types::{
    BANK_PLAYING, CHAIN_MAX, CMD_CHAIN, CMD_LENGTH, CMD_LOOP, CMD_MESSAGE, CMD_PATTERN,
    CMD_PATTERNS, CMD_RECORD, CMD_TRANSPORT, LENGTH_ALL, NO_PATTERN, PATTERN_CUE, PATTERN_JUMP,
    PATTERN_READ, REC_ARMED, REC_GRID, REC_RECORDING, TR_PAUSE, TR_PAUSED, TR_PLAY, TR_STOP,
};
use super::{cmd_args, live, reply_to, status_at, status_bytes};

#[test]
fn record() {
    let mut d = live(0);
    assert_eq!(cmd_args(&d.record(10, 1).unwrap()), [CMD_RECORD, 1]);
    assert_eq!(cmd_args(&d.record(11, 0).unwrap()), [CMD_RECORD, 0]);
    assert_eq!(cmd_args(&d.record(12, 255).unwrap()), [CMD_RECORD, 255]);
    assert!(d.record(13, 2).is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_RECORD, 6, &[]); // GRID or STEP RECORDING is on
    assert!(d.record_ok && d.record_busy == 1 && d.is_live());
    reply_to(&mut d, s, CMD_RECORD, 0, &[1]);
    assert!(d.record_ok && d.record_busy == 1 && d.is_live());
    reply_to(&mut d, s, CMD_RECORD, 2, &[]);
    assert!(!d.record_ok && d.is_live() && d.record(20, 1).is_none());

    let mut d = live(0);
    status_at(&mut d, 1_000_000, &status_bytes(5, 1, 31));
    assert!(d.status().rec_valid == 0 && d.status().rec_bits == 0); // protocol 5: none
    let mut st = status_bytes(6, 1, 73);
    st[72] = REC_ARMED | REC_GRID;
    status_at(&mut d, 2_000_000, &st);
    assert!(d.status().proto == 6 && d.status().rec_valid == 1);
    assert_eq!(d.status().rec_bits, REC_ARMED | REC_GRID);
    st[72] = REC_RECORDING;
    status_at(&mut d, 3_000_000, &st);
    assert_eq!(d.status().rec_bits, REC_RECORDING);
    status_at(&mut d, 4_000_000, &st[..72]); // too short for the byte
    assert_eq!(d.status().rec_valid, 0);
    assert!(Live::new().record(1, 1).is_none());
}

#[test]
fn reading_the_patterns() {
    let mut d = live(0);
    assert_eq!(
        cmd_args(&d.patterns_read(10, 3).unwrap()),
        [CMD_PATTERNS, 3]
    );
    let m = d.patterns_read(11, BANK_PLAYING).unwrap();
    assert_eq!(cmd_args(&m), [CMD_PATTERNS, 255]);
    assert!(d.patterns_read(12, 8).is_none() && d.take_patterns().is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_PATTERNS, 0, &[2, 37, 0x80, 0x21]);
    let p = d.take_patterns().unwrap();
    assert!(p.bank == 2 && p.playing == 37 && p.mask == 0x8021);
    assert!(d.take_patterns().is_none());
    reply_to(&mut d, s, CMD_PATTERNS, 0, &[2, 37, 0x80]);
    reply_to(&mut d, s, CMD_PATTERNS, 0, &[8, 37, 0, 0]);
    reply_to(&mut d, s, CMD_PATTERNS, 0, &[2, 128, 0, 0]);
    assert!(d.take_patterns().is_none());
    reply_to(&mut d, s, CMD_PATTERNS, 2, &[]);
    assert!(!d.patterns_ok() && d.is_live() && d.can_play() && d.pattern_ok());
    assert!(d.patterns_read(20, 0).is_none());
    d.restart();
    assert!(d.patterns_read(1, 0).is_none()); // not live
}

#[test]
fn selecting_a_pattern() {
    let mut d = live(0);
    let m = d.pattern(10, 17, PATTERN_CUE).unwrap();
    assert_eq!(cmd_args(&m), [CMD_PATTERN, 17, 0]);
    assert_eq!(
        cmd_args(&d.pattern(11, 127, PATTERN_JUMP).unwrap()),
        [CMD_PATTERN, 127, 1]
    );
    assert_eq!(
        cmd_args(&d.pattern(12, 99, PATTERN_READ).unwrap()),
        [CMD_PATTERN, 0, 255]
    );
    assert!(d.pattern(13, 128, PATTERN_CUE).is_none() && d.pattern(13, 1, 2).is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_PATTERN, 0, &[5, 17]);
    let p = d.take_pattern().unwrap();
    assert!(p.playing == 5 && p.next == 17 && d.take_pattern().is_none());
    reply_to(&mut d, s, CMD_PATTERN, 0, &[17, 255]);
    let p = d.take_pattern().unwrap();
    assert!(p.playing == 17 && p.next == NO_PATTERN);
    reply_to(&mut d, s, CMD_PATTERN, 0, &[17, 200]);
    reply_to(&mut d, s, CMD_PATTERN, 0, &[17]);
    assert!(d.take_pattern().is_none());
    reply_to(&mut d, s, CMD_PATTERN, 2, &[]);
    assert!(!d.pattern_ok() && d.patterns_ok() && d.is_live());
    assert!(d.pattern(20, 3, PATTERN_CUE).is_none() && d.patterns_read(20, 0).is_some());
    d.restart();
    assert!(d.pattern_ok() && d.pattern(21, 3, PATTERN_CUE).is_none());
}

#[test]
fn the_pattern_answer_with_its_mode() {
    let mut d = live(0);
    let s = d.seq;
    reply_to(&mut d, s, CMD_PATTERN, 0, &[5, 255, 2, 1, 1]);
    let p = d.take_pattern().unwrap();
    assert!(p.playing == 5 && p.next == NO_PATTERN && p.mode == 2 && p.running == 1);
    assert_eq!(p.armed, 1);
}

#[test]
fn transport() {
    let mut d = live(0);
    assert_eq!(
        cmd_args(&d.transport(10, TR_PLAY).unwrap()),
        [CMD_TRANSPORT, 1]
    );
    assert_eq!(
        cmd_args(&d.transport(11, TR_STOP).unwrap()),
        [CMD_TRANSPORT, 0]
    );
    assert_eq!(
        cmd_args(&d.transport(12, TR_PAUSE).unwrap()),
        [CMD_TRANSPORT, 2]
    );
    assert!(d.transport(13, 3).is_none() && d.take_transport().is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_TRANSPORT, 0, &[TR_PAUSED]);
    assert_eq!(d.take_transport(), Some(TR_PAUSED));
    assert_eq!(d.take_transport(), None);
    reply_to(&mut d, s, CMD_TRANSPORT, 0, &[7]);
    assert_eq!(d.take_transport(), None);
    assert_eq!(
        cmd_args(&d.probe_transport(20).unwrap()),
        [CMD_TRANSPORT, 255]
    );
    assert!(d.probe_transport(21).is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_TRANSPORT, 2, &[]);
    assert!(!d.transport_ok && d.is_live() && d.transport(30, TR_PLAY).is_none());
    d.restart();
    assert!(d.transport_ok && !d.transport_probed && d.probe_transport(1).is_none());
}

#[test]
fn chain() {
    let mut d = live(0);
    let m = d.chain_set(10, &[0, 17, 127]).unwrap();
    assert_eq!(cmd_args(&m), [CMD_CHAIN, 0, 3, 0, 17, 127]);
    let pats: Vec<u8> = (0..=64).collect();
    let m = d.chain_set(11, &pats[..CHAIN_MAX]).unwrap();
    let args = cmd_args(&m);
    assert!(args.len() == 3 + CHAIN_MAX && args[2] == 64 && args[2 + 64] == 63);
    assert!(d.chain_set(12, &pats).is_none() && d.chain_set(12, &pats[..1]).is_none());
    assert!(d.chain_set(12, &[0, 128]).is_none());
    assert_eq!(cmd_args(&d.chain_clear(13).unwrap()), [CMD_CHAIN, 1]);
    assert_eq!(cmd_args(&d.chain_read(14, 8).unwrap()), [CMD_CHAIN, 255, 8]);
    let data = [1, 0, 5, 0, 1, 0, 3, 4, 9, 120];
    let s = d.seq;
    reply_to(&mut d, s, CMD_CHAIN, 0, &data);
    let ch = d.take_chain().unwrap();
    assert!(ch.mode == 1 && ch.count == 5 && ch.pos == 1 && ch.first == 0 && ch.k == 3);
    assert!(ch.member[0] == 0x10 && ch.member[1] == 0x02 && ch.member[15] == 0x01);
    assert!(d.take_chain().is_none());
    reply_to(&mut d, s, CMD_CHAIN, 0, &data[..9]);
    assert!(d.take_chain().is_none());
    reply_to(&mut d, s, CMD_CHAIN, 5, &[]);
    assert!(d.chain_ok && d.chain_busy == 1 && d.is_live());
    reply_to(&mut d, s, CMD_CHAIN, 2, &[]);
    assert!(!d.chain_ok && d.is_live());
    assert!(d.chain_read(20, 0).is_none() && d.chain_clear(20).is_none());
}

#[test]
fn loop_request_and_answer() {
    let mut d = live(0);
    assert_eq!(
        cmd_args(&d.loop_steps(10, 16, 32).unwrap()),
        [CMD_LOOP, 16, 32]
    );
    assert!(d.loop_steps(11, 0, 0).is_some()); // clears the loop
    assert!(d.loop_steps(12, 127, 1).is_some() && d.loop_steps(13, 0, 128).is_some());
    assert!(d.loop_steps(13, 64, 64).is_some());
    assert!(d.loop_steps(14, 128, 1).is_none() && d.loop_steps(14, 0, 129).is_none());
    assert!(d.loop_steps(14, 100, 64).is_none() && d.take_loop().is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_LOOP, 0, &[16, 32]);
    assert_eq!(d.take_loop(), Some((16, 32)));
    assert_eq!(d.take_loop(), None);
    reply_to(&mut d, s, CMD_LOOP, 5, &[]);
    assert!(d.loop_busy == 1 && d.loop_ok() && d.is_live() && d.take_loop().is_none());
    reply_to(&mut d, s, CMD_LOOP, 4, &[]);
    assert!(d.loop_ok());
    reply_to(&mut d, s, CMD_LOOP, 2, &[]);
    assert!(!d.loop_ok() && d.loop_steps(20, 1, 1).is_none() && d.length_ok());
}

#[test]
fn length_request_and_answer() {
    let mut d = live(0);
    let m = d.length(10, LENGTH_ALL, 48).unwrap();
    assert_eq!(cmd_args(&m), [CMD_LENGTH, 255, 48]);
    assert!(d.length(11, 15, 128).is_some() && d.length(12, 0, 1).is_some());
    assert!(d.length(13, 16, 48).is_none() && d.length(13, 0, 0).is_none());
    assert!(d.length(13, 0, 129).is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_LENGTH, 0, &[255, 48]);
    assert_eq!(d.take_length(), Some((255, 48)));
    assert_eq!(d.take_length(), None);
    reply_to(&mut d, s, CMD_LENGTH, 5, &[]);
    assert!(d.length_busy == 1 && d.length_ok());
    reply_to(&mut d, s, CMD_LENGTH, 2, &[]);
    assert!(!d.length_ok() && d.length(20, 255, 32).is_none() && d.loop_ok() && d.is_live());
}

#[test]
fn loop_and_length_need_live_control() {
    let mut d = Live::new();
    assert!(d.loop_steps(0, 0, 8).is_none() && d.length(0, 255, 32).is_none());
}

#[test]
fn a_message_for_the_digitones_screen() {
    let mut d = live(0);
    let m = d.message(10, "KEY C#", 10).unwrap();
    assert!(d.can_message());
    let a = cmd_args(&m);
    assert!(a[0] == CMD_MESSAGE && a[1] == 10 && a[2..] == *b"KEY C#");
    let m = d.message(11, "TWENTY CHARACTERS 20", 0).unwrap();
    assert_eq!(cmd_args(&m)[2..], *b"TWENTY CHARACTERS 20");
    assert!(d.message(12, "TWENTY ONE CHARACTERS", 0).is_none());
    assert!(d.message(12, "", 0).is_none() && d.message(12, "TAB\tHERE", 0).is_none());
    assert!(d.message(12, "\u{e9}", 0).is_none() && d.message(12, " ~", 0).is_some());
}

#[test]
fn a_message_needs_live_control_and_a_digitone_that_has_it() {
    let mut d = Live::new();
    assert!(!d.can_message() && d.message(0, "HI", 0).is_none());
    let mut d = live(0);
    let _ = d.message(10, "HI", 0).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_MESSAGE, 0, &[]);
    assert!(d.can_message() && d.is_live());
    let _ = d.message(20, "HI", 0).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_MESSAGE, 2, &[]);
    assert!(!d.can_message() && d.is_live() && d.can_play());
    assert!(d.message(30, "HI", 0).is_none());
    let mut d = live(0);
    let _ = d.message(10, "HI", 0).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_MESSAGE, 4, &[]);
    assert!(!d.is_live() && d.msg_ok);
}

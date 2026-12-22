//! The active track (select and read) and the PLAY probe.

use super::super::Live;
use super::super::seq;
use super::super::types::{CMD_LIVE, CMD_PLAY, CMD_TRACK};
use super::{cmd_args, live, reply_to};

#[test]
fn reading_the_active_track() {
    let mut d = live(0);
    let r = d.track_read(100).unwrap();
    assert!(d.can_read_track());
    assert_eq!(cmd_args(&r), [CMD_TRACK]); // no argument
    assert_eq!(d.take_active(), None);
    let seq = d.seq;
    reply_to(&mut d, seq::next(seq), CMD_TRACK, 0, &[5]); // another request's answer
    assert_eq!(d.take_active(), None);
    reply_to(&mut d, seq, CMD_TRACK, 0, &[5]);
    assert_eq!(d.take_active(), Some(5));
    assert_eq!(d.take_active(), None); // taken once
    reply_to(&mut d, seq, CMD_TRACK, 0, &[16]);
    reply_to(&mut d, seq, CMD_TRACK, 0, &[]);
    assert!(d.take_active().is_none() && d.is_live());
    reply_to(&mut d, seq, CMD_TRACK, 0, &[9]);
    assert_eq!(d.take_active(), Some(9));
}

#[test]
fn a_read_sent_before_a_select_is_stale() {
    let mut d = live(0);
    let _ = d.track_read(100).unwrap();
    let read_seq = d.seq;
    let _ = d.track(110, 7).unwrap();
    reply_to(&mut d, read_seq, CMD_TRACK, 0, &[2]);
    assert_eq!(d.take_active(), None);
    let _ = d.track_read(200).unwrap();
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_TRACK, 0, &[7]);
    assert_eq!(d.take_active(), Some(7));
}

#[test]
fn the_number_wrapping_in_the_stale_rule() {
    let mut d = live(0);
    d.seq = seq::LAST - 3;
    let _ = d.track(10, 1).unwrap(); // select LAST - 2
    let _ = d.track_read(20).unwrap(); // read LAST - 1: after the select
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_TRACK, 0, &[4]);
    assert_eq!(d.take_active(), Some(4));
    d.seq = seq::LAST;
    let _ = d.track(30, 1).unwrap(); // select FIRST
    let _ = d.track_read(40).unwrap(); // read FIRST + 1
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_TRACK, 0, &[4]);
    assert_eq!(d.take_active(), Some(4));
    d.seq = seq::LAST - 1;
    let _ = d.track_read(50).unwrap(); // read LAST ...
    let read = d.seq;
    let _ = d.track(60, 2).unwrap(); // ... select FIRST, after it
    reply_to(&mut d, read, CMD_TRACK, 0, &[9]);
    assert_eq!(d.take_active(), None);
}

#[test]
fn a_build_that_cannot_read_the_track() {
    let mut d = live(0);
    let _ = d.track_read(10).unwrap();
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_TRACK, 2, &[]);
    assert!(d.is_live() && !d.can_read_track() && d.track_read(20).is_none());
    assert!(d.can_play() && d.track(30, 3).is_some());
}

#[test]
fn a_refused_select_is_not_the_end_of_live_control() {
    let mut d = live(0);
    let _ = d.track(10, 3).unwrap();
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_TRACK, 2, &[]);
    assert!(d.is_live() && d.can_read_track());
}

#[test]
fn no_read_unless_live() {
    let mut d = Live::new();
    assert!(!d.can_read_track() && d.track_read(10).is_none());
}

#[test]
fn play_is_asked_about_once_when_live() {
    let mut d = live(0);
    let p = d.probe_play(10).unwrap();
    assert_eq!(cmd_args(&p)[..3], [CMD_PLAY, 255, 3]); // all notes off, every track
    assert!(d.probe_play(20).is_none());
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_PLAY, 0, &[]);
    assert!(d.can_play());
}

#[test]
fn a_digitone_without_play_is_known_before_the_first_press() {
    let mut d = live(0);
    assert!(d.can_play());
    let _ = d.probe_play(10).unwrap();
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_PLAY, 2, &[]);
    assert!(d.is_live() && !d.can_play());
    assert!(
        d.play(20, 0, super::super::types::PlayOp::On, 48, 100)
            .is_none()
    );
}

#[test]
fn play_is_asked_again_on_a_new_connection_and_not_before_live() {
    let mut d = Live::new();
    assert!(d.probe_play(0).is_none());
    let mut d = live(0);
    assert!(d.probe_play(10).is_some());
    d.restart();
    assert!(d.probe_play(20).is_none()); // not live yet
    let _ = d.poll(100);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &super::status_bytes(5, 0, 31));
    let _ = d.poll(100);
    let seq = d.seq;
    reply_to(&mut d, seq, CMD_LIVE, 0, &[]);
    assert!(d.probe_play(110).is_some());
}

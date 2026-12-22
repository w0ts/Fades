//! MIXER and its writes, SCALE and SCALE SET, ERASE, CUE SET.

use super::super::types::{
    CMD_CUE_SET, CMD_LIVE, CMD_MIXER, CMD_MIXER_SET, CMD_MUTE_SET, CMD_SCALE, CMD_SCALE_SET,
    CUE_BRIGHT, CUE_DIM, CUE_OFF, MixParam, ROOT_UNCHANGED, State,
};
use super::super::{CueMulti, Live};
use super::{cmd_args, live, reply_to, status_at, status_bytes};

/// A MIXER answer: mute tracks 1 and 3, solo 16, active 5; track i: VOL
/// 10 + i, PAN 64 + i, DEL 20 + i, REV 30 + i, CHR 40 + i, LEVEL 50 + i.
fn mixer_data() -> Vec<u8> {
    let mut d = 5u32.to_be_bytes().to_vec();
    d.extend_from_slice(&0x8000u32.to_be_bytes());
    d.extend_from_slice(&[5, 16]);
    for i in 0..16u8 {
        d.extend_from_slice(&[10 + i, 64 + i, 20 + i, 30 + i, 40 + i, 50 + i]);
    }
    d
}

/// A LIVE STATUS of `proto` (31 bytes, live).
fn status_of_protocol(d: &mut Live, proto: u8) {
    status_at(d, 1_000_000, &status_bytes(proto, 1, 31));
}

/// A LIVE STATUS of `proto`, `len` bytes, with the cue bytes.
fn status14(d: &mut Live, t: u32, proto: u8, len: usize, mode: u8, mask: u16) {
    let mut st = status_bytes(proto, 1, 131);
    st[125] = u8::from(mode != 0);
    st[126] = mode;
    st[127..129].copy_from_slice(&mask.to_be_bytes());
    st[129] = 100;
    st[130] = 64;
    st.truncate(len);
    status_at(d, t, &st);
}

#[test]
fn reading_the_mixer() {
    let mut d = live(0);
    assert_eq!(cmd_args(&d.mixer_read(10).unwrap()), [CMD_MIXER]);
    assert!(d.take_mixer().is_none());
    let data = mixer_data();
    assert_eq!(data.len(), 106);
    let s = d.seq;
    reply_to(&mut d, s, CMD_MIXER, 0, &data);
    let m = d.take_mixer().unwrap();
    assert!(m.mute == 5 && m.solo == 0x8000 && m.active == 5);
    let t = m.t[0];
    assert!(t.vol == 10 && t.pan == 64 && t.del == 20 && t.rev == 30 && t.chr == 40);
    assert!(t.level == 50 && m.t[15].vol == 25 && m.t[15].pan == 79 && m.t[15].level == 65);
    assert!(d.take_mixer().is_none() && d.is_live());
}

#[test]
fn a_damaged_or_refused_mixer_answer_is_not_taken() {
    let mut d = live(0);
    let s = d.seq;
    let mut data = mixer_data();
    reply_to(&mut d, s, CMD_MIXER, 0, &data[..105]);
    assert!(d.take_mixer().is_none());
    data[8] = 16;
    reply_to(&mut d, s, CMD_MIXER, 0, &data);
    assert!(d.take_mixer().is_none());
    data[8] = 5;
    data[9] = 8;
    reply_to(&mut d, s, CMD_MIXER, 0, &data);
    assert!(d.take_mixer().is_none());
    reply_to(&mut d, s, CMD_MIXER, 2, &[]);
    assert!(d.take_mixer().is_none() && d.is_live() && d.can_play());
    reply_to(&mut d, s, CMD_MIXER, 7, &[]);
    assert!(!d.is_live());
}

#[test]
fn reads_and_writes_need_live_control() {
    let mut d = Live::new();
    assert!(d.mixer_read(0).is_none() && d.erase(1, 1).is_none());
    assert!(d.scale_read(0).is_none() && d.scale_set(0, 1, 0).is_none());
}

#[test]
fn reading_the_scale_with_the_cheap_poll() {
    let mut d = live(0);
    assert_eq!(
        cmd_args(&d.scale_read(10).unwrap()),
        [CMD_SCALE, 255, 35, 1]
    );
    assert!(d.take_scale().is_none());
    status_of_protocol(&mut d, 4); // no root bytes
    let s = d.seq;
    reply_to(
        &mut d,
        s,
        CMD_SCALE,
        0,
        &[0, 6, 1, 36, 35, 1, 5, b'L', b'o', b'c', b'r', b'.'],
    );
    let sc = d.take_scale().unwrap();
    assert!(sc.track == 0 && sc.index == 6 && sc.per_track == 1 && sc.has_root == 0);
    assert!(d.take_scale().is_none() && d.is_live());
}

#[test]
fn the_root_comes_with_protocol_five() {
    let mut d = live(0);
    status_of_protocol(&mut d, 5);
    let s = d.seq;
    let mut data = vec![3, 20, 0, 36, 35, 1, 9, 2, 4, b'T', b'e', b's', b't'];
    reply_to(&mut d, s, CMD_SCALE, 0, &data);
    let sc = d.take_scale().unwrap();
    assert!(sc.index == 20 && sc.per_track == 0 && sc.has_root == 1);
    assert!(sc.root == 9 && sc.key_mode == 2);
    data[6] = 12;
    reply_to(&mut d, s, CMD_SCALE, 0, &data);
    assert_eq!(d.take_scale().unwrap().has_root, 0);
    reply_to(&mut d, s, CMD_SCALE, 0, &data[..7]);
    let sc = d.take_scale().unwrap();
    assert!(sc.index == 20 && sc.has_root == 0);
}

#[test]
fn a_damaged_or_refused_scale_answer() {
    let mut d = live(0);
    let s = d.seq;
    let data = [0, 36, 0, 36, 35, 1, 0, 0];
    reply_to(&mut d, s, CMD_SCALE, 0, &data[..5]);
    assert!(d.take_scale().is_none());
    reply_to(&mut d, s, CMD_SCALE, 0, &data);
    assert!(d.take_scale().is_none());
    reply_to(&mut d, s, CMD_SCALE, 2, &[]);
    assert!(!d.scale_ok && d.is_live() && d.can_play() && d.scale_read(1).is_none());
}

#[test]
fn setting_the_scale() {
    let mut d = live(0);
    let m = d.scale_set(10, 11, 9).unwrap();
    assert_eq!(cmd_args(&m), [CMD_SCALE_SET, 255, 11, 9]);
    let m = d.scale_set(11, 0, ROOT_UNCHANGED).unwrap();
    assert_eq!(cmd_args(&m)[2..], [0, 255]);
    assert!(d.scale_set(12, 36, 0).is_none() && d.scale_set(12, 5, 12).is_none());
    assert!(d.scale_set(12, 5, 254).is_none());
    let s = d.seq;
    reply_to(&mut d, s, CMD_SCALE_SET, 0, &[0, 11, 9]);
    let sc = d.take_scale().unwrap();
    assert!(sc.index == 11 && sc.has_root == 1 && sc.root == 9);
    reply_to(&mut d, s, CMD_SCALE_SET, 2, &[]); // an older build
    assert!(!d.scale_set_ok && d.scale_ok && d.is_live());
    assert!(d.scale_set(20, 1, 0).is_none());
}

#[test]
fn a_refused_write_on_a_build_that_has_scale_set_is_not_the_end_of_it() {
    let mut d = live(0);
    status_of_protocol(&mut d, 5);
    let _ = d.scale_set(10, 3, 0).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_SCALE_SET, 2, &[]);
    assert!(d.scale_set_ok && d.scale_set_refused == 1 && d.is_live());
    let _ = d.scale_set(20, 4, 0).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_SCALE_SET, 2, &[]);
    assert!(d.scale_set_ok && d.scale_set_refused == 2);
    let mut d = live(0);
    status_of_protocol(&mut d, 4);
    let s = d.seq;
    reply_to(&mut d, s, CMD_SCALE_SET, 2, &[]);
    assert!(!d.scale_set_ok && d.scale_set_refused == 0);
}

#[test]
fn setting_a_mixer_value_the_mute_mask_and_erase() {
    let mut d = live(0);
    let m = d.mixer_set(10, 3, MixParam::Pan, 100).unwrap();
    assert_eq!(cmd_args(&m), [CMD_MIXER_SET, 3, 1, 100]);
    let m = d.mixer_set(11, 255, MixParam::Level, 0).unwrap();
    assert_eq!(cmd_args(&m)[1..], [255, 5, 0]);
    assert!(d.mixer_set(12, 16, MixParam::Vol, 1).is_none());
    assert!(d.mixer_set(12, 0, MixParam::Vol, 128).is_none());
    let m = d.mute_set(13, 0, 0x8005).unwrap();
    assert_eq!(cmd_args(&m), [CMD_MUTE_SET, 0, 0x80, 0x05]);
    assert!(
        d.mute_set(14, 1, 0).is_none() && d.mute_set(14, 1, 1).is_none(),
        "solo (which 1) is never sent"
    );
    assert!(d.mute_set(15, 2, 1).is_none());
    assert_eq!(
        cmd_args(&d.erase(17, 1 << 5).unwrap()),
        [CMD_LIVE, 3, 0, 0x20]
    );
    assert_eq!(cmd_args(&d.erase(18, 1 << 15).unwrap())[2..], [0x80, 0]);
    assert_eq!(cmd_args(&d.erase(19, 0).unwrap())[1..], [3, 0, 0]);
}

#[test]
fn the_mixer_writes_stop_on_a_build_without_them_but_not_on_one_that_has_them() {
    let mut d = live(0);
    status_of_protocol(&mut d, 4);
    let _ = d.mixer_set(10, 0, MixParam::Vol, 5).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_MIXER_SET, 2, &[]);
    assert!(!d.mix_set_ok() && d.mix_set_refused == 0 && d.is_live());
    assert!(d.mixer_set(11, 0, MixParam::Vol, 5).is_none() && d.mute_set(11, 0, 1).is_none());
    let mut d = live(0);
    status_of_protocol(&mut d, 5);
    let _ = d.mute_set(10, 0, 1).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_MUTE_SET, 5, &[]);
    assert!(d.mix_set_ok() && d.mix_set_refused == 1);
    reply_to(&mut d, s, CMD_MIXER_SET, 2, &[]);
    assert!(d.mix_set_ok() && d.mix_set_refused == 2 && d.is_live());
    reply_to(&mut d, s, CMD_MIXER_SET, 0, &[]);
    assert!(d.mix_set_ok() && d.mix_set_refused == 2);
}

/// A refused MUTE SET (status 2: the Digitone refuses SOLO from 2026-12-22;
/// Jank and Fades never send it, but any refused MUTE SET) is counted once
/// and never sent again by itself: the polls after it carry no MUTE SET.
#[test]
fn a_refused_mute_set_is_counted_once_and_not_retried() {
    let mut d = live(0);
    status_of_protocol(&mut d, 14);
    let _ = d.mute_set(10, 0, 1).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_MUTE_SET, 2, &[]);
    assert!(d.mix_set_ok() && d.mix_set_refused == 1 && d.is_live());
    for t in (20..5000).step_by(10) {
        if let Some(m) = d.poll(t) {
            assert_ne!(
                cmd_args(&m).first(),
                Some(&CMD_MUTE_SET),
                "no retry at {t} ms"
            );
        }
    }
    assert_eq!(d.mix_set_refused, 1);
}

#[test]
fn protocol_14_reads_the_cue_from_byte_125() {
    let mut d = live(0);
    status14(&mut d, 300, 14, 131, 1, 0x0204);
    let p = d.status().p7;
    assert!(d.proto14() && p.p14_valid == 1 && p.cue_mode == CUE_DIM);
    assert!(p.cue_mask == 0x0204 && p.cue_ack == 0 && p.cue_vol == 100 && p.cue_bal == 64);
    status14(&mut d, 600, 14, 131, 2, 0x8000);
    assert!(d.status().p7.cue_mode == CUE_BRIGHT && d.status().p7.cue_mask == 0x8000);
    status14(&mut d, 900, 14, 131, 0, 0);
    assert!(d.proto14() && d.status().p7.cue_mode == CUE_OFF && d.status().p7.cue_mask == 0);
    status14(&mut d, 1200, 14, 130, 2, 1); // too short
    assert!(!d.proto14() && d.status().p7.p12_valid == 1);
}

#[test]
fn protocol_13_has_no_cue_and_nothing_is_sent() {
    let mut d = live(0);
    status14(&mut d, 300, 13, 131, 2, 1);
    assert!(d.proto12() && !d.proto14() && d.status().p7.p14_valid == 0);
    assert!(d.cue_set(400, CUE_DIM, 1).is_none());
    status14(&mut d, 700, 11, 131, 2, 1);
    assert!(!d.proto14() && d.cue_set(800, CUE_DIM, 1).is_none());
    status14(&mut d, 1000, 14, 131, 1, 1);
    assert!(d.proto14());
    status14(&mut d, 1300, 13, 125, 0, 0);
    assert!(!d.proto14() && d.cue_set(1400, CUE_OFF, 0).is_none());
}

#[test]
fn cue_set_request_bytes_and_one_request_per_call() {
    let mut d = live(0);
    assert!(d.cue_set(5, CUE_DIM, 1).is_none()); // no protocol 14 known
    status14(&mut d, 300, 14, 131, 0, 0);
    let before = d.requests();
    let m = d.cue_set(400, CUE_DIM, 0x0400).unwrap();
    assert_eq!(cmd_args(&m), [CMD_CUE_SET, 1, 0x04, 0]);
    assert_eq!(d.requests(), before + 1);
    assert_eq!(
        cmd_args(&d.cue_set(410, CUE_BRIGHT, 0x8000).unwrap())[1..],
        [2, 0x80, 0]
    );
    assert_eq!(
        cmd_args(&d.cue_set(420, CUE_OFF, 0).unwrap())[1..],
        [0, 0, 0]
    );
    assert!(d.cue_set(430, 3, 1).is_none());
    assert_eq!(
        cmd_args(&d.cue_set(430, CUE_DIM, 0x8001).unwrap())[1..],
        [1, 0x80, 1],
        "several tracks (the multi-track cue)"
    );
    assert_eq!(d.cue_multi_seq, d.seq);
    d.state = State::Asking;
    assert!(d.cue_set(440, CUE_DIM, 1).is_none());
}

#[test]
fn cue_set_learns_whether_several_tracks_are_taken() {
    let mut d = live(0);
    status14(&mut d, 300, 14, 131, 0, 0);
    assert!(d.cue_multi_ok(), "not known: several may be sent");
    let _ = d.cue_set(400, CUE_DIM, 0x0001).unwrap();
    let one = d.seq;
    reply_to(&mut d, one, CMD_CUE_SET, 2, &[]);
    assert_eq!(
        d.cue_multi,
        CueMulti::Unknown,
        "one track refused: says nothing of several"
    );
    let _ = d.cue_set(500, CUE_DIM, 0x0003).unwrap();
    let two = d.seq;
    reply_to(&mut d, two, CMD_CUE_SET, 2, &[]);
    assert_eq!(d.cue_multi, CueMulti::No);
    assert!(!d.cue_multi_ok() && d.cue_set(600, CUE_DIM, 0x0003).is_none());
    assert!(
        d.cue_set(610, CUE_DIM, 0x0002).is_some(),
        "one track still goes"
    );

    let mut d = live(0);
    status14(&mut d, 300, 14, 131, 0, 0);
    let _ = d.cue_set(400, CUE_DIM, 0x0005).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 0, &[1, 1, 0, 0x05, 90, 50]);
    assert_eq!(d.cue_multi, CueMulti::Yes);
    let _ = d.cue_set(500, CUE_DIM, 0x0003).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 2, &[]);
    assert_eq!(
        d.cue_multi,
        CueMulti::Yes,
        "a later refusal does not undo it"
    );
}

#[test]
fn cue_set_reply_is_the_state_after_and_marks_an_ack() {
    let mut d = live(0);
    status14(&mut d, 300, 14, 131, 0, 0);
    assert!(d.take_live7().is_some());
    let _ = d.cue_set(400, CUE_BRIGHT, 0x0008).unwrap();
    let s = d.seq;
    let mut rep = [1, 2, 0, 0x08, 90, 50];
    reply_to(&mut d, s, CMD_CUE_SET, 0, &rep);
    let l = d.take_live7().unwrap();
    assert!(l.p14_valid == 1 && l.cue_ack == 1 && l.cue_active == 1 && l.cue_mode == CUE_BRIGHT);
    assert!(l.cue_mask == 8 && l.cue_vol == 90 && l.cue_bal == 50);
    assert!(d.take_live7().is_none() && d.cue_set_refused == 0 && d.is_live());
    status14(&mut d, 700, 14, 131, 2, 8);
    let l = d.take_live7().unwrap();
    assert!(l.cue_ack == 0 && l.cue_mask == 8);
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 0, &rep[..5]);
    assert!(d.take_live7().is_none());
    rep[1] = 3;
    reply_to(&mut d, s, CMD_CUE_SET, 0, &rep);
    assert!(d.take_live7().is_none());
}

#[test]
fn cue_set_status_2_4_5_are_not_retried() {
    let mut d = live(0);
    status14(&mut d, 300, 14, 131, 0, 0);
    let _ = d.cue_set(400, CUE_DIM, 1).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 2, &[]);
    assert!(d.cue_set_refused == 1 && d.is_live() && d.proto14());
    assert_eq!(d.take_changes(), 0);
    if let Some(m) = d.poll(420) {
        assert_ne!(cmd_args(&m)[0], CMD_CUE_SET);
    }
    let _ = d.cue_set(500, CUE_DIM, 2).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 5, &[]);
    assert!(d.cue_set_refused == 2 && d.is_live());
    let _ = d.cue_set(600, CUE_DIM, 2).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 4, &[]); // not live: LIVE ON again, no resend
    assert!(!d.is_live() && d.cue_set_refused == 2);
    for t in (700..4000).step_by(100) {
        if let Some(m) = d.poll(t) {
            assert_ne!(cmd_args(&m)[0], CMD_CUE_SET);
        }
    }
}

#[test]
fn a_refused_cue_set_does_not_stop_the_mixer_writes() {
    let mut d = live(0);
    status14(&mut d, 300, 14, 131, 0, 0);
    let _ = d.cue_set(400, CUE_DIM, 1).unwrap();
    let s = d.seq;
    reply_to(&mut d, s, CMD_CUE_SET, 2, &[]);
    assert!(d.mix_set_ok() && d.is_live() && d.mute_set(410, 0, 1).is_some());
}

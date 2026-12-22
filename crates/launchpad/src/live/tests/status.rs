//! LIVE STATUS from protocol 7: the sequencer part, the loop, the change
//! signals (11), the mixer counter (12).

use super::super::Live;
use super::super::types::{
    CHG_MIX, CHG_STEPS, MIXER_FALLBACK_MS, MIXER_FALLBACK12_MS, PATTERN_CUE, REC_ARMED,
    STATUS_FAST_MS, TR_PLAYING,
};
use super::{live, status_at, status_bytes};

/// A protocol-7 status, `len` bytes (at most 89).
fn status7(d: &mut Live, t: u32, proto: u8, len: usize) {
    let mut st = status_bytes(proto, 1, 89);
    st[72] = REC_ARMED;
    st[73] = TR_PLAYING;
    st[74] = 37;
    st[75] = 40;
    st[76] = 1;
    st[78] = 4;
    st[80] = 2;
    st[84] = 9;
    st[88] = 1;
    st.truncate(len);
    status_at(d, t, &st);
}

/// A status with the change signals; byte 124 `fad` (protocol 12).
fn status11(d: &mut Live, t: u32, proto: u8, len: usize, sig: [u8; 5], fad: u8) {
    let mut st = status_bytes(proto, 1, 125);
    st[119..124].copy_from_slice(&sig);
    st[124] = fad;
    st.truncate(len);
    status_at(d, t, &st);
}

#[test]
fn the_status_of_protocol_7() {
    let mut d = live(0);
    status7(&mut d, 5000, 7, 89);
    assert!(d.status().proto == 7 && d.status().rec_valid == 1);
    assert_eq!(d.status().rec_bits, REC_ARMED);
    let s = d.take_live7().unwrap();
    assert!(d.take_live7().is_none());
    assert!(s.transport == TR_PLAYING && s.playing == 37 && s.next == 40 && s.mode == 1);
    assert!(s.chain_count == 4 && s.chain_pos == 2);
    assert!(s.counters == 1 && s.applied == 9 && s.refused == 1);
    status7(&mut d, 10_000, 7, 81);
    let s = d.take_live7().unwrap();
    assert!(s.counters == 0 && s.chain_count == 4);
    status7(&mut d, 15_000, 7, 80);
    assert!(d.status().p7_valid == 0 && d.take_live7().is_none() && d.status().rec_valid == 1);
    status7(&mut d, 20_000, 6, 89);
    assert!(d.status().p7_valid == 0 && d.take_live7().is_none());
    assert!(d.poll(20_000 + STATUS_FAST_MS).is_none()); // protocol 6: every 4 s
    status7(&mut d, 30_000, 7, 81);
    assert!(d.poll(30_000 + STATUS_FAST_MS - 1).is_none());
    assert!(d.poll(30_000 + STATUS_FAST_MS).is_some()); // protocol 7: every 250 ms
    let _ = d.pattern(30_000 + 2 * STATUS_FAST_MS - 10, 1, PATTERN_CUE);
    assert!(d.poll(30_000 + 2 * STATUS_FAST_MS).is_some()); // not delayed by another
}

#[test]
fn the_loop_in_live_status() {
    let mut d = live(0);
    let mut st = status_bytes(10, 1, 119);
    st[73] = TR_PLAYING;
    st[116] = 0x0C;
    st[117] = 32;
    st[118] = 16;
    status_at(&mut d, 5000, &st);
    let s = d.take_live7().unwrap();
    assert!(s.counters == 1 && s.loop_valid == 1 && s.loop_mask == 0x0C);
    assert!(s.loop_start == 32 && s.loop_len == 16);
    status_at(&mut d, 10_000, &st[..117]); // protocol 9: the mask only
    let s = d.take_live7().unwrap();
    assert!(s.loop_valid == 1 && s.loop_mask == 0x0C && s.loop_start == 0 && s.loop_len == 0);
    status_at(&mut d, 15_000, &st[..116]); // older: nothing
    let s = d.take_live7().unwrap();
    assert!(s.loop_valid == 0 && s.loop_mask == 0 && s.loop_len == 0);
}

#[test]
fn protocol_11_signals_are_read_and_the_first_status_is_the_baseline() {
    let mut d = live(0);
    status11(&mut d, 300, 11, 124, [7, 3, 9, 2, 40], 0);
    let p = d.status().p7;
    assert!(d.proto11() && p.edit == 7 && p.active_trk == 3 && p.mix == 9);
    assert!(p.loopc == 2 && p.pat == 40 && d.take_changes() == 0);
    status11(&mut d, 600, 11, 124, [7, 3, 9, 2, 40], 0);
    assert_eq!(d.take_changes(), 0);
    status11(&mut d, 900, 11, 124, [8, 3, 9, 2, 40], 0);
    assert_eq!(d.take_changes(), CHG_STEPS);
    assert_eq!(d.take_changes(), 0);
    status11(&mut d, 1200, 11, 124, [8, 3, 10, 2, 40], 0);
    assert_eq!(d.take_changes(), CHG_MIX);
    status11(&mut d, 1500, 11, 124, [8, 3, 10, 3, 40], 0);
    assert_eq!(d.take_changes(), CHG_STEPS);
    status11(&mut d, 1800, 11, 124, [8, 3, 10, 3, 41], 0);
    assert_eq!(d.take_changes(), CHG_STEPS);
    status11(&mut d, 2100, 11, 124, [9, 3, 11, 3, 41], 0);
    assert_eq!(d.take_changes(), CHG_STEPS | CHG_MIX);
}

#[test]
fn protocol_11_needs_124_bytes_and_protocol_11() {
    let mut d = live(0);
    status11(&mut d, 300, 11, 119, [1, 2, 3, 4, 5], 0);
    assert!(!d.proto11() && d.take_changes() == 0);
    status11(&mut d, 600, 10, 124, [1, 2, 3, 4, 5], 0);
    assert!(!d.proto11() && d.take_changes() == 0);
    status11(&mut d, 900, 10, 124, [2, 2, 3, 4, 5], 0);
    assert!(d.take_changes() == 0 && d.take_active().is_none());
    assert_eq!(d.fallback_ms(1000, 5000), 1000);
    status11(&mut d, 1200, 11, 124, [2, 2, 3, 4, 5], 0);
    assert_eq!(d.fallback_ms(1000, 5000), 5000);
    status11(&mut d, 1500, 10, 119, [2, 2, 3, 4, 5], 0); // back to an older build
    assert!(!d.proto11());
    status11(&mut d, 1800, 11, 124, [9, 2, 3, 4, 5], 0);
    assert_eq!(d.take_changes(), 0); // a new baseline
}

#[test]
fn protocol_11_gives_the_active_track_and_an_older_status_does_not_override_a_select() {
    let mut d = live(0);
    status11(&mut d, 300, 11, 124, [0, 6, 0, 0, 0], 0);
    assert_eq!(d.take_active(), Some(6));
    assert_eq!(d.take_active(), None);
    let _ = d.poll(600).unwrap(); // a status is asked ...
    let asked = d.seq;
    let _ = d.track(650, 2).unwrap(); // ... the pads select a track ...
    let mut st = status_bytes(11, 1, 124);
    st[120] = 6;
    super::reply_to(&mut d, asked, super::super::types::CMD_LIVE, 0, &st);
    assert_eq!(d.take_active(), None); // ... its answer is older than the select
    status11(&mut d, 900, 11, 124, [0, 2, 0, 0, 0], 0);
    assert_eq!(d.take_active(), Some(2));
    status11(&mut d, 1200, 11, 124, [0, 200, 0, 0, 0], 0);
    assert_eq!(d.take_active(), None);
}

#[test]
fn protocol_12_reads_the_mixer_counter_and_11_is_unchanged() {
    let mut d = live(0);
    let sig = [7, 3, 9, 2, 40];
    status11(&mut d, 300, 12, 125, sig, 5);
    assert!(d.proto11() && d.proto12() && d.status().p7.fad == 5 && d.take_changes() == 0);
    status11(&mut d, 600, 12, 125, sig, 6);
    assert_eq!(d.take_changes(), CHG_MIX);
    assert_eq!(d.take_changes(), 0);
    status11(&mut d, 900, 12, 125, sig, 6);
    assert_eq!(d.take_changes(), 0);
    status11(&mut d, 1200, 12, 125, [8, 3, 10, 2, 40], 7);
    assert_eq!(d.take_changes(), CHG_STEPS | CHG_MIX);
    assert_eq!(d.mixer_fallback_ms(300), MIXER_FALLBACK12_MS);
    let sig = [8, 3, 10, 2, 40];
    status11(&mut d, 1500, 12, 124, sig, 200); // no byte 124
    assert!(d.proto11() && !d.proto12() && d.take_changes() == 0);
    assert_eq!(d.mixer_fallback_ms(300), MIXER_FALLBACK_MS);
    status11(&mut d, 1800, 11, 125, sig, 1); // protocol 11: the byte not read
    assert!(d.proto11() && !d.proto12() && d.status().p7.p12_valid == 0);
    status11(&mut d, 2100, 11, 125, sig, 2);
    assert_eq!(d.take_changes(), 0);
    status11(&mut d, 2400, 10, 125, sig, 0);
    assert!(!d.proto11() && !d.proto12() && d.mixer_fallback_ms(300) == 300);
    status11(&mut d, 2700, 12, 125, sig, 3); // a new baseline
    assert_eq!(d.take_changes(), 0);
}

//! The request rate: the Digitone parses every request inside its USB
//! interrupt, so each costs it audio time. Counted over 60 s of 1 ms passes.

use super::super::types::{CMD_LIVE, CMD_MIXER, CMD_STEPS, CMD_TRACK, MixParam, REASK_MS, StepOp};
use super::super::types::{CMD_SCALE, KEEPALIVE_MS};
use super::super::{Live, StepEdit};
use super::sim::{Dn2, Sim};
use super::{body, cmd_args, live, reply};

const SECONDS: usize = 60;

#[derive(Debug)]
struct Rate {
    total: u32,
    live: u32,
    per_sec: [u32; SECONDS],
}

impl Rate {
    fn new() -> Self {
        Self {
            total: 0,
            live: 0,
            per_sec: [0; SECONDS],
        }
    }

    fn count(&mut self, t: u32, msg: Option<&Vec<u8>>) {
        let Some(m) = msg else { return };
        self.total += 1;
        self.live += u32::from(body(m)[2] == CMD_LIVE);
        self.per_sec[usize::try_from(t / 1000).unwrap()] += 1;
    }

    fn max(&self) -> u32 {
        self.per_sec.iter().copied().max().unwrap_or(0)
    }
}

#[test]
fn the_poll_alone_answered_and_not() {
    for answering in [false, true] {
        let mut d = Live::new();
        let mut dn2 = Dn2::new(5, 31);
        let mut r = Rate::new();
        for t in 0..60_000u32 {
            let m = d.poll(t);
            r.count(t, m.as_ref());
            if let Some(m) = m
                && answering
            {
                dn2.answer(&mut d, &m);
            }
        }
        // unanswered: one status a second; answered: the status and LIVE ON,
        // then the keep-alive every 4 s
        assert!(r.max() <= if answering { 2 } else { 1 }, "{answering}");
    }
}

#[test]
fn a_not_live_answer_to_everything_is_no_loop() {
    let mut d = Live::new();
    let mut dn2 = Dn2::new(5, 31);
    let mut r = Rate::new();
    for t in 0..60_000u32 {
        let Some(m) = d.poll(t) else { continue };
        r.count(t, Some(&m));
        dn2.answer(&mut d, &m); // LIVE answered ...
        if let Some(read) = d.track_read(t) {
            r.count(t, Some(&read)); // ... then a read answered "not live"
            reply(&mut d, CMD_TRACK, 4);
        }
    }
    assert!(r.live <= 9 + 60, "{}", r.live); // 20, 40 .. 640 ms, then once a second
    assert!(r.max() <= 14, "{}", r.max());
    assert!(r.per_sec[SECONDS - 1] <= 2);
}

#[test]
fn a_lapse_after_a_long_live_stretch_is_asked_at_once() {
    let mut d = live(0);
    let _ = d.track(100, 2);
    reply(&mut d, CMD_TRACK, 4);
    assert!(d.poll(100 + REASK_MS).is_some()); // after the first wait only
    reply(&mut d, CMD_LIVE, 0);
    assert!(d.poll(100 + REASK_MS + KEEPALIVE_MS).is_some()); // keep-alive; back-off reset
    let seq = d.seq;
    super::reply_to(&mut d, seq, CMD_LIVE, 0, &super::status_bytes(5, 1, 31));
    let _ = d.track(6000, 2);
    reply(&mut d, CMD_TRACK, 4);
    let m = d.poll(6000 + REASK_MS).unwrap();
    assert_eq!(cmd_args(&m)[..2], [CMD_LIVE, 1]);
}

#[test]
fn no_write_or_user_read_waits_for_anything() {
    let mut d = live(0);
    let m = d
        .step_edit(1000, StepEdit::new(2, 5, StepOp::Trig, 60, 100, 14))
        .unwrap();
    assert_eq!(cmd_args(&m)[0], super::super::types::CMD_STEP);
    assert_eq!(cmd_args(&d.steps_read(1000, 2, 0).unwrap())[0], CMD_STEPS);
    assert!(d.mixer_set(1000, 2, MixParam::Vol, 90).is_some());
    assert_eq!(cmd_args(&d.mixer_read(1000).unwrap())[0], CMD_MIXER);
    assert!(d.track(1000, 3).is_some() && d.track_read(1000).is_some());
}

#[test]
fn protocol_11_quiet_digitone_drops_to_the_fallback_rates() {
    let mut s = Sim::new(11, 124, true);
    s.run(0, 2000);
    let c0 = s.by_cmd;
    let tot0 = s.total();
    s.follow_reads = 0;
    s.run(2000, 62_000);
    let n = |c: u8| s.by_cmd[usize::from(c)] - c0[usize::from(c)];
    assert!((235..=245).contains(&n(CMD_LIVE)), "{}", n(CMD_LIVE)); // 4 a second
    assert!(n(CMD_STEPS) <= 2 * 13); // two pages every 5 s
    assert!(n(CMD_MIXER) <= 31); // every 2 s
    assert_eq!(s.follow_reads, 0);
    assert!(n(CMD_SCALE) <= 61);
    assert!(s.total() - tot0 <= 6 * 60);
}

#[test]
fn the_step_tools_add_no_request_to_the_quiet_state() {
    let mut a = Sim::new(11, 124, true);
    let mut b = Sim::new(11, 124, true);
    b.probe_grid = true;
    a.run(0, 2000);
    b.run(0, 2000);
    let (ta, tb) = (a.total(), b.total());
    assert_eq!(tb, ta + 1); // the probe, in the connect window
    a.run(2000, 62_000);
    b.run(2000, 62_000);
    assert_eq!(a.total() - ta, b.total() - tb);
}

#[test]
fn protocol_11_an_edit_reads_once_at_the_status_answer() {
    let mut s = Sim::new(11, 124, true);
    s.run(0, 20_000);
    for round in 0..3u32 {
        let from = 20_000 + round * 6000;
        s.run(from, from + 1000);
        let before = s.steps_pages;
        s.dn2.edit = s.dn2.edit.wrapping_add(1);
        for t in from + 1000..from + 1251 {
            s.pass(t);
            if s.steps_pages != before {
                break;
            }
        }
        assert_eq!(s.steps_pages, before + 2); // within one status period
        s.run(from + 1251, from + 1900);
        assert_eq!(s.steps_pages, before + 2); // once for the change
        s.run(from + 1900, from + 6000);
    }
}

#[test]
fn protocol_11_a_mute_change_reads_the_mixer_not_the_steps() {
    let mut s = Sim::new(11, 124, true);
    s.run(0, 12_100);
    let steps = s.by_cmd[usize::from(CMD_STEPS)];
    let mixer = s.by_cmd[usize::from(CMD_MIXER)];
    s.dn2.mix += 1;
    s.run(12_100, 12_300);
    assert_eq!(s.by_cmd[usize::from(CMD_MIXER)], mixer + 1);
    assert_eq!(s.by_cmd[usize::from(CMD_STEPS)], steps);
}

#[test]
fn protocol_12_quiet_reads_the_mixer_only_on_the_5_s_fallback() {
    let mut s = Sim::new(12, 125, true);
    s.run(0, 2000);
    let c0 = s.by_cmd;
    s.run(2000, 62_000);
    let n = |c: u8| s.by_cmd[usize::from(c)] - c0[usize::from(c)];
    assert!((11..=13).contains(&n(CMD_MIXER)), "{}", n(CMD_MIXER));
    assert!(n(CMD_STEPS) <= 2 * 13);
    assert_eq!(s.follow_reads, 0);
}

#[test]
fn protocol_12_a_counter_change_reads_the_mixer_once_within_a_pass() {
    let mut s = Sim::new(12, 125, true);
    s.run(0, 12_100);
    let steps = s.by_cmd[usize::from(CMD_STEPS)];
    let mixer = s.by_cmd[usize::from(CMD_MIXER)];
    s.dn2.fad += 1;
    for t in 12_100..12_351 {
        s.pass(t);
        if s.by_cmd[usize::from(CMD_MIXER)] != mixer {
            break;
        }
    }
    assert_eq!(s.by_cmd[usize::from(CMD_MIXER)], mixer + 1);
    s.run(12_351, 12_900);
    assert_eq!(s.by_cmd[usize::from(CMD_MIXER)], mixer + 1);
    assert_eq!(s.by_cmd[usize::from(CMD_STEPS)], steps);
}

#[test]
fn protocol_10_keeps_the_old_rates() {
    let mut s = Sim::new(10, 119, true);
    s.run(0, 2000);
    let c0 = s.by_cmd;
    s.follow_reads = 0;
    s.run(2000, 62_000);
    let n = |c: u8| s.by_cmd[usize::from(c)] - c0[usize::from(c)];
    assert!(!s.d.proto11());
    assert!(
        (2 * 59..=2 * 61).contains(&n(CMD_STEPS)),
        "{}",
        n(CMD_STEPS)
    );
    assert!((190..=205).contains(&n(CMD_MIXER)), "{}", n(CMD_MIXER));
    assert!((235..=245).contains(&s.follow_reads), "{}", s.follow_reads);
    assert_eq!(s.d.take_changes(), 0);
}

#[test]
fn protocol_11_unanswered_sends_only_the_retries() {
    let mut s = Sim::new(11, 124, false);
    s.run(0, 60_000);
    assert!(!s.d.is_live());
    assert!(s.by_cmd[usize::from(CMD_STEPS)] == 0 && s.by_cmd[usize::from(CMD_MIXER)] == 0);
    assert_eq!(s.follow_reads, 0);
    assert!(s.total() <= 70);
}

#[test]
fn another_hosts_bits_survive_a_whole_session() {
    let mut s = Sim::new(21, 131, true);
    s.dn2.bits = 0x20; // another host holds the cue pair
    s.run(0, 30_000);
    assert!(s.d.is_live() && s.dn2.bits == 0x21);
    s.dn2.bits = 0x20; // another host's LIVE ON took the note push away
    s.run(30_000, 30_300);
    assert_eq!(s.dn2.bits, 0x21);
    let bye = s.d.end().unwrap();
    s.dn2.answer(&mut s.d, &bye);
    assert_eq!(s.dn2.bits, 0x20);
}

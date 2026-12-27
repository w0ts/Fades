//! The FM-1's set-up against a stand-in that answers as the box does.

use super::super::fm1_matrix::Matrix;
use super::*;

const NONE: Matrix = Matrix::NOWHERE;

/// A stand-in FM-1: three globals, the clock input the last.
struct Fake {
    names: &'static str,
    globals: u8,
    channels: u8,
    clock: u16,
    masks: Option<Vec<u8>>,
    asked: Vec<Vec<u8>>,
    /// Commands that get no answer.
    deaf: Vec<u8>,
}

fn text(t: &str) -> Vec<u8> {
    [t.as_bytes(), &[0]].concat()
}

fn value(v: u16) -> [u8; 2] {
    wide(v + ZERO)
}

impl Fake {
    fn new(names: &'static str) -> Self {
        Self {
            names,
            globals: 3,
            channels: 8,
            clock: 3,
            masks: None,
            asked: Vec::new(),
            deaf: Vec::new(),
        }
    }

    fn info(&self) -> Vec<u8> {
        let mut a = text("FELUCCA 2.0");
        a.extend([2, 90, 0, self.globals, 0, 64, 40, 0]);
        a.extend(text("VA"));
        a.extend(text("FM6"));
        a.extend([4, 7, 0, 1]);
        a.extend([0x53, 1, 3]);
        let (first, second) = self.names.split_once('|').unwrap_or((self.names, ""));
        for (tag, names) in [(0x66, first), (0x67, second)] {
            a.extend([tag, names.len() as u8]);
            a.extend(names.as_bytes());
        }
        a
    }

    fn desc(id: u8) -> Vec<u8> {
        let mut a = vec![if id == 2 { ENUM } else { 0 }];
        a.extend(value(0));
        a.extend(value(5));
        a.extend(value(3));
        a.extend(text(if id == 2 { "SYNC" } else { "BPM" }));
        a.extend(text(""));
        for name in ["INT", "USB", "TRS", "AUTO", "BLE", "LINK"] {
            a.extend(text(name));
        }
        a
    }

    fn matrix(&mut self, args: &[u8]) -> Vec<u8> {
        let held = self.masks.is_some();
        match args[0] {
            0 => {
                let pad = if held { 12 } else { 0 };
                let mut a = vec![0, 0, 1, self.channels, 16, u8::from(held) << 2, 50, pad];
                a.extend([0; 24]);
                a.push(MASKS as u8);
                a.extend([0; 3 * MASKS]);
                a
            }
            1 => {
                self.masks = Some(args[3..].to_vec());
                vec![1, 0, 4]
            }
            op => vec![op, u8::from(!held), 0],
        }
    }

    fn answer(&mut self, m: &[u8]) -> Option<Vec<u8>> {
        self.asked.push(m.to_vec());
        let (cmd, args) = (m[4], &m[5..m.len() - 1]);
        if self.deaf.contains(&cmd) {
            return None;
        }
        let answer = match cmd {
            INFO => self.info(),
            DESC => [args, &Self::desc(args[1])[..]].concat(),
            GET => [args, &value(self.clock)[..]].concat(),
            SET => {
                self.clock = (u16::from(args[3]) | u16::from(args[4]) << 7) - ZERO;
                args.to_vec()
            }
            MATRIX => self.matrix(args),
            _ => return None,
        };
        Some(frame(cmd, &answer))
    }
}

/// Runs both for `ms` milliseconds from `now`.
fn talk(s: &mut Setup, box_: &mut Fake, now: &mut Instant, ms: u64) {
    for _ in 0..ms / 10 {
        *now += Duration::from_millis(10);
        if let Some(m) = s.tick(*now)
            && let Some(a) = box_.answer(&m)
        {
            s.on_message(&a, *now);
        }
    }
}

const FULL: &str = "opti_backup_4 opti_nav_1|opti_uamx_1";

#[test]
fn an_fm1_is_set_to_the_usb_clock_and_the_deck_s_routes_then_put_back() {
    let (mut s, mut b, mut now) = (
        Setup::new(Matrix::default()),
        Fake::new(FULL),
        Instant::now(),
    );
    talk(&mut s, &mut b, &mut now, 500);
    assert!(s.is_ready() && s.holds_routes() && s.follows_usb());
    assert_eq!(b.clock, 1, "USB");
    assert!((s.gain() - 3.981).abs() < 0.01, "12 dB back");
    let masks = b.masks.clone().unwrap();
    assert_eq!(masks[2..4], [0b11, 0], "track 1 on the first pair");
    assert_eq!(masks[10..12], [0b100_0000, 1], "the drum bus on the last");
    for m in s.farewell() {
        b.answer(&m);
    }
    assert_eq!(b.clock, 3, "as it was");
    assert_eq!(b.asked.last().unwrap()[4], SET);
}

#[test]
fn the_routes_are_kept_and_taken_again_when_the_box_let_them_go() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(FULL), Instant::now());
    talk(&mut s, &mut b, &mut now, 500);
    b.asked.clear();
    talk(&mut s, &mut b, &mut now, 6_000);
    let keeps = b.asked.iter().filter(|m| m[4..6] == [MATRIX, 2]).count();
    assert!((2..=3).contains(&keeps), "{keeps}");
    b.masks = None;
    talk(&mut s, &mut b, &mut now, 2_500);
    assert!(b.masks.is_some() && s.holds_routes());
    s.set_routes(Matrix::default());
    talk(&mut s, &mut b, &mut now, 50);
    assert_eq!(b.masks.unwrap()[2], 0b11, "new routes go at once");
}

#[test]
fn a_box_without_the_matrix_still_takes_the_clock() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new("opti_nav_1"), Instant::now());
    talk(&mut s, &mut b, &mut now, 3_000);
    assert!(s.is_ready() && s.follows_usb() && !s.holds_routes());
    assert!((s.gain() - 1.0).abs() < f32::EPSILON);
    assert!(b.asked.iter().all(|m| m[4] != MATRIX));
}

#[test]
fn another_firmware_is_only_asked_what_it_is() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(""), Instant::now());
    talk(&mut s, &mut b, &mut now, 5_000);
    assert!(s.is_ready());
    assert_eq!(b.asked.len(), 1);
    assert_eq!(s.farewell().len(), 0);
}

#[test]
fn a_box_that_does_not_answer_is_given_up() {
    for deaf in [INFO, MATRIX, DESC, GET, SET] {
        let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(FULL), Instant::now());
        b.deaf = vec![deaf];
        talk(&mut s, &mut b, &mut now, 3_000);
        assert!(s.is_ready(), "{deaf}");
    }
}

#[test]
fn a_box_that_answers_late_is_set_up_all_the_same() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(FULL), Instant::now());
    b.deaf = vec![INFO];
    talk(&mut s, &mut b, &mut now, 1_500);
    assert!(s.is_ready() && !s.follows_usb(), "its deck does not wait");
    b.deaf.clear();
    talk(&mut s, &mut b, &mut now, 3_000);
    assert!(s.follows_usb() && s.holds_routes());
}

#[test]
fn routes_changed_during_the_set_up_reach_the_box() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(FULL), Instant::now());
    while b.masks.is_none() {
        talk(&mut s, &mut b, &mut now, 10);
    }
    assert!(!s.is_ready());
    s.set_routes(Matrix::default());
    talk(&mut s, &mut b, &mut now, 500);
    assert_eq!(b.masks.unwrap()[2], 0b11);
}

#[test]
fn a_clock_input_on_usb_already_is_left_alone() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(FULL), Instant::now());
    b.clock = 1;
    talk(&mut s, &mut b, &mut now, 1_000);
    assert!(s.is_ready() && s.follows_usb());
    assert!(b.asked.iter().all(|m| m[4] != SET));
    assert_eq!(s.farewell().len(), 1, "the routes alone");
}

#[test]
fn a_build_without_live_editing_is_not_asked_for_its_settings() {
    let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new("opti_backup_4"), Instant::now());
    b.globals = 0;
    talk(&mut s, &mut b, &mut now, 100);
    assert!(s.is_ready());
    assert_eq!(b.asked.len(), 1, "INFO alone");
}

#[test]
fn a_box_of_four_channels_takes_a_channel_per_stem() {
    let (mut s, mut b, mut now) = (
        Setup::new(Matrix::default()),
        Fake::new(FULL),
        Instant::now(),
    );
    b.channels = 4;
    talk(&mut s, &mut b, &mut now, 500);
    assert!(s.holds_routes());
    assert_eq!(b.masks.unwrap()[2..10], [1, 0, 2, 0, 4, 0, 8, 0]);
}

#[test]
fn snapshots_are_there_when_the_firmware_names_them() {
    for (names, there) in [("opti_backup_4 opti_openprj_1", true), (FULL, false)] {
        let (mut s, mut b, mut now) = (Setup::new(NONE), Fake::new(names), Instant::now());
        assert!(!s.has_snapshots() && !s.is_waiting());
        assert!(s.tick(now).is_some() && s.is_waiting());
        talk(&mut s, &mut b, &mut now, 2_000);
        assert_eq!(s.has_snapshots(), there, "{names}");
        assert!(s.is_ready() && !s.is_waiting());
    }
}

#[test]
fn broken_messages_change_nothing() {
    let mut s = Setup::new(NONE);
    let now = Instant::now();
    s.tick(now);
    for m in [
        &[][..],
        &[0xF0],
        &[0xF0, 0x7D, 0x46, 0x4C, 0xF7],
        &[0xF0, 0x7E, 1, 0xF7],
    ] {
        s.on_message(m, now);
        assert!(!s.is_ready());
    }
    s.on_message(&frame(INFO, &[65, 66]), now);
    assert!(s.is_ready() && !s.holds_routes());
}

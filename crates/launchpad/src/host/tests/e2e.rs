//! The whole link: the Launchpad appears, enters Programmer mode, live
//! control comes up, a pad plays and lights, and leaving lets go of
//! everything.

use super::{Rig, x};
use crate::host::{ATTACH_WAIT_MS, LIGHTS_AGAIN_MS, PadPort, SETTLE_MS};
use crate::live::NOTES;
use crate::live::types::{CMD_LIVE, CMD_PLAY, PlayOp};

/// The other host's LIVE ON bit.
const OTHER: u8 = 0x04;
/// The bottom-left pad.
const PAD: u8 = 11;

/// The colour the pad light messages last gave `note` (pads are Note
/// Ons on the lights port).
fn light_of(pad: &[(PadPort, Vec<u8>)], note: u8) -> Option<u8> {
    pad.iter()
        .rev()
        .find(|(port, m)| {
            *port == PadPort::Lights && m.len() == 3 && m[0] & 0xF0 == 0x90 && m[1] == note
        })
        .map(|(_, m)| m[2])
}

/// Programmer mode answered and every light out at the returned time.
fn attach(r: &mut Rig) -> u32 {
    r.dn2.push = OTHER;
    r.pump(0);
    r.pump(10);
    assert!(r.host.live().is_live());
    let mut t = ATTACH_WAIT_MS;
    r.pump(t);
    let start = x().sysex(&[0x0E, 0x01]);
    assert!(r.pad.contains(&(PadPort::Sysex, start.clone())));
    r.host.from_pad(&start, t + 3); // it answers with the same message
    r.pump(t + 3);
    assert!(r.pad.contains(&(PadPort::Sysex, x().sysex(&[0x09, 0x01]))));
    t += 3 + SETTLE_MS;
    loop {
        let n = r.pad.len();
        r.pump(t);
        if r.pad.len() == n {
            break;
        }
        t += LIGHTS_AGAIN_MS;
    }
    assert!(r.host.pad().lit(t));
    t
}

#[test]
fn attach_play_a_pad_and_leave() {
    let mut r = Rig::new();
    let t = attach(&mut r);
    let idle = light_of(&r.pad, PAD).expect("the pad was lit");

    // a press: PLAY to the Digitone, and its light
    let from = r.dn2.got.len();
    r.host.from_pad(&[0x90, PAD, 100], t + 5);
    r.pump(t + 5);
    assert_eq!(r.sent(from, CMD_PLAY), 1);
    let play = r.last(CMD_PLAY).expect("PLAY");
    assert_eq!(play[1], PlayOp::On as u8);
    assert_eq!(play[3], 100);
    let held = light_of(&r.pad, PAD).expect("the pad's light");
    assert_ne!(held, idle);

    // leaving while it is held
    let from = r.dn2.got.len();
    let n = r.pad.len();
    let out = r.host.end(t + 20);
    r.take(out, t + 20);
    let reqs = &r.dn2.got[from..];
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[0][2..],
        [CMD_PLAY, play[0], PlayOp::Off as u8, play[2], 0]
    );
    assert_eq!(
        reqs[1][2..],
        [CMD_LIVE, 1, OTHER],
        "the other host keeps its bit"
    );
    assert_eq!(r.dn2.push & NOTES, 0);
    let left = &r.pad[n..];
    assert!(
        left[..left.len() - 1].iter().all(|(_, m)| m[2] == 0),
        "dark"
    );
    assert_eq!(
        left.last(),
        Some(&(PadPort::Sysex, x().sysex(&[0x0E, 0x00])))
    );

    // nothing after
    r.host.from_pad(&[0x90, PAD, 100], t + 30);
    assert_eq!(r.host.pump(t + 30), crate::host::Out::default());
    assert_eq!(r.host.next_wake_ms(t + 30), u32::MAX);
}

#[test]
fn leaving_alone_on_the_digitone_lets_live_control_off() {
    let mut r = Rig::new();
    r.pump(0);
    r.pump(10);
    assert!(r.host.live().is_live());
    let out = r.host.end(20);
    r.take(out, 20);
    assert_eq!(r.last(CMD_LIVE), Some(vec![2]));
}

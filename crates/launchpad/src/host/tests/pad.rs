//! The Launchpad's link: into Programmer mode, the setup, the lights,
//! the refresh, leaving.

use super::x;
use crate::host::{
    ACK_TRIES, ACK_WAIT_MS, ATTACH_WAIT_MS, LIGHTS_AGAIN_MS, LIGHTS_PER_PUMP, PadLink, PadPort,
    REFRESH_MS, SETTLE_MS,
};
use crate::lpx::find;
use crate::lpx::frame::{Frame, LEDS, Led};

/// No message.
fn nothing() -> Vec<(PadPort, Vec<u8>)> {
    Vec::new()
}

fn lit_frame() -> Frame {
    let mut f = Frame::default();
    for i in 0..LEDS {
        f.led[i] = Led::on(5);
    }
    f
}

/// The X's answer: Programmer mode on (1) or off (0).
fn ack(on: u8) -> Vec<u8> {
    x().sysex(&[0x0E, on])
}

/// A link brought to its lights at the returned time.
fn settled() -> (PadLink, u32) {
    let mut p = PadLink::new(x());
    let f = Frame::default();
    assert_eq!(p.pump(0, &f), nothing());
    assert_eq!(p.pump(ATTACH_WAIT_MS, &f), [(PadPort::Sysex, ack(1))]);
    assert!(p.on_message(&ack(1), ATTACH_WAIT_MS + 5));
    let setup = p.pump(ATTACH_WAIT_MS + 5, &f);
    assert_eq!(setup.len(), 2);
    assert!(setup.iter().all(|(port, _)| *port == PadPort::Sysex));
    (p, ATTACH_WAIT_MS + 5 + SETTLE_MS)
}

#[test]
fn the_first_message_waits_after_the_launchpad_appears() {
    let mut p = PadLink::new(x());
    let f = Frame::default();
    assert_eq!(p.pump(100, &f), nothing());
    assert_eq!(p.next_wake_ms(100), ATTACH_WAIT_MS);
    assert_eq!(p.pump(100 + ATTACH_WAIT_MS - 1, &f), nothing());
    assert_eq!(p.pump(100 + ATTACH_WAIT_MS, &f).len(), 1);
}

#[test]
fn the_start_goes_again_until_it_answers_then_the_lights_go_anyway() {
    let mut p = PadLink::new(x());
    let f = lit_frame();
    p.pump(0, &f);
    let mut t = ATTACH_WAIT_MS;
    for _ in 1..ACK_TRIES {
        assert_eq!(p.pump(t, &f), [(PadPort::Sysex, ack(1))]);
        assert_eq!(p.pump(t + 1, &f), nothing());
        t += ACK_WAIT_MS;
    }
    assert_eq!(p.pump(t, &f), [(PadPort::Sysex, ack(1))]);
    // no answer after the last try: the setup at the next pass, then the lights
    t += 1;
    let setup = p.pump(t, &f);
    assert_eq!(setup.len(), 2);
    assert_eq!(p.pump(t + SETTLE_MS - 1, &f), nothing());
    assert_eq!(p.next_wake_ms(t + 1), SETTLE_MS - 1);
    let lights = p.pump(t + SETTLE_MS, &f);
    assert_eq!(lights.len(), LIGHTS_PER_PUMP);
    assert!(lights.iter().all(|(port, _)| *port == PadPort::Lights));
}

#[test]
fn the_lights_go_a_budget_a_pass_and_then_only_what_changed() {
    let (mut p, t) = settled();
    let mut f = lit_frame();
    let mut sent = 0;
    let mut now = t;
    loop {
        let n = p.pump(now, &f).len();
        if n == 0 {
            break;
        }
        assert!(n <= LIGHTS_PER_PUMP);
        if n == LIGHTS_PER_PUMP {
            assert!(p.next_wake_ms(now) <= LIGHTS_AGAIN_MS, "more may wait");
        }
        sent += n;
        now += LIGHTS_AGAIN_MS;
    }
    assert_eq!(sent, LEDS, "every light once");
    f.led[0] = Led::on(9);
    assert_eq!(p.pump(now, &f), [(PadPort::Lights, vec![0x90, 11, 9])]);
    assert_eq!(p.pump(now + 1, &f), nothing());
}

#[test]
fn every_light_again_and_the_mode_query_every_refresh() {
    let (mut p, t) = settled();
    let f = lit_frame();
    let mut now = t;
    while !p.pump(now, &f).is_empty() {
        now += LIGHTS_AGAIN_MS;
    }
    let refresh = t + REFRESH_MS;
    assert!(p.next_wake_ms(now) <= refresh - now);
    assert_eq!(p.pump(refresh, &f), [(PadPort::Sysex, x().sysex(&[0x0E]))]);
    assert_eq!(
        p.pump(refresh + 1, &f).len(),
        LIGHTS_PER_PUMP,
        "all of them again"
    );
}

#[test]
fn an_answer_out_of_the_mode_brings_it_back_in() {
    let (mut p, t) = settled();
    let f = Frame::default();
    assert!(p.on_message(&ack(0), t + 50));
    assert_eq!(p.pump(t + 50, &f), [(PadPort::Sysex, ack(1))]);
    assert!(
        !p.on_message(&[0x90, 11, 100], t + 60),
        "a pad is not an answer"
    );
}

#[test]
fn a_model_that_answers_nothing_gets_one_start_and_no_query() {
    let mk2 = find("Launchpad MK2").expect("the MK2");
    let mut p = PadLink::new(mk2);
    let f = lit_frame();
    p.pump(0, &f);
    assert_eq!(p.pump(ATTACH_WAIT_MS, &f).len(), 1);
    assert_eq!(
        p.pump(ATTACH_WAIT_MS + 1, &f),
        nothing(),
        "no setup messages"
    );
    let t = ATTACH_WAIT_MS + 1 + SETTLE_MS;
    let mut now = t;
    while !p.pump(now, &f).is_empty() {
        now += LIGHTS_AGAIN_MS;
    }
    let again = p.pump(t + REFRESH_MS, &f);
    assert!(again.iter().all(|(port, _)| *port == PadPort::Lights));
    assert_eq!(again.len(), LIGHTS_PER_PUMP);
}

#[test]
fn leaving_turns_every_light_off_and_puts_it_back_in_its_own_mode() {
    let (mut p, t) = settled();
    let f = lit_frame();
    p.pump(t, &f);
    let out = p.leave();
    let (last, lights) = out.split_last().expect("messages");
    assert_eq!(*last, (PadPort::Sysex, x().sysex(&[0x0E, 0x00])));
    assert_eq!(lights.len(), LEDS);
    assert!(
        lights
            .iter()
            .all(|(port, m)| *port == PadPort::Lights && m[2] == 0)
    );
}

#[test]
fn leaving_before_anything_was_sent_sends_nothing() {
    let mut p = PadLink::new(x());
    p.pump(0, &Frame::default());
    assert_eq!(p.leave(), nothing());
}

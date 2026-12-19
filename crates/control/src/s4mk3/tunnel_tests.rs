//! A controller behind the bridge box, driven by the same driver as over
//! the system's HID: its reports reach the S4 MK2 parser and its lights go
//! back down through the tunnel.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use super::*;
use crate::tunnel::hub::tests::{attach_s4, hub_with_box, input, up_frames};
use crate::tunnel::message::{Down, Up};

const WAIT: Duration = Duration::from_secs(5);

fn outputs() -> (Sender<Leds>, Outputs) {
    let (led_tx, leds) = channel();
    let outputs = Outputs {
        leds,
        meters: channel().1,
        rings: channel().1,
        motors: channel().1,
        calibration: channel().1,
        reports: channel().1,
    };
    (led_tx, outputs)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_tunnelled_s4_mk2_plays_and_lights_like_a_local_one() {
    let layout: &'static Layout = &crate::kontrol::s4mk2::LAYOUT;
    let (hub, fake) = hub_with_box();
    attach_s4(&hub, 1);
    let device = hub
        .claim(layout.vendor_id, layout.product_id)
        .expect("the S4 MK2");
    let (events_tx, events) = channel();
    let (led_tx, outputs) = outputs();
    let running = Arc::new(AtomicBool::new(true));
    let alive = Arc::clone(&running);
    let driver = std::thread::spawn(move || {
        let mut last = Sent::default();
        run(
            layout,
            &device,
            &events_tx,
            &outputs,
            &mut last,
            &|| alive.load(Ordering::Relaxed),
            &|| {},
        );
    });

    // On connect the driver sets the brightness of the lights the device drives itself.
    wait_for("the brightness feature report", || {
        fake.lock().unwrap().downs.iter().any(|(_, d)| {
            matches!(d, Down::Control { setup, data, .. } if setup[1] == 0x09 && data.first() == Some(&0xF0))
        })
    });

    // Left PLAY: report 1, byte 0x0D, bit 0.
    let mut report = vec![0u8; 20];
    report[0] = 0x01;
    report[0x0D] = 0x01;
    hub.receive(&input(1, report));
    let play = Input::Hid("Left.Play".into());
    let until = Instant::now() + WAIT;
    loop {
        let (source, event) = events.recv_timeout(WAIT).expect("an event");
        assert_eq!(source, crate::kontrol::s4mk2::SOURCE);
        if event.input == play && event.pressed == Some(true) {
            break;
        }
        assert!(Instant::now() < until, "no Left.Play press");
    }

    // A light goes back down as the device's own output reports.
    let decoder = Decoder::new(layout);
    let mut leds = Leds::for_layout(layout);
    leds.set(&decoder, "Left.Play", colour::WHITE, true);
    led_tx.send(leds).expect("driver running");
    wait_for("the light reports", || {
        let ids: Vec<u8> = fake
            .lock()
            .unwrap()
            .downs
            .iter()
            .filter_map(|(_, d)| match d {
                Down::Output {
                    endpoint: 0x04,
                    data,
                    ..
                } => data.first().copied(),
                _ => None,
            })
            .collect();
        [0x80, 0x81, 0x82].iter().all(|id| ids.contains(id))
    });

    // The device leaves the box: the driver lets go of what was held.
    hub.receive(&up_frames(1, &Up::Detach));
    driver.join().expect("driver thread");
    let released = events
        .try_iter()
        .any(|(_, e)| e.input == play && e.pressed == Some(false));
    assert!(released, "Left.Play released when the device left");
    assert!(running.load(Ordering::Relaxed));
}

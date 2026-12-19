//! The S4 MK1's link: its bulk endpoints, on the computer's USB or behind
//! the bridge box, kept connected while the app holds the controller.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::{Blocks, led_messages};
use crate::InputEvent;
use crate::bulk_port::BulkPort;
use crate::s4mk3::{Decoder, Layout, LinkStatus, Outputs};

const COMMANDS: u8 = 0x01;
const LEDS: u8 = 0x08;
pub(crate) const INPUT: u8 = 0x84;
/// Asks the device who it is; it streams its controls afterwards.
const DEVICE_INFO: u8 = 0x01;
const READ: Duration = Duration::from_millis(10);
/// Set to print every decoded control to stderr, for testing the hardware.
const TRACE: &str = "FADES_CONTROL_TRACE";

/// Keeps the controller connected: on the computer's USB when it is plugged
/// in there (not on iOS), otherwise behind the bridge box.
pub(crate) fn supervise(
    layout: &'static Layout,
    events: &Sender<(String, InputEvent)>,
    outputs: &Outputs,
    running: &AtomicBool,
    status: &LinkStatus,
    wake: &dyn Fn(),
) {
    let mut leds = None;
    while running.load(Ordering::Relaxed) {
        let held = status.held();
        #[cfg(not(target_os = "ios"))]
        let local = super::usb::find(layout);
        #[cfg(target_os = "ios")]
        let local: Option<std::convert::Infallible> = None;
        let boxed = crate::tunnel::present(layout.vendor_id, layout.product_id);
        status.set_present(local.is_some() || boxed, wake);
        let wanted = || running.load(Ordering::Relaxed) && status.held();
        let connected = |port: &dyn BulkPort, leds: &mut Option<Vec<u8>>| {
            status.set_problem(None);
            status.connected.store(true, Ordering::Relaxed);
            wake();
            run(layout, port, events, outputs, leds, &wanted, wake);
        };
        match local.filter(|_| held) {
            #[cfg(not(target_os = "ios"))]
            Some(device) => match super::usb::open(&device) {
                Ok((handle, interface)) => {
                    connected(&handle, &mut leds);
                    let _ = handle.release_interface(interface);
                    // Closed before the app hears it is let go of.
                    drop(handle);
                    status.connected.store(false, Ordering::Relaxed);
                    wake();
                }
                Err(problem) => status.set_problem(problem),
            },
            _ => {
                let device = held
                    .then(|| crate::tunnel::claim_device(layout.vendor_id, layout.product_id))
                    .flatten();
                if let Some(device) = device {
                    connected(&device, &mut leds);
                    drop(device);
                    status.connected.store(false, Ordering::Relaxed);
                    wake();
                }
            }
        }
        if let Some(latest) = outputs.leds.try_iter().last() {
            leds = Some(latest.0);
        }
        outputs.drain_unused();
        status.pause(held, running, || {});
    }
}

fn run(
    layout: &'static Layout,
    port: &dyn BulkPort,
    events: &Sender<(String, InputEvent)>,
    outputs: &Outputs,
    leds: &mut Option<Vec<u8>>,
    wanted: &dyn Fn() -> bool,
    wake: &dyn Fn(),
) {
    let source = layout.source;
    let mut decoder = Decoder::new(layout);
    let mut blocks = Blocks::default();
    let trace = fades_formats::env::var_os(TRACE).is_some();
    if port.start_reading(INPUT).is_err() {
        return;
    }
    let _ = port.write_bulk(COMMANDS, &[DEVICE_INFO]);
    let mut sent: Option<Vec<u8>> = None;
    let mut buf = [0u8; 512];
    while wanted() {
        outputs.drain_unused();
        if let Some(latest) = outputs.leds.try_iter().last() {
            *leds = Some(latest.0);
        }
        if let Some(now) = leds.as_ref().filter(|now| sent.as_ref() != Some(*now)) {
            for message in led_messages(sent.as_deref(), now) {
                if port.write_bulk(LEDS, &message).is_err() {
                    return;
                }
            }
            sent = Some(now.clone());
        }
        let Ok(n) = port.read_bulk(INPUT, &mut buf, READ) else {
            return;
        };
        let mut woke = false;
        for report in blocks.feed(&buf[..n]) {
            for e in decoder.decode(&report) {
                if trace {
                    eprintln!("{source}: {} = {} (raw {})", e.input, e.value, e.raw);
                }
                drop(events.send((source.into(), e)));
                woke = true;
            }
        }
        if woke {
            wake();
        }
    }
}

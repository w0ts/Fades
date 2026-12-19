//! The hub against a fake bridge box: devices coming and going, reports
//! both ways, control requests and large descriptors in several frames.

use std::sync::{Arc, Mutex, Weak};

use super::*;
use crate::tunnel::codec::{self, FRAME_MAX_UP};
use crate::tunnel::descriptor::tests::CONFIG;
use crate::tunnel::message::kind;

/// What the fake box received, and how it answers control requests.
#[derive(Default)]
pub(crate) struct FakeBox {
    pub(crate) downs: Vec<(u8, Down)>,
    reader: SysexReader,
    joiner: Joiner,
}

/// The frames of a message from the box, as the box chunks it.
pub(crate) fn up_frames(device: u8, message: &Up) -> Vec<u8> {
    let (kind, payload) = message.encode();
    codec::frames(kind, device, &payload, FRAME_MAX_UP).concat()
}

/// A hub wired to a fake box that answers every control request at once:
/// a `GET_REPORT` with a report of the asked length, its id first.
pub(crate) fn hub_with_box() -> (Arc<Hub>, Arc<Mutex<FakeBox>>) {
    let hub = Hub::new();
    let fake = Arc::new(Mutex::new(FakeBox::default()));
    let (weak, box_side): (Weak<Hub>, _) = (Arc::downgrade(&hub), Arc::clone(&fake));
    hub.set_sink(Some(Box::new(move |frame: &[u8]| {
        let mut answers = Vec::new();
        {
            let mut b = box_side.lock().unwrap();
            let b = &mut *b;
            for sysex in b.reader.push(frame) {
                let (header, payload) = codec::parse(&sysex).expect("a tunnel frame");
                if let Joined::Done(k, device, payload) = b.joiner.push(header, payload) {
                    let down = Down::decode(k, &payload).expect("a down message");
                    if let Down::Control { tag, setup, .. } = &down {
                        let length = usize::from(u16::from_le_bytes([setup[6], setup[7]]));
                        let mut data = vec![0u8; if setup[0] & 0x80 != 0 { length } else { 0 }];
                        if let Some(first) = data.first_mut() {
                            *first = setup[2];
                        }
                        let result = Up::ControlResult {
                            tag: *tag,
                            status: Status::Done,
                            data,
                        };
                        answers.push(up_frames(device, &result));
                    }
                    b.downs.push((device, down));
                }
            }
        }
        if let Some(hub) = weak.upgrade() {
            for a in &answers {
                hub.receive(a);
            }
        }
    })));
    (hub, fake)
}

pub(crate) fn s4_attach() -> Attach {
    Attach {
        vendor_id: 0x17CC,
        product_id: 0x1310,
        bcd_device: 0x0100,
        speed: 1,
        device_descriptor: vec![
            18, 1, 0, 2, 0, 0, 0, 64, 0xCC, 0x17, 0x10, 0x13, 0, 1, 1, 2, 0, 1,
        ],
        configuration: CONFIG.to_vec(),
        product: Some("Kontrol S4 MK2".into()),
        // a report descriptor the size of the S4 MK2's, so ATTACH takes several frames
        hid_reports: vec![(2, (0..1168u32).map(|i| (i % 251) as u8).collect())],
        streams: vec![(2, 0x84)],
        ..Attach::default()
    }
}

fn hello() -> Up {
    Up::Hello(Hello {
        protocol: 1,
        version: [0, 1, 0],
        board: 2,
        host_speed: 2,
        link_speed: 2,
        frame_max: 256,
        message_max: 1024,
        devices: 4,
    })
}

pub(crate) fn attach_s4(hub: &Hub, device: u8) {
    hub.receive(&up_frames(0, &hello()));
    hub.receive(&up_frames(device, &Up::Attach(Box::new(s4_attach()))));
}

pub(crate) fn input(device: u8, data: Vec<u8>) -> Vec<u8> {
    up_frames(
        device,
        &Up::Input {
            time_us: 1000,
            interface: 2,
            endpoint: 0x84,
            data,
        },
    )
}

#[test]
fn a_large_attach_arrives_in_several_frames_split_anyhow() {
    let (hub, _) = hub_with_box();
    hub.receive(&up_frames(0, &hello()));
    let payload = Up::Attach(Box::new(s4_attach())).encode().1;
    let frames = codec::frames(kind::ATTACH, 3, &payload, FRAME_MAX_UP);
    assert!(frames.len() >= 5, "{} frames", frames.len());
    // an input of another device comes between two frames, and the bytes
    // come in odd pieces
    let other = input(9, vec![1, 2]);
    for (i, frame) in frames.iter().enumerate() {
        if i == 2 {
            hub.receive(&other);
        }
        frame.chunks(7).for_each(|piece| hub.receive(piece));
    }
    let devices = hub.devices();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].0, 3);
    assert_eq!(*devices[0].1, s4_attach());
    assert_eq!(hub.midi_product().as_deref(), Some("Kontrol S4 MK2"));
}

#[test]
fn a_claimed_device_reads_its_reports_and_lets_go_on_detach() {
    let (hub, _) = hub_with_box();
    attach_s4(&hub, 1);
    assert!(hub.claim(0x17CC, 0x9999).is_none(), "another product");
    let device = hub.claim(0x17CC, 0x1310).expect("the S4");
    assert!(hub.claim(0x17CC, 0x1310).is_none(), "one driver at a time");
    let mut buf = [0u8; 128];
    assert_eq!(device.read_timeout(&mut buf, 1), Ok(0));
    hub.receive(&input(1, vec![0x01, 0x00, 0x01]));
    assert_eq!(device.read_timeout(&mut buf, 100), Ok(3));
    assert_eq!(buf[..3], [0x01, 0x00, 0x01]);
    hub.receive(&up_frames(1, &Up::Detach));
    assert!(device.read_timeout(&mut buf, 100).is_err());
    assert_eq!(hub.devices(), Vec::new());
}

#[test]
fn dropping_a_device_lets_another_driver_claim_it() {
    let (hub, _) = hub_with_box();
    attach_s4(&hub, 1);
    drop(hub.claim(0x17CC, 0x1310).expect("first"));
    assert!(hub.claim(0x17CC, 0x1310).is_some(), "free again");
}

#[test]
fn a_new_hello_forgets_the_devices() {
    let (hub, _) = hub_with_box();
    attach_s4(&hub, 1);
    let device = hub.claim(0x17CC, 0x1310).expect("the S4");
    hub.receive(&up_frames(0, &hello()));
    assert_eq!(hub.devices(), Vec::new());
    assert!(device.read_timeout(&mut [0u8; 8], 10).is_err());
}

#[test]
fn output_and_feature_reports_go_down_to_the_device() {
    let (hub, fake) = hub_with_box();
    attach_s4(&hub, 2);
    let device = hub.claim(0x17CC, 0x1310).expect("the S4");
    let lights: Vec<u8> = [0x80].into_iter().chain([0x7F; 52]).collect();
    assert_eq!(device.write(&lights), Ok(53));
    device
        .send_feature_report(&[0xF0, 0x7F, 0x7F])
        .expect("feature report");
    let mut report = [0u8; 33];
    report[0] = 0xD0;
    assert_eq!(device.get_feature_report(&mut report), Ok(33));
    assert_eq!(report[0], 0xD0);
    let downs = fake.lock().unwrap().downs.clone();
    assert_eq!(
        downs[0],
        (
            2,
            Down::Output {
                interface: 2,
                endpoint: 0x04,
                data: lights
            }
        )
    );
    let Down::Control {
        setup: sent, data, ..
    } = &downs[1].1
    else {
        panic!("{downs:?}");
    };
    assert_eq!(*sent, setup(0x21, 0x09, 0x03F0, 2, 3));
    assert_eq!(*data, vec![0xF0, 0x7F, 0x7F]);
    let Down::Control { setup: asked, .. } = &downs[2].1 else {
        panic!("{downs:?}");
    };
    assert_eq!(*asked, setup(0xA1, 0x01, 0x03D0, 2, 33));
}

#[test]
fn a_control_request_without_an_answer_fails() {
    let hub = Hub::new();
    hub.set_sink(Some(Box::new(|_: &[u8]| {})));
    attach_s4(&hub, 1);
    let device = hub.claim(0x17CC, 0x1310).expect("the S4");
    assert!(device.get_input_report(&mut [0x01; 4]).is_err());
    hub.set_sink(None);
    assert!(device.write(&[0x80, 1]).is_err(), "no port open");
}

#[test]
fn messages_too_large_for_the_box_are_refused() {
    let (hub, fake) = hub_with_box();
    attach_s4(&hub, 1);
    let big = Down::Output {
        interface: 2,
        endpoint: 0x04,
        data: vec![0; 1100],
    };
    assert!(!hub.send(1, &big));
    let fits = Down::Output {
        interface: 2,
        endpoint: 0x04,
        data: vec![0; 600],
    };
    assert!(hub.send(1, &fits));
    assert_eq!(
        fake.lock().unwrap().downs.len(),
        1,
        "joined from three frames"
    );
}

/// A device without HID, with a bulk IN and OUT endpoint on interface 0.
fn bulk_attach() -> Attach {
    Attach {
        vendor_id: 0x17CC,
        product_id: 0xBAFF,
        configuration: vec![
            9, 2, 32, 0, 1, 1, 0, 0x80, 50, //
            9, 4, 0, 0, 2, 0xFF, 0, 0, 0, //
            7, 5, 0x84, 2, 64, 0, 0, //
            7, 5, 0x08, 2, 64, 0, 0,
        ],
        ..Attach::default()
    }
}

#[test]
fn a_device_without_hid_is_claimed_for_its_bulk_endpoints() {
    let (hub, fake) = hub_with_box();
    hub.receive(&up_frames(0, &hello()));
    hub.receive(&up_frames(3, &Up::Attach(Box::new(bulk_attach()))));
    assert!(
        hub.claim(0x17CC, 0xBAFF).is_none(),
        "no HID: not for a HID driver"
    );
    let device = hub.claim_device(0x17CC, 0xBAFF).expect("for a bulk driver");
    assert!(device.write(&[1]).is_err(), "no HID interface to write to");
    device.start_reading(0x84).expect("opened");
    device.write_bulk(0x08, &[1, 2, 3]).expect("sent");
    assert!(device.write_bulk(0x09, &[1]).is_err(), "no such endpoint");
    let downs = fake.lock().unwrap().downs.clone();
    assert_eq!(
        downs,
        vec![
            (
                3,
                Down::Open {
                    interface: 0,
                    endpoint: 0x84,
                    close: false
                }
            ),
            (
                3,
                Down::Output {
                    interface: 0,
                    endpoint: 0x08,
                    data: vec![1, 2, 3]
                }
            ),
        ]
    );
    let other = Up::Input {
        time_us: 1,
        interface: 0,
        endpoint: 0x85,
        data: vec![9],
    };
    let wanted = Up::Input {
        time_us: 2,
        interface: 0,
        endpoint: 0x84,
        data: vec![7, 8],
    };
    hub.receive(&up_frames(3, &other));
    hub.receive(&up_frames(3, &wanted));
    let mut buf = [0u8; 8];
    let wait = Duration::from_millis(50);
    assert_eq!(device.read_bulk(0x84, &mut buf, wait), Ok(2));
    assert_eq!(&buf[..2], &[7, 8]);
    assert_eq!(
        device.read_bulk(0x84, &mut buf, wait),
        Ok(0),
        "nothing more"
    );
}

#[test]
fn a_device_is_driven_through_the_box_while_a_driver_has_it() {
    let (hub, _) = hub_with_box();
    attach_s4(&hub, 3);
    assert!(!hub.drives(0x17CC, 0x1310), "there, but no driver has it");
    let device = hub.claim(0x17CC, 0x1310).expect("the S4");
    assert!(hub.drives(0x17CC, 0x1310));
    assert!(!hub.drives(0x17CC, 0x1311), "another model");
    drop(device);
    assert!(!hub.drives(0x17CC, 0x1310), "let go of");
}

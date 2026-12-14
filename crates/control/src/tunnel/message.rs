//! The tunnel's messages and their payloads (tunnel protocol v1). Payloads
//! only grow at their end: fields past the known ones are ignored, missing
//! trailing fields read as 0.

pub mod kind {
    pub const HELLO: u8 = 0x01;
    pub const ATTACH: u8 = 0x02;
    pub const DETACH: u8 = 0x03;
    pub const INPUT: u8 = 0x04;
    pub const CONTROL_RESULT: u8 = 0x05;
    pub const NOTICE: u8 = 0x06;
    pub const HELLO_REQUEST: u8 = 0x41;
    pub const OUTPUT: u8 = 0x42;
    pub const CONTROL: u8 = 0x43;
    pub const OPEN: u8 = 0x44;
}

mod tag {
    pub const IDENTITY: u8 = 0x01;
    pub const DEVICE: u8 = 0x02;
    pub const CONFIG: u8 = 0x03;
    pub const MANUFACTURER: u8 = 0x04;
    pub const PRODUCT: u8 = 0x05;
    pub const SERIAL: u8 = 0x06;
    pub const HID_REPORT: u8 = 0x07;
    pub const STREAMS: u8 = 0x08;
}

/// How a control request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Done,
    Stalled,
    Failed,
    NoDevice,
    Busy,
    TooLarge,
    Refused,
    Unknown(u8),
}

impl Status {
    #[must_use]
    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => Self::Done,
            1 => Self::Stalled,
            2 => Self::Failed,
            3 => Self::NoDevice,
            4 => Self::Busy,
            5 => Self::TooLarge,
            6 => Self::Refused,
            other => Self::Unknown(other),
        }
    }

    #[must_use]
    pub fn byte(self) -> u8 {
        match self {
            Self::Done => 0,
            Self::Stalled => 1,
            Self::Failed => 2,
            Self::NoDevice => 3,
            Self::Busy => 4,
            Self::TooLarge => 5,
            Self::Refused => 6,
            Self::Unknown(b) => b,
        }
    }
}

/// What the box says about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hello {
    pub protocol: u8,
    pub version: [u8; 3],
    pub board: u8,
    pub host_speed: u8,
    pub link_speed: u8,
    /// Payload bytes per down frame the box accepts.
    pub frame_max: u16,
    /// Payload bytes of a whole down message the box accepts.
    pub message_max: u16,
    pub devices: u8,
}

/// A device behind the box, as its descriptors describe it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Attach {
    pub vendor_id: u16,
    pub product_id: u16,
    pub bcd_device: u16,
    pub speed: u8,
    pub hub: u8,
    pub port: u8,
    pub device_descriptor: Vec<u8>,
    pub configuration: Vec<u8>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    /// Report descriptors by HID interface number.
    pub hid_reports: Vec<(u8, Vec<u8>)>,
    /// The (interface, endpoint) pairs the box streams.
    pub streams: Vec<(u8, u8)>,
}

/// A message from the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Up {
    Hello(Hello),
    Attach(Box<Attach>),
    Detach,
    Input {
        time_us: u32,
        interface: u8,
        endpoint: u8,
        data: Vec<u8>,
    },
    ControlResult {
        tag: u8,
        status: Status,
        data: Vec<u8>,
    },
    Notice {
        code: u8,
        fields: Vec<u8>,
    },
}

/// A message to the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Down {
    HelloRequest,
    Output {
        interface: u8,
        endpoint: u8,
        data: Vec<u8>,
    },
    Control {
        tag: u8,
        setup: [u8; 8],
        data: Vec<u8>,
    },
    Open {
        interface: u8,
        endpoint: u8,
        close: bool,
    },
}

fn at(p: &[u8], i: usize) -> u8 {
    p.get(i).copied().unwrap_or(0)
}

fn le16(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([at(p, i), at(p, i + 1)])
}

fn le32(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([at(p, i), at(p, i + 1), at(p, i + 2), at(p, i + 3)])
}

fn rest(p: &[u8], from: usize) -> Vec<u8> {
    p.get(from..).unwrap_or_default().to_vec()
}

/// The ATTACH records, an unknown tag skipped; a record running past the end
/// ends the list.
fn records(p: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let tag = *p.get(at)?;
        let len = usize::from(le16(p, at + 1));
        let body = p.get(at + 3..at + 3 + len)?;
        at += 3 + len;
        Some((tag, body))
    })
}

fn attach(p: &[u8]) -> Attach {
    let mut a = Attach::default();
    let text = |b: &[u8]| Some(String::from_utf8_lossy(b).into_owned());
    for (t, body) in records(p) {
        match t {
            tag::IDENTITY => {
                a.vendor_id = le16(body, 0);
                a.product_id = le16(body, 2);
                a.bcd_device = le16(body, 4);
                a.speed = at(body, 6);
                a.hub = at(body, 7);
                a.port = at(body, 8);
            }
            tag::DEVICE => a.device_descriptor = body.to_vec(),
            tag::CONFIG => a.configuration = body.to_vec(),
            tag::MANUFACTURER => a.manufacturer = text(body),
            tag::PRODUCT => a.product = text(body),
            tag::SERIAL => a.serial = text(body),
            tag::HID_REPORT => {
                if let Some((&itf, desc)) = body.split_first() {
                    a.hid_reports.push((itf, desc.to_vec()));
                }
            }
            tag::STREAMS => {
                a.streams = body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[i, e]| (i, e))
                    .collect();
            }
            _ => {}
        }
    }
    a
}

impl Up {
    /// The message a whole payload of `kind` makes; `None` for an unknown kind.
    #[must_use]
    pub fn decode(kind: u8, p: &[u8]) -> Option<Self> {
        Some(match kind {
            kind::HELLO => Self::Hello(Hello {
                protocol: at(p, 0),
                version: [at(p, 1), at(p, 2), at(p, 3)],
                board: at(p, 4),
                host_speed: at(p, 5),
                link_speed: at(p, 6),
                frame_max: le16(p, 7),
                message_max: le16(p, 9),
                devices: at(p, 11),
            }),
            kind::ATTACH => Self::Attach(Box::new(attach(p))),
            kind::DETACH => Self::Detach,
            kind::INPUT => Self::Input {
                time_us: le32(p, 0),
                interface: at(p, 4),
                endpoint: at(p, 5),
                data: rest(p, 6),
            },
            kind::CONTROL_RESULT => Self::ControlResult {
                tag: at(p, 0),
                status: Status::from_byte(at(p, 1)),
                data: rest(p, 2),
            },
            kind::NOTICE => Self::Notice {
                code: at(p, 0),
                fields: rest(p, 1),
            },
            _ => return None,
        })
    }

    /// The kind and payload of this message, as the box sends it (Fades
    /// only reads these; the tests play the box with it).
    #[must_use]
    pub fn encode(&self) -> (u8, Vec<u8>) {
        match self {
            Self::Hello(h) => {
                let mut p = vec![h.protocol, h.version[0], h.version[1], h.version[2]];
                p.extend_from_slice(&[h.board, h.host_speed, h.link_speed]);
                p.extend_from_slice(&h.frame_max.to_le_bytes());
                p.extend_from_slice(&h.message_max.to_le_bytes());
                p.push(h.devices);
                (kind::HELLO, p)
            }
            Self::Attach(a) => (kind::ATTACH, encode_attach(a)),
            Self::Detach => (kind::DETACH, Vec::new()),
            Self::Input {
                time_us,
                interface,
                endpoint,
                data,
            } => {
                let mut p = time_us.to_le_bytes().to_vec();
                p.extend_from_slice(&[*interface, *endpoint]);
                p.extend_from_slice(data);
                (kind::INPUT, p)
            }
            Self::ControlResult { tag, status, data } => {
                let mut p = vec![*tag, status.byte()];
                p.extend_from_slice(data);
                (kind::CONTROL_RESULT, p)
            }
            Self::Notice { code, fields } => {
                let mut p = vec![*code];
                p.extend_from_slice(fields);
                (kind::NOTICE, p)
            }
        }
    }
}

fn record(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&u16::try_from(body.len()).unwrap_or(u16::MAX).to_le_bytes());
    out.extend_from_slice(body);
}

fn encode_attach(a: &Attach) -> Vec<u8> {
    let mut out = Vec::new();
    let mut id = Vec::with_capacity(9);
    id.extend_from_slice(&a.vendor_id.to_le_bytes());
    id.extend_from_slice(&a.product_id.to_le_bytes());
    id.extend_from_slice(&a.bcd_device.to_le_bytes());
    id.extend_from_slice(&[a.speed, a.hub, a.port]);
    record(&mut out, tag::IDENTITY, &id);
    record(&mut out, tag::DEVICE, &a.device_descriptor);
    record(&mut out, tag::CONFIG, &a.configuration);
    for (t, s) in [
        (tag::MANUFACTURER, &a.manufacturer),
        (tag::PRODUCT, &a.product),
        (tag::SERIAL, &a.serial),
    ] {
        if let Some(s) = s {
            record(&mut out, t, s.as_bytes());
        }
    }
    for (itf, desc) in &a.hid_reports {
        record(&mut out, tag::HID_REPORT, &[&[*itf][..], desc].concat());
    }
    let streams: Vec<u8> = a.streams.iter().flat_map(|&(i, e)| [i, e]).collect();
    record(&mut out, tag::STREAMS, &streams);
    out
}

impl Down {
    /// The kind and payload of this message.
    #[must_use]
    pub fn encode(&self) -> (u8, Vec<u8>) {
        match self {
            Self::HelloRequest => (kind::HELLO_REQUEST, Vec::new()),
            Self::Output {
                interface,
                endpoint,
                data,
            } => (kind::OUTPUT, [&[*interface, *endpoint][..], data].concat()),
            Self::Control { tag, setup, data } => {
                (kind::CONTROL, [&[*tag][..], setup, data].concat())
            }
            Self::Open {
                interface,
                endpoint,
                close,
            } => (kind::OPEN, vec![*interface, *endpoint, u8::from(*close)]),
        }
    }

    /// The message a whole payload of `kind` makes, as the box reads it.
    #[must_use]
    pub fn decode(kind: u8, p: &[u8]) -> Option<Self> {
        Some(match kind {
            kind::HELLO_REQUEST => Self::HelloRequest,
            kind::OUTPUT => Self::Output {
                interface: at(p, 0),
                endpoint: at(p, 1),
                data: rest(p, 2),
            },
            kind::CONTROL => {
                let mut setup = [0u8; 8];
                for (i, b) in setup.iter_mut().enumerate() {
                    *b = at(p, 1 + i);
                }
                Self::Control {
                    tag: at(p, 0),
                    setup,
                    data: rest(p, 9),
                }
            }
            kind::OPEN => Self::Open {
                interface: at(p, 0),
                endpoint: at(p, 1),
                close: at(p, 2) & 1 != 0,
            },
            _ => return None,
        })
    }
}

/// The setup packet of a control request.
#[must_use]
pub fn setup(request_type: u8, request: u8, value: u16, index: u16, length: u16) -> [u8; 8] {
    let [v0, v1] = value.to_le_bytes();
    let [i0, i1] = index.to_le_bytes();
    let [l0, l1] = length.to_le_bytes();
    [request_type, request, v0, v1, i0, i1, l0, l1]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_attach() -> Attach {
        Attach {
            vendor_id: 0x17CC,
            product_id: 0x1310,
            bcd_device: 0x0100,
            speed: 1,
            hub: 0,
            port: 0,
            device_descriptor: vec![18, 1, 0, 2],
            configuration: vec![9, 2, 9, 0, 0, 1, 0, 0x80, 50],
            manufacturer: None,
            product: Some("Kontrol S4 MK2".into()),
            serial: Some("1234".into()),
            hid_reports: vec![(4, vec![0x05, 0x01, 0xC0])],
            streams: vec![(4, 0x84)],
        }
    }

    #[test]
    fn up_messages_round_trip() {
        let messages = [
            Up::Hello(Hello {
                protocol: 1,
                version: [0, 1, 0],
                board: 2,
                host_speed: 2,
                link_speed: 2,
                frame_max: 256,
                message_max: 1024,
                devices: 4,
            }),
            Up::Attach(Box::new(sample_attach())),
            Up::Detach,
            Up::Input {
                time_us: 0x1234_5678,
                interface: 4,
                endpoint: 0x84,
                data: vec![2, 0xFF],
            },
            Up::ControlResult {
                tag: 9,
                status: Status::Stalled,
                data: vec![],
            },
            Up::Notice {
                code: 1,
                fields: vec![5, 0, 0, 0],
            },
        ];
        for m in messages {
            let (k, p) = m.encode();
            assert_eq!(Up::decode(k, &p), Some(m));
        }
        assert_eq!(Up::decode(0x3F, &[]), None);
    }

    #[test]
    fn the_input_payload_is_laid_out_as_the_box_sends_it() {
        // The same bytes as the INPUT frame in vectors.txt.
        let p = [0x78, 0x56, 0x34, 0x12, 4, 0x84, 0x01, 0, 0];
        assert_eq!(
            Up::decode(kind::INPUT, &p),
            Some(Up::Input {
                time_us: 0x1234_5678,
                interface: 4,
                endpoint: 0x84,
                data: vec![1, 0, 0]
            })
        );
    }

    #[test]
    fn down_messages_round_trip() {
        let messages = [
            Down::HelloRequest,
            Down::Output {
                interface: 4,
                endpoint: 0x04,
                data: vec![0x80, 1, 2],
            },
            Down::Control {
                tag: 7,
                setup: setup(0xA1, 0x01, 0x03D0, 4, 33),
                data: vec![],
            },
            Down::Open {
                interface: 6,
                endpoint: 0x86,
                close: true,
            },
        ];
        for m in messages {
            let (k, p) = m.encode();
            assert_eq!(Down::decode(k, &p), Some(m));
        }
        // the CONTROL frame of vectors.txt
        let (k, p) = Down::Control {
            tag: 7,
            setup: setup(0xA1, 0x01, 0x03D0, 4, 33),
            data: vec![],
        }
        .encode();
        assert_eq!(
            (k, p),
            (0x43, vec![7, 0xA1, 0x01, 0xD0, 0x03, 4, 0, 0x21, 0])
        );
    }

    #[test]
    fn short_payloads_read_as_zero_and_unknown_records_are_skipped() {
        assert_eq!(
            Up::decode(kind::HELLO, &[1]),
            Some(Up::Hello(Hello {
                protocol: 1,
                ..Hello::default()
            }))
        );
        let mut p = vec![0x7E, 2, 0, 0xAA, 0xBB];
        p.extend(encode_attach(&sample_attach()));
        p.extend([tag::PRODUCT, 50, 0, b'x']); // runs past the end: ignored
        let Some(Up::Attach(a)) = Up::decode(kind::ATTACH, &p) else {
            panic!("attach");
        };
        assert_eq!(*a, sample_attach());
    }
}

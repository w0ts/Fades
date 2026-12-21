// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The socket protocol between dn2d and its clients, the part Fades uses.
//! Frame = `u32 LE length` + `u8 kind` + payload; the length counts kind +
//! payload. Integers are little-endian; a `str8` is a `u8` length and that
//! many bytes of UTF-8; a list is a `u8` count and its entries; "text" is
//! the rest of the payload, empty for none. Kinds this client does not use
//! are kept as `Other`.

use std::io::{self, Read, Write};

/// The protocol version this client speaks; dn2d refuses another.
pub const VERSION: u16 = 5;
/// The largest frame either side accepts (kind + payload).
pub const MAX_FRAME: usize = 64 * 1024;

const HELLO: u8 = 0x01;
const AUDIO: u8 = 0x04;
const WELCOME: u8 = 0x81;
const DEVICE: u8 = 0x82;
const AUDIO_STATE: u8 = 0x85;
const REFUSED: u8 = 0x87;
const BOXES: u8 = 0x89;

/// The box a client asks for: by USB product id (0: any) and serial
/// (empty: any). Neither: the only box, or the Digitone II.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Want {
    pub usb_pid: u16,
    pub serial: String,
}

/// A box on USB that dn2d can serve.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoxId {
    pub usb_pid: u16,
    /// Empty while the box is not on USB.
    pub serial: String,
    pub name: String,
}

/// The box a client is served: its channels, in the shared memory's order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoxInfo {
    pub id: BoxId,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    // client -> dn2d
    Hello {
        version: u16,
        want: Want,
        name: String,
    },
    Audio(bool),
    // dn2d -> client
    Welcome {
        version: u16,
        pid: u32,
        shm: String,
        served: BoxInfo,
        boxes: Vec<BoxId>,
        device: Option<String>,
    },
    Device(Option<String>),
    AudioState {
        streaming: bool,
        error: Option<String>,
    },
    Refused(String),
    /// The boxes on USB changed.
    Boxes(Vec<BoxId>),
    /// A kind this client does not read.
    Other(u8),
}

fn text(b: &[u8]) -> Result<String, String> {
    String::from_utf8(b.to_vec()).map_err(|_| "text is not UTF-8".to_string())
}

fn opt(b: &[u8]) -> Result<Option<String>, String> {
    text(b).map(|s| (!s.is_empty()).then_some(s))
}

fn flag(b: &[u8]) -> Result<bool, String> {
    match b {
        [0] => Ok(false),
        [1] => Ok(true),
        _ => Err("a flag is one byte 0 or 1".into()),
    }
}

/// Reads a payload field by field, front to back.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("short frame".into());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn str8(&mut self) -> Result<String, String> {
        let n = self.u8()? as usize;
        text(self.take(n)?)
    }

    fn names(&mut self) -> Result<Vec<String>, String> {
        (0..self.u8()?).map(|_| self.str8()).collect()
    }

    fn box_id(&mut self) -> Result<BoxId, String> {
        Ok(BoxId {
            usb_pid: self.u16()?,
            serial: self.str8()?,
            name: self.str8()?,
        })
    }

    fn boxes(&mut self) -> Result<Vec<BoxId>, String> {
        (0..self.u8()?).map(|_| self.box_id()).collect()
    }

    fn rest(self) -> &'a [u8] {
        self.0
    }
}

/// `s` as a `str8`: cut at a character boundary to 255 bytes at most.
fn put_str8(p: &mut Vec<u8>, s: &str) {
    let mut n = s.len().min(255);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    p.push(n as u8);
    p.extend_from_slice(&s.as_bytes()[..n]);
}

fn put_names(p: &mut Vec<u8>, names: &[String]) {
    let n = names.len().min(255);
    p.push(n as u8);
    names[..n].iter().for_each(|s| put_str8(p, s));
}

fn put_box_id(p: &mut Vec<u8>, b: &BoxId) {
    p.extend_from_slice(&b.usb_pid.to_le_bytes());
    put_str8(p, &b.serial);
    put_str8(p, &b.name);
}

fn put_boxes(p: &mut Vec<u8>, boxes: &[BoxId]) {
    let n = boxes.len().min(255);
    p.push(n as u8);
    boxes[..n].iter().for_each(|b| put_box_id(p, b));
}

impl Msg {
    /// The whole frame, length included. `Other` has no frame of its own.
    pub fn encode(&self) -> Vec<u8> {
        let mut p = Vec::new();
        let kind = match self {
            Self::Hello {
                version,
                want,
                name,
            } => {
                p.extend_from_slice(&version.to_le_bytes());
                p.extend_from_slice(&want.usb_pid.to_le_bytes());
                put_str8(&mut p, &want.serial);
                p.extend_from_slice(name.as_bytes());
                HELLO
            }
            Self::Audio(on) => {
                p.push(u8::from(*on));
                AUDIO
            }
            Self::Welcome {
                version,
                pid,
                shm,
                served,
                boxes,
                device,
            } => {
                p.extend_from_slice(&version.to_le_bytes());
                p.extend_from_slice(&pid.to_le_bytes());
                put_str8(&mut p, shm);
                put_box_id(&mut p, &served.id);
                put_names(&mut p, &served.inputs);
                put_names(&mut p, &served.outputs);
                put_boxes(&mut p, boxes);
                p.extend_from_slice(device.as_deref().unwrap_or("").as_bytes());
                WELCOME
            }
            Self::Device(d) => {
                p.extend_from_slice(d.as_deref().unwrap_or("").as_bytes());
                DEVICE
            }
            Self::AudioState { streaming, error } => {
                p.push(u8::from(*streaming));
                p.extend_from_slice(error.as_deref().unwrap_or("").as_bytes());
                AUDIO_STATE
            }
            Self::Refused(t) => {
                p.extend_from_slice(t.as_bytes());
                REFUSED
            }
            Self::Boxes(boxes) => {
                put_boxes(&mut p, boxes);
                BOXES
            }
            Self::Other(kind) => *kind,
        };
        let mut f = Vec::with_capacity(5 + p.len());
        f.extend_from_slice(&((1 + p.len()) as u32).to_le_bytes());
        f.push(kind);
        f.extend_from_slice(&p);
        f
    }

    /// One frame's kind + payload (the length already taken off).
    pub fn decode(frame: &[u8]) -> Result<Self, String> {
        let (&kind, p) = frame.split_first().ok_or("empty frame")?;
        let mut f = Fields(p);
        Ok(match kind {
            HELLO => Self::Hello {
                version: f.u16()?,
                want: Want {
                    usb_pid: f.u16()?,
                    serial: f.str8()?,
                },
                name: text(f.rest())?,
            },
            AUDIO => Self::Audio(flag(p)?),
            WELCOME => Self::Welcome {
                version: f.u16()?,
                pid: f.u32()?,
                shm: f.str8()?,
                served: BoxInfo {
                    id: f.box_id()?,
                    inputs: f.names()?,
                    outputs: f.names()?,
                },
                boxes: f.boxes()?,
                device: opt(f.rest())?,
            },
            DEVICE => Self::Device(opt(p)?),
            AUDIO_STATE => Self::AudioState {
                streaming: flag(f.take(1)?)?,
                error: opt(f.rest())?,
            },
            REFUSED => Self::Refused(text(p)?),
            BOXES => Self::Boxes(f.boxes()?),
            other => Self::Other(other),
        })
    }
}

pub fn write_msg(w: &mut impl Write, m: &Msg) -> io::Result<()> {
    w.write_all(&m.encode())?;
    w.flush()
}

/// The next message; `None` when the other side closed cleanly.
pub fn read_msg(r: &mut impl Read) -> io::Result<Option<Msg>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n == 0 || n > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame of {n} B"),
        ));
    }
    let mut frame = vec![0u8; n];
    r.read_exact(&mut frame)?;
    Msg::decode(&frame)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syntakt() -> BoxId {
        BoxId {
            usb_pid: 0x0b4a,
            serial: "S1".into(),
            name: "Syntakt".into(),
        }
    }

    #[test]
    fn every_message_crosses_the_socket_unchanged() {
        let all = [
            Msg::Hello {
                version: VERSION,
                want: Want::default(),
                name: "Fades".into(),
            },
            Msg::Audio(true),
            Msg::Welcome {
                version: VERSION,
                pid: 42,
                shm: "/dn2d.501".into(),
                served: BoxInfo {
                    id: syntakt(),
                    inputs: vec!["Main L".into(), "Main R".into()],
                    outputs: vec!["Main L in".into()],
                },
                boxes: vec![syntakt(), BoxId::default()],
                device: Some("Syntakt".into()),
            },
            Msg::Welcome {
                version: VERSION,
                pid: 1,
                shm: "/x".into(),
                served: BoxInfo::default(),
                boxes: Vec::new(),
                device: None,
            },
            Msg::Device(None),
            Msg::AudioState {
                streaming: false,
                error: Some("gone".into()),
            },
            Msg::Refused("old".into()),
            Msg::Boxes(vec![syntakt()]),
        ];
        let mut wire = Vec::new();
        for m in &all {
            write_msg(&mut wire, m).unwrap();
        }
        let mut r = wire.as_slice();
        for m in &all {
            assert_eq!(read_msg(&mut r).unwrap().as_ref(), Some(m));
        }
        assert_eq!(read_msg(&mut r).unwrap(), None);
    }

    #[test]
    fn a_hello_has_the_helper_s_bytes() {
        // The helper's own example: product id 0x0b4a, serial "S1", name "F".
        let hello = Msg::Hello {
            version: 5,
            want: Want {
                usb_pid: 0x0b4a,
                serial: "S1".into(),
            },
            name: "F".into(),
        };
        assert_eq!(
            hello.encode(),
            [
                0x09, 0, 0, 0, 0x01, 0x05, 0x00, 0x4a, 0x0b, 0x02, b'S', b'1', b'F'
            ]
        );
    }

    #[test]
    fn a_long_name_is_cut_at_a_character_boundary() {
        let long = "é".repeat(200);
        let m = Msg::Boxes(vec![BoxId {
            name: long,
            ..BoxId::default()
        }]);
        let Msg::Boxes(back) = Msg::decode(&m.encode()[4..]).unwrap() else {
            panic!("not BOXES");
        };
        assert_eq!(back[0].name.len(), 254, "127 whole characters");
    }

    #[test]
    fn a_kind_this_client_does_not_read_is_skipped_whole() {
        let mut wire = vec![3, 0, 0, 0, 0x88, 1, 2];
        wire.extend(Msg::Audio(false).encode());
        let mut r = wire.as_slice();
        assert_eq!(read_msg(&mut r).unwrap(), Some(Msg::Other(0x88)));
        assert_eq!(read_msg(&mut r).unwrap(), Some(Msg::Audio(false)));
    }

    #[test]
    fn an_oversized_frame_is_refused() {
        let wire = (MAX_FRAME as u32 + 1).to_le_bytes();
        assert!(read_msg(&mut wire.as_slice()).is_err());
    }
}

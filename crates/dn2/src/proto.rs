// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The socket protocol between dn2d and its clients, the part Fades uses.
//! Frame = `u32 LE length` + `u8 kind` + payload; the length counts kind +
//! payload. Kinds this client does not use are kept as `Other`.

use std::io::{self, Read, Write};

/// The protocol version this client speaks; dn2d refuses another.
pub const VERSION: u16 = 4;
/// The largest frame either side accepts (kind + payload).
pub const MAX_FRAME: usize = 64 * 1024;

const HELLO: u8 = 0x01;
const AUDIO: u8 = 0x04;
const WELCOME: u8 = 0x81;
const DEVICE: u8 = 0x82;
const AUDIO_STATE: u8 = 0x85;
const REFUSED: u8 = 0x87;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    // client -> dn2d
    Hello {
        version: u16,
        name: String,
    },
    Audio(bool),
    // dn2d -> client
    Welcome {
        version: u16,
        pid: u32,
        shm: String,
        device: Option<String>,
    },
    Device(Option<String>),
    AudioState {
        streaming: bool,
        error: Option<String>,
    },
    Refused(String),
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

fn u16_at(b: &[u8]) -> Result<u16, String> {
    b.get(..2)
        .map(|x| u16::from_le_bytes([x[0], x[1]]))
        .ok_or_else(|| "short frame".to_string())
}

fn u32_at(b: &[u8]) -> Result<u32, String> {
    b.get(..4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
        .ok_or_else(|| "short frame".to_string())
}

impl Msg {
    /// The whole frame, length included. `Other` has no frame of its own.
    pub fn encode(&self) -> Vec<u8> {
        let mut p = Vec::new();
        let kind = match self {
            Self::Hello { version, name } => {
                p.extend_from_slice(&version.to_le_bytes());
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
                device,
            } => {
                let n = shm.len().min(255);
                p.extend_from_slice(&version.to_le_bytes());
                p.extend_from_slice(&pid.to_le_bytes());
                p.push(n as u8);
                p.extend_from_slice(&shm.as_bytes()[..n]);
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
        Ok(match kind {
            HELLO => Self::Hello {
                version: u16_at(p)?,
                name: text(p.get(2..).unwrap_or_default())?,
            },
            AUDIO => Self::Audio(flag(p)?),
            WELCOME => {
                let version = u16_at(p)?;
                let pid = u32_at(p.get(2..).unwrap_or_default())?;
                let n = *p.get(6).ok_or("short frame")? as usize;
                let shm = p.get(7..7 + n).ok_or("short frame")?;
                Self::Welcome {
                    version,
                    pid,
                    shm: text(shm)?,
                    device: opt(&p[7 + n..])?,
                }
            }
            DEVICE => Self::Device(opt(p)?),
            AUDIO_STATE => Self::AudioState {
                streaming: flag(p.get(..1).ok_or("short frame")?)?,
                error: opt(&p[1..])?,
            },
            REFUSED => Self::Refused(text(p)?),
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

    #[test]
    fn every_message_crosses_the_socket_unchanged() {
        let all = [
            Msg::Hello {
                version: VERSION,
                name: "Fades".into(),
            },
            Msg::Audio(true),
            Msg::Welcome {
                version: VERSION,
                pid: 42,
                shm: "/dn2d.501".into(),
                device: Some("Digitone II".into()),
            },
            Msg::Welcome {
                version: VERSION,
                pid: 1,
                shm: "/x".into(),
                device: None,
            },
            Msg::Device(None),
            Msg::AudioState {
                streaming: false,
                error: Some("gone".into()),
            },
            Msg::Refused("old".into()),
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

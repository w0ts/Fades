//! The wire: the Hello, then messages with a header. All lengths are
//! big-endian. Every length is checked against a cap BEFORE anything is
//! allocated for it, and a compressed message may not expand past the cap.
//!
//! ```text
//! Hello:   magic u32 (0x2EA7D90B) | length u16 | Hello (protobuf)
//! Message: header length u16 | Header | body length u32 | body
//! ```
//!
//! A body is plain, or (header says LZ4) a `u32` uncompressed length followed
//! by one LZ4 block. Reading LZ4 is required; this side writes plain bodies.

use prost::Message as _;

use crate::proto::{self, MessageCompression, MessageType};
use crate::{Error, Result};

pub const HELLO_MAGIC: u32 = 0x2EA7_D90B;
/// The most a message body (or what an LZ4 body expands to) may hold. A
/// block is at most 16 MiB; this leaves room for the message around it.
pub const MAX_MESSAGE: usize = 20 * 1024 * 1024;
pub const MAX_HEADER: usize = 1024;
pub const MAX_HELLO: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    ClusterConfig(proto::ClusterConfig),
    Index(proto::Index),
    IndexUpdate(proto::IndexUpdate),
    Request(proto::Request),
    Response(proto::Response),
    DownloadProgress(proto::DownloadProgress),
    Ping,
    Close(proto::Close),
}

impl Message {
    fn kind(&self) -> MessageType {
        match self {
            Self::ClusterConfig(_) => MessageType::ClusterConfig,
            Self::Index(_) => MessageType::Index,
            Self::IndexUpdate(_) => MessageType::IndexUpdate,
            Self::Request(_) => MessageType::Request,
            Self::Response(_) => MessageType::Response,
            Self::DownloadProgress(_) => MessageType::DownloadProgress,
            Self::Ping => MessageType::Ping,
            Self::Close(_) => MessageType::Close,
        }
    }

    fn body(&self) -> Vec<u8> {
        match self {
            Self::ClusterConfig(m) => m.encode_to_vec(),
            Self::Index(m) => m.encode_to_vec(),
            Self::IndexUpdate(m) => m.encode_to_vec(),
            Self::Request(m) => m.encode_to_vec(),
            Self::Response(m) => m.encode_to_vec(),
            Self::DownloadProgress(m) => m.encode_to_vec(),
            Self::Ping => Vec::new(),
            Self::Close(m) => m.encode_to_vec(),
        }
    }

    fn decode(kind: MessageType, body: &[u8]) -> Result<Self> {
        Ok(match kind {
            MessageType::ClusterConfig => Self::ClusterConfig(proto::ClusterConfig::decode(body)?),
            MessageType::Index => Self::Index(proto::Index::decode(body)?),
            MessageType::IndexUpdate => Self::IndexUpdate(proto::IndexUpdate::decode(body)?),
            MessageType::Request => Self::Request(proto::Request::decode(body)?),
            MessageType::Response => Self::Response(proto::Response::decode(body)?),
            MessageType::DownloadProgress => {
                Self::DownloadProgress(proto::DownloadProgress::decode(body)?)
            }
            MessageType::Ping => {
                proto::Ping::decode(body)?;
                Self::Ping
            }
            MessageType::Close => Self::Close(proto::Close::decode(body)?),
        })
    }
}

fn too_big(what: &str, len: usize, cap: usize) -> Error {
    Error::Protocol(format!("{what} of {len} bytes is over the limit of {cap}"))
}

/// The bytes of a Hello, ready to send.
pub fn encode_hello(hello: &proto::Hello) -> Result<Vec<u8>> {
    let body = hello.encode_to_vec();
    if body.len() > MAX_HELLO {
        return Err(too_big("hello", body.len(), MAX_HELLO));
    }
    let mut out = Vec::with_capacity(6 + body.len());
    out.extend_from_slice(&HELLO_MAGIC.to_be_bytes());
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// The bytes of one message (plain body), ready to send.
pub fn encode_message(message: &Message) -> Result<Vec<u8>> {
    let body = message.body();
    if body.len() > MAX_MESSAGE {
        return Err(too_big("message", body.len(), MAX_MESSAGE));
    }
    let header = proto::Header {
        r#type: message.kind() as i32,
        compression: MessageCompression::None as i32,
    }
    .encode_to_vec();
    let mut out = Vec::with_capacity(6 + header.len() + body.len());
    out.extend_from_slice(&(header.len() as u16).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Like [`encode_message`] but with an LZ4 body.
pub fn encode_message_lz4(message: &Message) -> Result<Vec<u8>> {
    let body = message.body();
    let packed = lz4_flex::block::compress(&body);
    let mut payload = Vec::with_capacity(4 + packed.len());
    payload.extend_from_slice(&(body.len() as u32).to_be_bytes());
    payload.extend_from_slice(&packed);
    let header = proto::Header {
        r#type: message.kind() as i32,
        compression: MessageCompression::Lz4 as i32,
    }
    .encode_to_vec();
    let mut out = Vec::with_capacity(6 + header.len() + payload.len());
    out.extend_from_slice(&(header.len() as u16).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Plain, or LZ4 when `lz4` is set and the body is at least 128 bytes and
/// shrinks (the rule of the other program: small bodies are never packed).
pub fn encode_message_smart(message: &Message, lz4: bool) -> Result<Vec<u8>> {
    if lz4 {
        let body = message.body();
        if body.len() >= 128 && body.len() <= MAX_MESSAGE {
            let packed = lz4_flex::block::compress(&body);
            if packed.len() + 4 < body.len() {
                return encode_message_lz4(message);
            }
        }
    }
    encode_message(message)
}

fn unpack(compression: i32, body: &[u8]) -> Result<Vec<u8>> {
    match MessageCompression::try_from(compression) {
        Ok(MessageCompression::None) => Ok(body.to_vec()),
        Ok(MessageCompression::Lz4) => {
            let (len, packed) = body
                .split_first_chunk::<4>()
                .ok_or_else(|| Error::Protocol("a compressed message without its length".into()))?;
            let size = u32::from_be_bytes(*len) as usize;
            if size > MAX_MESSAGE {
                return Err(too_big("expanded message", size, MAX_MESSAGE));
            }
            let out = lz4_flex::block::decompress(packed, size)
                .map_err(|e| Error::Protocol(format!("unreadable compressed message: {e}")))?;
            if out.len() != size {
                return Err(Error::Protocol(
                    "a compressed message of the wrong size".into(),
                ));
            }
            Ok(out)
        }
        Err(_) => Err(Error::Protocol(format!(
            "unknown compression {compression}"
        ))),
    }
}

/// Collects bytes as they arrive and hands out whole frames. It never reads
/// from the socket itself, so a read that timed out half way loses nothing.
#[derive(Debug, Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Bytes held that no frame has used yet.
    pub fn pending(&self) -> usize {
        self.buf.len()
    }

    /// The peer's Hello, once all of it is here.
    pub fn next_hello(&mut self) -> Result<Option<proto::Hello>> {
        let Some(head) = self.buf.first_chunk::<6>() else {
            return Ok(None);
        };
        let magic = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        if magic != HELLO_MAGIC {
            return Err(Error::Protocol(
                "the other side did not start with the expected greeting: it is not speaking this protocol".into(),
            ));
        }
        let len = usize::from(u16::from_be_bytes([head[4], head[5]]));
        if len > MAX_HELLO {
            return Err(too_big("hello", len, MAX_HELLO));
        }
        if self.buf.len() < 6 + len {
            return Ok(None);
        }
        let hello = proto::Hello::decode(&self.buf[6..6 + len])?;
        self.buf.drain(..6 + len);
        Ok(Some(hello))
    }

    /// The next whole message, `None` while it is incomplete. Oversize
    /// lengths fail as soon as they are read, before the body arrives.
    pub fn next_message(&mut self) -> Result<Option<Message>> {
        let Some(first) = self.buf.first_chunk::<2>() else {
            return Ok(None);
        };
        let header_len = usize::from(u16::from_be_bytes(*first));
        if header_len > MAX_HEADER {
            return Err(Error::Protocol(format!(
                "a message header of {header_len} bytes"
            )));
        }
        let Some(body_len_at) = (2 + header_len).checked_add(4) else {
            return Ok(None);
        };
        if self.buf.len() < body_len_at {
            return Ok(None);
        }
        let header = proto::Header::decode(&self.buf[2..2 + header_len])?;
        let len_bytes = &self.buf[2 + header_len..body_len_at];
        let body_len =
            u32::from_be_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]) as usize;
        if body_len > MAX_MESSAGE {
            return Err(too_big("message", body_len, MAX_MESSAGE));
        }
        let kind = MessageType::try_from(header.r#type)
            .map_err(|_| Error::Protocol(format!("unknown message type {}", header.r#type)))?;
        let end = body_len_at + body_len;
        if self.buf.len() < end {
            return Ok(None);
        }
        let body = unpack(header.compression, &self.buf[body_len_at..end])?;
        let message = Message::decode(kind, &body)?;
        self.buf.drain(..end);
        Ok(Some(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_messages() -> Vec<Message> {
        vec![
            Message::ClusterConfig(proto::ClusterConfig {
                folders: vec![proto::Folder {
                    id: "f".into(),
                    ..Default::default()
                }],
                secondary: false,
            }),
            Message::Index(proto::Index {
                folder: "f".into(),
                files: vec![proto::FileInfo {
                    name: "a".into(),
                    size: 3,
                    ..Default::default()
                }],
                last_sequence: 1,
            }),
            Message::IndexUpdate(proto::IndexUpdate {
                folder: "f".into(),
                ..Default::default()
            }),
            Message::Request(proto::Request {
                id: 7,
                folder: "f".into(),
                name: "a".into(),
                size: 3,
                ..Default::default()
            }),
            Message::Response(proto::Response {
                id: 7,
                data: vec![1, 2, 3],
                code: 0,
            }),
            Message::DownloadProgress(proto::DownloadProgress { folder: "f".into() }),
            Message::Ping,
            Message::Close(proto::Close {
                reason: "bye".into(),
            }),
        ]
    }

    #[test]
    fn all_eight_messages_round_trip_plain_and_lz4() {
        for message in sample_messages() {
            for bytes in [
                encode_message(&message).unwrap(),
                encode_message_lz4(&message).unwrap(),
            ] {
                let mut reader = FrameReader::new();
                reader.push(&bytes);
                assert_eq!(reader.next_message().unwrap(), Some(message.clone()));
                assert_eq!(reader.pending(), 0);
            }
        }
    }

    #[test]
    fn frames_split_at_every_byte_still_read() {
        let message = sample_messages().remove(1);
        let bytes = encode_message(&message).unwrap();
        let mut reader = FrameReader::new();
        for (n, b) in bytes.iter().enumerate() {
            assert_eq!(reader.next_message().unwrap(), None, "early at {n}");
            reader.push(&[*b]);
        }
        assert_eq!(reader.next_message().unwrap(), Some(message));
    }

    #[test]
    fn two_frames_in_one_push_come_out_in_order() {
        let mut reader = FrameReader::new();
        let mut bytes = encode_message(&Message::Ping).unwrap();
        bytes.extend(encode_message(&Message::Close(proto::Close { reason: "x".into() })).unwrap());
        reader.push(&bytes);
        assert_eq!(reader.next_message().unwrap(), Some(Message::Ping));
        assert!(matches!(
            reader.next_message().unwrap(),
            Some(Message::Close(_))
        ));
        assert_eq!(reader.next_message().unwrap(), None);
    }

    #[test]
    fn hello_round_trips_and_ignores_unknown_fields() {
        let hello = proto::Hello {
            device_name: "d".into(),
            client_name: "c".into(),
            client_version: "v".into(),
            num_connections: 1,
            timestamp: 5,
            role: "someone".into(),
        };
        // An older greeting has no role: it reads as saying nothing.
        let old = proto::Hello {
            role: String::new(),
            ..hello.clone()
        };
        let mut reader = FrameReader::new();
        reader.push(&encode_hello(&old).unwrap());
        assert_eq!(
            reader.next_hello().unwrap().map(|h| h.role),
            Some(String::new())
        );
        let mut bytes = encode_hello(&hello).unwrap();
        assert_eq!(&bytes[..4], &[0x2E, 0xA7, 0xD9, 0x0B]);
        // An unknown field (number 99, varint 1) appended inside the Hello.
        let extra = [0x98, 0x06, 0x01];
        let body_len = u16::from_be_bytes([bytes[4], bytes[5]]) + extra.len() as u16;
        bytes[4..6].copy_from_slice(&body_len.to_be_bytes());
        bytes.extend_from_slice(&extra);
        let mut reader = FrameReader::new();
        reader.push(&bytes[..5]);
        assert_eq!(reader.next_hello().unwrap(), None);
        reader.push(&bytes[5..]);
        assert_eq!(reader.next_hello().unwrap(), Some(hello));
    }

    #[test]
    fn a_wrong_magic_is_refused() {
        let mut reader = FrameReader::new();
        reader.push(b"GET / HTTP/1.1\r\n");
        assert!(matches!(reader.next_hello(), Err(Error::Protocol(_))));
    }

    #[test]
    fn oversize_lengths_fail_before_the_body_arrives() {
        // A header, then a body length one over the cap, no body at all.
        let header = proto::Header {
            r#type: 4,
            compression: 0,
        }
        .encode_to_vec();
        let mut bytes = (header.len() as u16).to_be_bytes().to_vec();
        bytes.extend(&header);
        bytes.extend(((MAX_MESSAGE + 1) as u32).to_be_bytes());
        let mut reader = FrameReader::new();
        reader.push(&bytes);
        assert!(matches!(reader.next_message(), Err(Error::Protocol(m)) if m.contains("limit")));
        // Exactly the cap is waited for, not refused.
        let mut ok = bytes[..bytes.len() - 4].to_vec();
        ok.extend((MAX_MESSAGE as u32).to_be_bytes());
        let mut reader = FrameReader::new();
        reader.push(&ok);
        assert_eq!(reader.next_message().unwrap(), None);
        assert!(reader.pending() < 100);
    }

    #[test]
    fn bad_headers_are_refused() {
        // A header of length 0 is a plain cluster config (both fields are zero).
        let mut reader = FrameReader::new();
        reader.push(&[0, 0, 0, 0, 0, 0]);
        assert!(matches!(
            reader.next_message(),
            Ok(Some(Message::ClusterConfig(_)))
        ));
        let mut reader = FrameReader::new();
        reader.push(&[0xff, 0xff]);
        assert!(reader.next_message().is_err(), "header length over the cap");
        let header = proto::Header {
            r#type: 99,
            compression: 0,
        }
        .encode_to_vec();
        let mut bytes = (header.len() as u16).to_be_bytes().to_vec();
        bytes.extend(&header);
        bytes.extend(0u32.to_be_bytes());
        let mut reader = FrameReader::new();
        reader.push(&bytes);
        assert!(reader.next_message().is_err(), "unknown type");
        let header = proto::Header {
            r#type: 6,
            compression: 9,
        }
        .encode_to_vec();
        let mut bytes = (header.len() as u16).to_be_bytes().to_vec();
        bytes.extend(&header);
        bytes.extend(0u32.to_be_bytes());
        let mut reader = FrameReader::new();
        reader.push(&bytes);
        assert!(reader.next_message().is_err(), "unknown compression");
    }

    fn lz4_frame(declared: u32, packed: &[u8]) -> Vec<u8> {
        let header = proto::Header {
            r#type: 4,
            compression: 1,
        }
        .encode_to_vec();
        let mut payload = declared.to_be_bytes().to_vec();
        payload.extend_from_slice(packed);
        let mut bytes = (header.len() as u16).to_be_bytes().to_vec();
        bytes.extend(&header);
        bytes.extend((payload.len() as u32).to_be_bytes());
        bytes.extend(payload);
        bytes
    }

    #[test]
    fn a_decompression_bomb_is_refused() {
        // Claims to expand beyond the cap.
        let mut reader = FrameReader::new();
        reader.push(&lz4_frame((MAX_MESSAGE + 1) as u32, &[0x10, 0x00]));
        assert!(matches!(reader.next_message(), Err(Error::Protocol(_))));
        // A short body that claims more than it has.
        let real = lz4_flex::block::compress(&[0u8; 1000]);
        let mut reader = FrameReader::new();
        reader.push(&lz4_frame(5000, &real));
        assert!(reader.next_message().is_err());
        // Claims less than it holds.
        let mut reader = FrameReader::new();
        reader.push(&lz4_frame(10, &real));
        assert!(reader.next_message().is_err());
        // A compressed body too short to hold its length.
        let header = proto::Header {
            r#type: 4,
            compression: 1,
        }
        .encode_to_vec();
        let mut bytes = (header.len() as u16).to_be_bytes().to_vec();
        bytes.extend(&header);
        bytes.extend(2u32.to_be_bytes());
        bytes.extend([0, 0]);
        let mut reader = FrameReader::new();
        reader.push(&bytes);
        assert!(reader.next_message().is_err());
    }

    #[test]
    fn a_literal_only_block_made_by_hand_reads() {
        // Close { reason: "hi" } is 0A 02 68 69. An LZ4 block that is only
        // literals: token 0x40 (4 literals, no match), then the 4 bytes.
        let mut reader = FrameReader::new();
        let header = proto::Header {
            r#type: 7,
            compression: 1,
        }
        .encode_to_vec();
        let payload = [0, 0, 0, 4, 0x40, 0x0A, 0x02, 0x68, 0x69];
        let mut bytes = (header.len() as u16).to_be_bytes().to_vec();
        bytes.extend(&header);
        bytes.extend((payload.len() as u32).to_be_bytes());
        bytes.extend(payload);
        reader.push(&bytes);
        assert_eq!(
            reader.next_message().unwrap(),
            Some(Message::Close(proto::Close {
                reason: "hi".into()
            }))
        );
    }

    #[test]
    fn a_compressed_response_reads() {
        // Response { id: 1, data: 40 x 0x41 }: body bytes 08 01 12 28 <40 x 41>.
        let mut body = vec![0x08, 0x01, 0x12, 0x28];
        body.extend([0x41; 40]);
        let packed = lz4_flex::block::compress(&body);
        let mut reader = FrameReader::new();
        reader.push(&lz4_frame(body.len() as u32, &packed));
        match reader.next_message().unwrap() {
            Some(Message::Response(r)) => {
                assert_eq!(r.id, 1);
                assert_eq!(r.data, vec![0x41; 40]);
            }
            other => panic!("{other:?}"),
        }
    }

    /// Random bytes into the reader: never a panic, and what it holds never
    /// grows past the cap plus what was pushed.
    #[test]
    fn random_bytes_never_panic() {
        let mut seed = 0xdead_beef_cafe_f00d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..3000 {
            let mut reader = FrameReader::new();
            let len = (next() % 200) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            if round % 3 == 0 && bytes.len() > 8 {
                // Plausible start: a small header length and a valid type.
                bytes[0] = 0;
                bytes[1] = 2;
                bytes[2] = 0x08;
                bytes[3] = (next() % 9) as u8;
            }
            reader.push(&bytes);
            for _ in 0..4 {
                match reader.next_message() {
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            let mut reader = FrameReader::new();
            reader.push(&bytes);
            let _ = reader.next_hello();
        }
    }
}

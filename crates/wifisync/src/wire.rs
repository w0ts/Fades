//! The wire: length-prefixed frames on one TCP (TLS) connection.
//!
//! A frame is `u32` big-endian length (of the kind byte plus the payload),
//! one kind byte, then the payload. The length is checked against
//! [`MAX_PAYLOAD`] before anything is allocated.
//!
//! | kind | payload |
//! |---|---|
//! | 0 | a JSON [`Message`] |
//! | 1 | a JSON [`Message`], gzip |
//! | 2 | a raw blob |
//! | 3 | a blob, gzip |
//!
//! A reader skips nothing silently: an unknown kind is a protocol error.
//! Messages carry a `"t"` tag; a tag a reader does not know reads as
//! [`Message::Unknown`], and fields it does not know are ignored, so an
//! older version stays readable.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::stop::StopFlag;
use crate::{Error, Result};

/// The version this build speaks, and the oldest it still reads.
pub const PROTOCOL_VERSION: u32 = 3;
/// The first version that carries audio files (stage 2).
pub const AUDIO_VERSION: u32 = 2;
/// The first version that carries mappings, kits and preferences (stage 4).
pub const ITEMS_VERSION: u32 = 3;
pub const MIN_PROTOCOL_VERSION: u32 = 1;
/// The most a frame (or what a gzip frame expands to) may carry: 8 MiB.
pub const MAX_PAYLOAD: usize = 8 * 1024 * 1024;
/// A JSON message over this many bytes is sent gzipped.
const GZIP_OVER: usize = 1024;
/// The most rows a pull asks for in one batch.
pub const MAX_BATCH_ROWS: usize = 1000;
pub const DEFAULT_BATCH_ROWS: usize = 300;

const KIND_JSON: u8 = 0;
const KIND_JSON_GZIP: u8 = 1;
const KIND_BLOB: u8 = 2;
const KIND_BLOB_GZIP: u8 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Message {
    /// Both sides send one first. `v` is the version spoken, `min` the oldest
    /// understood.
    Hello {
        #[serde(default)]
        v: u32,
        #[serde(default)]
        min: u32,
        #[serde(default)]
        name: String,
    },
    /// The client's proof for an unpinned pairing (hex HMAC).
    Pair {
        #[serde(default)]
        proof: String,
        /// Earlier versions sent `"guest"` here for a pairing from an
        /// invitation; that role is retired and refused. Empty (and not sent)
        /// for a device of the owner.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        role: String,
    },
    PairOk,
    /// Ask for everything after `cursors` (a table with no cursor starts at 0).
    Pull {
        #[serde(default)]
        cursors: BTreeMap<String, i64>,
        #[serde(default)]
        batch: usize,
    },
    Batch {
        #[serde(default)]
        table: String,
        #[serde(default)]
        rows: Vec<Value>,
        #[serde(default)]
        next: i64,
    },
    Done,
    /// Stage 2: ask for the audio file of the track with this identity,
    /// from byte `offset` (a partial copy being resumed). Never a path.
    File {
        #[serde(default)]
        uid: String,
        #[serde(default)]
        offset: u64,
    },
    /// The answer to `file`: the whole file's size, the offset the blobs
    /// start at (0 when the asked one is past the end) and the file's
    /// extension (lower case letters and digits, may be empty). Raw blobs
    /// follow, then `file_end`.
    FileInfo {
        #[serde(default)]
        uid: String,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        offset: u64,
        #[serde(default)]
        ext: String,
    },
    /// The last frame of a file: the SHA-256 (hex) of the whole file.
    FileEnd {
        #[serde(default)]
        uid: String,
        #[serde(default)]
        sha256: String,
    },
    /// Stage 4: list the items of a category (`mappings`, `kits`, `prefs`).
    Items {
        #[serde(default)]
        cat: String,
    },
    /// The answer to `items`: name, size, SHA-256 and time of each item.
    ItemList {
        #[serde(default)]
        cat: String,
        #[serde(default)]
        items: Vec<crate::items::ItemInfo>,
    },
    /// Ask for one item by its name (never a path). Raw blobs follow the
    /// `item_data` answer, then `item_end`.
    Item {
        #[serde(default)]
        cat: String,
        #[serde(default)]
        name: String,
    },
    ItemData {
        #[serde(default)]
        cat: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        size: u64,
    },
    /// The last frame of an item: the SHA-256 (hex) of the whole item.
    ItemEnd {
        #[serde(default)]
        cat: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        sha256: String,
    },
    /// Send and accept: the sender offers something to a receiver that has
    /// Receive on. Only what a person reads and the one-time token travel;
    /// the sender's address is the connection's, never a field.
    Offer {
        #[serde(default)]
        token: String,
        /// `playlists` or `mapping`.
        #[serde(default)]
        kind: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        count: u64,
        #[serde(default)]
        bytes: u64,
        #[serde(default)]
        audio: bool,
        /// The port the sender serves the offer on.
        #[serde(default)]
        port: u16,
    },
    /// The offer was put in the receiver's queue (not yet accepted).
    OfferOk,
    /// The receiver's answer, sent to the sender: `accept` (the connection
    /// then reads the offer and only it), `decline`, `done` or `failed`
    /// (with a `reason`).
    Answer {
        #[serde(default)]
        token: String,
        #[serde(default)]
        answer: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reason: String,
    },
    AnswerOk,
    Error {
        #[serde(default)]
        code: String,
        #[serde(default)]
        message: String,
    },
    #[serde(other)]
    Unknown,
}

impl Message {
    pub fn hello(name: &str) -> Self {
        Self::Hello {
            v: PROTOCOL_VERSION,
            min: MIN_PROTOCOL_VERSION,
            name: name.to_string(),
        }
    }

    pub fn error(code: &str, message: &str) -> Self {
        Self::Error {
            code: code.to_string(),
            message: message.to_string(),
        }
    }
}

/// The version two peers speak, or `None` when their ranges do not meet.
pub fn negotiate(our_max: u32, our_min: u32, their_v: u32, their_min: u32) -> Option<u32> {
    let theirs = their_v.max(1);
    let agreed = our_max.min(theirs);
    (agreed >= our_min && agreed >= their_min.max(1)).then_some(agreed)
}

/// What arrives in one frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Message(Message),
    Blob(Vec<u8>),
}

/// How a blocked read behaves: it checks the stop flag as the socket's short
/// read timeout fires, and gives up after `idle` without a byte.
#[derive(Debug, Clone)]
pub struct Ctl {
    pub stop: StopFlag,
    pub idle: Duration,
    /// Asked every time a read waits: `true` ends the connection (an offer
    /// that was cancelled or ended while its receiver was connected).
    pub revoked: Option<Revoked>,
}

/// A question that ends a connection when it answers `true`.
#[derive(Clone)]
pub struct Revoked(std::sync::Arc<dyn Fn() -> bool + Send + Sync>);

impl Revoked {
    pub fn new(f: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(f))
    }

    fn ended(&self) -> bool {
        (self.0)()
    }
}

impl std::fmt::Debug for Revoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Revoked(..)")
    }
}

impl Ctl {
    pub fn new(stop: StopFlag, idle: Duration) -> Self {
        Self {
            stop,
            idle,
            revoked: None,
        }
    }

    #[must_use]
    pub fn with_revoked(mut self, revoked: Revoked) -> Self {
        self.revoked = Some(revoked);
        self
    }

    /// Whether the connection is to end at once.
    pub fn ended(&self) -> bool {
        self.stop.is_stopped() || self.revoked.as_ref().is_some_and(Revoked::ended)
    }
}

fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

/// Expands gzip, refusing anything over [`MAX_PAYLOAD`] (a gzip bomb).
fn gunzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(data)
        .take(MAX_PAYLOAD as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::Protocol(format!("bad gzip: {e}")))?;
    if out.len() > MAX_PAYLOAD {
        return Err(Error::FrameTooLarge(out.len()));
    }
    Ok(out)
}

pub fn write_frame(w: &mut impl Write, kind: u8, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_PAYLOAD {
        return Err(Error::FrameTooLarge(payload.len()));
    }
    let len = u32::try_from(payload.len() + 1).map_err(|_| Error::FrameTooLarge(payload.len()))?;
    let mut frame = Vec::with_capacity(payload.len() + 5);
    frame.extend_from_slice(&len.to_be_bytes());
    frame.push(kind);
    frame.extend_from_slice(payload);
    w.write_all(&frame)?;
    w.flush()?;
    Ok(())
}

pub fn write_message(w: &mut impl Write, message: &Message) -> Result<()> {
    let json = serde_json::to_vec(message).map_err(|e| Error::Protocol(e.to_string()))?;
    if json.len() > MAX_PAYLOAD {
        return Err(Error::FrameTooLarge(json.len()));
    }
    if json.len() > GZIP_OVER {
        write_frame(w, KIND_JSON_GZIP, &gzip(&json)?)
    } else {
        write_frame(w, KIND_JSON, &json)
    }
}

/// A blob (a file chunk): gzipped when `compress`.
pub fn write_blob(w: &mut impl Write, data: &[u8], compress: bool) -> Result<()> {
    if compress {
        write_frame(w, KIND_BLOB_GZIP, &gzip(data)?)
    } else {
        write_frame(w, KIND_BLOB, data)
    }
}

fn read_full(r: &mut impl Read, buf: &mut [u8], ctl: &Ctl, at_start: bool) -> Result<()> {
    let mut got = 0;
    let mut last = Instant::now();
    while got < buf.len() {
        if ctl.ended() {
            return Err(Error::Stopped);
        }
        match r.read(&mut buf[got..]) {
            Ok(0) => {
                return Err(if at_start && got == 0 {
                    Error::Closed
                } else {
                    Error::Io(std::io::ErrorKind::UnexpectedEof.into())
                });
            }
            Ok(n) => {
                got += n;
                last = Instant::now();
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                if last.elapsed() > ctl.idle {
                    return Err(Error::Timeout);
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// One frame: its kind and payload. A length over the cap is refused before
/// the payload is read or allocated.
pub fn read_frame(r: &mut impl Read, ctl: &Ctl) -> Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 4];
    read_full(r, &mut head, ctl, true)?;
    let len = u32::from_be_bytes(head) as usize;
    if len == 0 {
        return Err(Error::Protocol("empty frame".into()));
    }
    if len - 1 > MAX_PAYLOAD {
        return Err(Error::FrameTooLarge(len - 1));
    }
    let mut body = vec![0u8; len];
    read_full(r, &mut body, ctl, false)?;
    let kind = body.remove(0);
    Ok((kind, body))
}

pub fn read_incoming(r: &mut impl Read, ctl: &Ctl) -> Result<Incoming> {
    let (kind, payload) = read_frame(r, ctl)?;
    let parse = |json: &[u8]| {
        serde_json::from_slice::<Message>(json)
            .map(Incoming::Message)
            .map_err(|e| Error::Protocol(format!("unreadable message: {e}")))
    };
    match kind {
        KIND_JSON => parse(&payload),
        KIND_JSON_GZIP => parse(&gunzip(&payload)?),
        KIND_BLOB => Ok(Incoming::Blob(payload)),
        KIND_BLOB_GZIP => Ok(Incoming::Blob(gunzip(&payload)?)),
        other => Err(Error::Protocol(format!("unknown frame kind {other}"))),
    }
}

/// The next message; a blob where a message belongs is a protocol error.
pub fn read_message(r: &mut impl Read, ctl: &Ctl) -> Result<Message> {
    match read_incoming(r, ctl)? {
        Incoming::Message(m) => Ok(m),
        Incoming::Blob(_) => Err(Error::Protocol(
            "a blob where a message was expected".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn ctl() -> Ctl {
        Ctl::new(StopFlag::new(), Duration::from_millis(50))
    }

    fn round(m: &Message) -> Message {
        let mut buf = Vec::new();
        write_message(&mut buf, m).unwrap();
        read_message(&mut Cursor::new(buf), &ctl()).unwrap()
    }

    #[test]
    fn messages_round_trip_and_big_ones_are_gzipped() {
        let hello = Message::hello("Studio Mac");
        assert_eq!(round(&hello), hello);
        let rows: Vec<Value> = (0..500)
            .map(|i| serde_json::json!({"uid": format!("{i:032x}"), "title": "Synthetic"}))
            .collect();
        let batch = Message::Batch {
            table: "tracks".into(),
            rows,
            next: 500,
        };
        let mut buf = Vec::new();
        write_message(&mut buf, &batch).unwrap();
        assert_eq!(buf[4], KIND_JSON_GZIP);
        assert!(buf.len() < 20_000, "gzip should shrink {} bytes", buf.len());
        assert_eq!(read_message(&mut Cursor::new(buf), &ctl()).unwrap(), batch);
    }

    #[test]
    fn blobs_round_trip_raw_and_gzipped() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 7) as u8).collect();
        for compress in [false, true] {
            let mut buf = Vec::new();
            write_blob(&mut buf, &data, compress).unwrap();
            let got = read_incoming(&mut Cursor::new(buf), &ctl()).unwrap();
            assert_eq!(got, Incoming::Blob(data.clone()));
        }
    }

    #[test]
    fn an_oversize_frame_is_refused_before_it_is_read() {
        let mut head = u32::try_from(MAX_PAYLOAD + 2)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        head.push(KIND_BLOB);
        let err = read_frame(&mut Cursor::new(head), &ctl()).unwrap_err();
        assert!(matches!(err, Error::FrameTooLarge(n) if n == MAX_PAYLOAD + 1));
        let mut sink = Vec::new();
        let too_big = vec![0u8; MAX_PAYLOAD + 1];
        assert!(matches!(
            write_frame(&mut sink, KIND_BLOB, &too_big),
            Err(Error::FrameTooLarge(_))
        ));
        assert_eq!(sink, Vec::<u8>::new());
    }

    #[test]
    fn a_frame_at_the_limit_passes() {
        let data = vec![1u8; MAX_PAYLOAD];
        let mut buf = Vec::new();
        write_frame(&mut buf, KIND_BLOB, &data).unwrap();
        let (kind, payload) = read_frame(&mut Cursor::new(buf), &ctl()).unwrap();
        assert_eq!((kind, payload.len()), (KIND_BLOB, MAX_PAYLOAD));
    }

    #[test]
    fn a_gzip_bomb_is_refused() {
        let bomb = gzip(&vec![0u8; MAX_PAYLOAD + 10]).unwrap();
        assert!(bomb.len() < MAX_PAYLOAD);
        let mut buf = Vec::new();
        write_frame(&mut buf, KIND_BLOB_GZIP, &bomb).unwrap();
        assert!(matches!(
            read_incoming(&mut Cursor::new(buf), &ctl()),
            Err(Error::FrameTooLarge(_))
        ));
    }

    #[test]
    fn broken_frames_are_errors_not_panics() {
        let c = ctl();
        assert!(matches!(
            read_frame(&mut Cursor::new(vec![]), &c),
            Err(Error::Closed)
        ));
        assert!(matches!(
            read_frame(&mut Cursor::new(vec![0, 0, 0, 0]), &c),
            Err(Error::Protocol(_))
        ));
        // Cut in the middle of a frame.
        assert!(matches!(
            read_frame(&mut Cursor::new(vec![0, 0, 0, 9, 0, 1]), &c),
            Err(Error::Io(_))
        ));
        let mut unknown = Vec::new();
        write_frame(&mut unknown, 9, b"x").unwrap();
        assert!(matches!(
            read_incoming(&mut Cursor::new(unknown), &c),
            Err(Error::Protocol(_))
        ));
        let mut junk = Vec::new();
        write_frame(&mut junk, KIND_JSON, b"{not json").unwrap();
        assert!(matches!(
            read_message(&mut Cursor::new(junk), &c),
            Err(Error::Protocol(_))
        ));
        let mut blob = Vec::new();
        write_blob(&mut blob, b"x", false).unwrap();
        assert!(matches!(
            read_message(&mut Cursor::new(blob), &c),
            Err(Error::Protocol(_))
        ));
    }

    #[test]
    fn a_stalled_reader_times_out_and_a_stop_ends_it() {
        struct Stalled;
        impl Read for Stalled {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::WouldBlock.into())
            }
        }
        assert!(matches!(
            read_frame(&mut Stalled, &ctl()),
            Err(Error::Timeout)
        ));
        let stop = StopFlag::new();
        stop.stop();
        let c = Ctl::new(stop, Duration::from_secs(60));
        assert!(matches!(read_frame(&mut Stalled, &c), Err(Error::Stopped)));
    }

    #[test]
    fn older_and_newer_messages_stay_readable() {
        let c = ctl();
        let read = |json: &str| {
            let mut buf = Vec::new();
            write_frame(&mut buf, KIND_JSON, json.as_bytes()).unwrap();
            read_message(&mut Cursor::new(buf), &c).unwrap()
        };
        // A newer peer adds fields and message types.
        assert_eq!(
            read(r#"{"t":"hello","v":7,"min":1,"name":"x","caps":["audio"]}"#),
            Message::Hello {
                v: 7,
                min: 1,
                name: "x".into()
            }
        );
        assert_eq!(read(r#"{"t":"future_thing","a":1}"#), Message::Unknown);
        // An older peer leaves fields out.
        assert_eq!(
            read(r#"{"t":"hello"}"#),
            Message::Hello {
                v: 0,
                min: 0,
                name: String::new()
            }
        );
        assert_eq!(
            read(r#"{"t":"pull"}"#),
            Message::Pull {
                cursors: BTreeMap::new(),
                batch: 0
            }
        );
    }

    #[test]
    fn versions_negotiate_to_the_highest_both_speak() {
        assert_eq!(negotiate(1, 1, 1, 1), Some(1));
        assert_eq!(negotiate(1, 1, 5, 1), Some(1));
        assert_eq!(negotiate(1, 1, 0, 0), Some(1));
        assert_eq!(negotiate(3, 2, 1, 1), None);
        assert_eq!(negotiate(1, 1, 4, 3), None);
    }
}

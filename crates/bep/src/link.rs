//! One secured connection as a message pipe: greeting, send, receive with a
//! deadline, keepalive pings, the receive timeout, and the stop flag. All on
//! the calling thread: the socket reads with short timeouts and the callers
//! run their loops between reads.

use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use crate::config::{CancelToken, Tuning};
use crate::frame::{self, FrameReader, Message};
use crate::proto;
use crate::tls::Io;
use crate::{Error, Result};

pub(crate) struct Link {
    io: Box<dyn Io>,
    reader: FrameReader,
    cancel: CancelToken,
    tuning: Tuning,
    last_sent: Instant,
    last_received: Instant,
    scratch: Vec<u8>,
    compression: proto::Compression,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Link")
    }
}

/// After a goodbye, how long the other side may stay silent before the
/// connection is dropped without waiting for it to close.
const CLOSE_QUIET: Duration = Duration::from_millis(400);

fn is_timeout(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

impl Link {
    pub fn new(io: Box<dyn Io>, cancel: CancelToken, tuning: Tuning) -> Self {
        let now = Instant::now();
        Self {
            io,
            reader: FrameReader::new(),
            cancel,
            tuning,
            last_sent: now,
            last_received: now,
            scratch: vec![0u8; 64 * 1024],
            // Plain until the peer's cluster configuration says otherwise.
            compression: proto::Compression::Never,
        }
    }

    /// Swaps the stop flag this link looks at.
    pub fn set_cancel(&mut self, cancel: CancelToken) {
        self.cancel = cancel;
    }

    fn send_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        self.io.write_all(bytes)?;
        self.io.flush()?;
        self.last_sent = Instant::now();
        Ok(())
    }

    /// What the peer asked for in its cluster configuration: LZ4 for
    /// metadata (everything but Response), for everything, or never.
    pub fn set_compression(&mut self, compression: proto::Compression) {
        self.compression = compression;
    }

    pub fn send(&mut self, message: &Message) -> Result<()> {
        let lz4 = match self.compression {
            proto::Compression::Never => false,
            proto::Compression::Metadata => !matches!(message, Message::Response(_)),
            proto::Compression::Always => true,
        };
        let bytes = frame::encode_message_smart(message, lz4)?;
        self.send_bytes(&bytes)
    }

    /// Reads once. True when bytes arrived, false on a timeout.
    fn fill(&mut self) -> Result<bool> {
        match self.io.read(&mut self.scratch) {
            Ok(0) => Err(Error::Closed("the connection ended".into())),
            Ok(n) => {
                self.reader.push(&self.scratch[..n]);
                self.last_received = Instant::now();
                Ok(true)
            }
            Err(e) if is_timeout(e.kind()) => Ok(false),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                Err(Error::Closed("the connection ended".into()))
            }
            Err(e) => Err(Error::Io(e)),
        }
    }

    fn check_stop(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Sends our Hello and reads theirs. Both go first, whatever follows.
    pub fn hello(&mut self, ours: &proto::Hello) -> Result<proto::Hello> {
        self.send_bytes(&frame::encode_hello(ours)?)?;
        let deadline = Instant::now() + self.tuning.handshake_timeout;
        loop {
            if let Some(theirs) = self.reader.next_hello()? {
                return Ok(theirs);
            }
            self.check_stop()?;
            if Instant::now() >= deadline {
                return Err(Error::Timeout("the other side sent no greeting".into()));
            }
            self.fill()?;
        }
    }

    /// The next message, or `None` after `wait` with nothing complete.
    /// Sends the keepalive Ping when due; fails when the other side has been
    /// silent too long, or when the stop flag is set.
    pub fn recv(&mut self, wait: Duration) -> Result<Option<Message>> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(message) = self.reader.next_message()? {
                return Ok(Some(message));
            }
            self.check_stop()?;
            let now = Instant::now();
            if now.duration_since(self.last_received) >= self.tuning.receive_timeout {
                return Err(Error::Timeout("the other side went silent".into()));
            }
            if now.duration_since(self.last_sent) >= self.tuning.ping_interval {
                self.send(&Message::Ping)?;
            }
            if now >= deadline {
                return Ok(None);
            }
            self.fill()?;
        }
    }

    /// Says goodbye, then reads and drops what is still arriving until the
    /// other side closes, or stays quiet for a moment: closing a socket with
    /// unread data makes the system reset the connection, and the reset can
    /// erase the goodbye before the other side has read it. The other side
    /// reads the goodbye only after answering the requests sent before it,
    /// so the wait goes on while those answers come (at most the receive
    /// timeout in all).
    pub fn close(&mut self, reason: &str) {
        if self
            .send(&Message::Close(proto::Close {
                reason: reason.into(),
            }))
            .is_err()
        {
            return;
        }
        let begun = Instant::now();
        let mut quiet_since = begun;
        while quiet_since.elapsed() < CLOSE_QUIET && begun.elapsed() < self.tuning.receive_timeout {
            match self.fill() {
                Ok(true) => quiet_since = Instant::now(),
                Ok(false) => {}
                Err(_) => break,
            }
            self.reader = FrameReader::new();
        }
    }
}

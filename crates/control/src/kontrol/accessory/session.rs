//! An open session with a connected accessory. The system answers about
//! accessories on the main queue only and delivers a session's bytes on the
//! run loop its streams are scheduled on, so the session lives on the main
//! queue: `open` makes it there, and `read` asks there for the bytes that
//! have come in.

#![allow(
    unsafe_code,
    reason = "ExternalAccessory and Foundation's streams through objc2"
)]

use std::ptr::NonNull;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2_external_accessory::{EAAccessory, EAAccessoryManager, EASession};
use objc2_foundation::{
    NSDefaultRunLoopMode, NSInputStream, NSOutputStream, NSRunLoop, NSStreamStatus, NSString,
};

/// The accessory went away, or its stream ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Closed;

/// How long the main queue gets to answer before an attempt is dropped.
const ANSWER: Duration = Duration::from_secs(5);
/// The most bytes one `read` takes, so a flood cannot hold the main queue.
const MOST: usize = 64 * 1024;
/// The most bytes that may wait to go out; past that a write is dropped, as
/// the controller is not taking them.
const WAITING: usize = 16 * 1024;

/// The session's objects, touched on the main queue only.
struct Parts {
    // Kept so the system holds the session open while we read.
    _held: Retained<EASession>,
    accessory: Retained<EAAccessory>,
    input: Retained<NSInputStream>,
    // The controller sends only while both directions are open.
    output: Option<Retained<NSOutputStream>>,
    // What the stream had no room for yet.
    unsent: Mutex<Vec<u8>>,
}

// SAFETY: the parts are made, used and closed inside closures that run on the
// main queue; other threads only carry the handle around.
unsafe impl Send for Parts {}
// SAFETY: as above, no other thread reads through a shared reference.
unsafe impl Sync for Parts {}

pub(crate) struct Session {
    parts: Arc<Parts>,
}

/// Opens a session with the first connected accessory that announces
/// `protocol`, or `None` when there is none or the system refuses.
pub(crate) fn open(protocol: &str) -> Option<Session> {
    let (answer, wait) = mpsc::channel();
    let wanted = protocol.to_owned();
    DispatchQueue::main().exec_async(move || drop(answer.send(find(&wanted))));
    let parts = wait.recv_timeout(ANSWER).ok()??;
    Some(Session {
        parts: Arc::new(parts),
    })
}

/// Whether an accessory that announces `protocol` is connected. No session
/// is opened with it.
pub(crate) fn present(protocol: &str) -> bool {
    let (answer, wait) = mpsc::channel();
    let wanted = protocol.to_owned();
    DispatchQueue::main().exec_async(move || {
        drop(answer.send(autoreleasepool(|_| announced(&wanted).is_some())));
    });
    wait.recv_timeout(ANSWER).unwrap_or(false)
}

/// On the main queue: the first connected accessory that announces
/// `protocol`.
fn announced(protocol: &str) -> Option<Retained<EAAccessory>> {
    let accessories =
        unsafe { EAAccessoryManager::sharedAccessoryManager().connectedAccessories() };
    accessories.iter().find(|accessory| {
        unsafe { accessory.protocolStrings() }
            .iter()
            .any(|name| name.to_string() == protocol)
    })
}

/// On the main queue: the accessory and an open session with it.
fn find(protocol: &str) -> Option<Parts> {
    autoreleasepool(|_| {
        let accessory = announced(protocol)?;
        let session = unsafe {
            EASession::initWithAccessory_forProtocol(
                EASession::alloc(),
                &accessory,
                &NSString::from_str(protocol),
            )
        }?;
        let input = unsafe { session.inputStream() }?;
        let output = unsafe { session.outputStream() };
        let run_loop = NSRunLoop::currentRunLoop();
        unsafe {
            input.scheduleInRunLoop_forMode(&run_loop, NSDefaultRunLoopMode);
        }
        input.open();
        if let Some(output) = &output {
            unsafe {
                output.scheduleInRunLoop_forMode(&run_loop, NSDefaultRunLoopMode);
            }
            output.open();
        }
        Some(Parts {
            _held: session,
            accessory,
            input,
            output,
            unsent: Mutex::new(Vec::new()),
        })
    })
}

impl Parts {
    /// On the main queue: the bytes that have come in, none when there are
    /// none yet.
    fn take(&self) -> Result<Vec<u8>, Closed> {
        autoreleasepool(|_| {
            let status = self.input.streamStatus();
            let ended = [
                NSStreamStatus::AtEnd,
                NSStreamStatus::Closed,
                NSStreamStatus::Error,
            ];
            if !unsafe { self.accessory.isConnected() } || ended.contains(&status) {
                return Err(Closed);
            }
            self.flush();
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 4096];
            while bytes.len() < MOST && self.input.hasBytesAvailable() {
                let read = unsafe {
                    self.input
                        .read_maxLength(NonNull::from(&mut chunk).cast(), chunk.len())
                };
                let read = usize::try_from(read).map_err(|_| Closed)?;
                if read == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..read]);
            }
            Ok(bytes)
        })
    }

    /// On the main queue: hands the stream as much of what waits as it takes.
    fn flush(&self) {
        let (Some(output), Ok(mut unsent)) = (&self.output, self.unsent.lock()) else {
            return;
        };
        while !unsent.is_empty() && output.hasSpaceAvailable() {
            let first = NonNull::from(unsent.as_mut_slice()).cast();
            let wrote = unsafe { output.write_maxLength(first, unsent.len()) };
            let Ok(wrote @ 1..) = usize::try_from(wrote) else {
                return;
            };
            let wrote = wrote.min(unsent.len());
            unsent.drain(..wrote);
        }
    }

    /// On the main queue: lets go of the session.
    fn close(&self) {
        self.input.close();
        if let Some(output) = &self.output {
            output.close();
        }
    }
}

impl Session {
    /// The bytes that have come in; when there are none, waits `wait` first
    /// so the caller can simply ask again.
    pub(crate) fn read(&self, wait: Duration) -> Result<Vec<u8>, Closed> {
        let (answer, done) = mpsc::channel();
        let parts = Arc::clone(&self.parts);
        DispatchQueue::main().exec_async(move || drop(answer.send(parts.take())));
        // A main queue too busy to answer is not a lost accessory.
        let bytes = done.recv_timeout(ANSWER).unwrap_or(Ok(Vec::new()))?;
        if bytes.is_empty() {
            std::thread::sleep(wait);
        }
        Ok(bytes)
    }
}

impl Session {
    /// Sends `bytes` to the accessory, whole. What the stream has no room for
    /// waits and goes out with the next reads.
    pub(crate) fn write(&self, bytes: &[u8]) {
        let Ok(mut unsent) = self.parts.unsent.lock() else {
            return;
        };
        if unsent.len() + bytes.len() > WAITING {
            return;
        }
        unsent.extend_from_slice(bytes);
        drop(unsent);
        let parts = Arc::clone(&self.parts);
        DispatchQueue::main().exec_async(move || parts.flush());
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let parts = Arc::clone(&self.parts);
        DispatchQueue::main().exec_async(move || parts.close());
    }
}

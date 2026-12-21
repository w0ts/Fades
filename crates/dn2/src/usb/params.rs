// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A box's parameter channel: USB interface 3 (EP 0x02 bulk OUT, EP 0x82
//! interrupt IN), opened beside the audio stream (which holds interfaces 1
//! and 2 on its own handle of the device) only while a snapshot job runs.
//!
//! - A reader thread keeps `READS_PENDING` reads on EP 0x82 at all times:
//!   the box sends nothing until the host reads, and drops its messages when
//!   no read has been pending for 50 ms. Each completion is resubmitted
//!   BEFORE its data is looked at; transfers are cut into bodies by
//!   `split::Splitter`.
//! - Bodies go out bare on EP 0x02, one transfer each, never a multiple of
//!   the packet size (that would need a zero-length packet).
//! - Dropping it stops the reader and gives the interface back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::task::{Context, Poll};
use std::thread::{JoinHandle, Thread};
use std::time::Duration;

use nusb::transfer::{Bulk, In, Interrupt, Out, TransferError};
use nusb::{Endpoint, MaybeFuture};

use super::split::Splitter;
use super::wait::thread_waker;
use super::{BoxId, find_box};

pub const INTERFACE: u8 = 3;
const EP_OUT: u8 = 0x02;
const EP_IN: u8 = 0x82;
/// Reads kept pending on EP 0x82 (the box needs at least one at every
/// moment).
const READS_PENDING: usize = 3;
/// One IN transfer: the box's stream buffer is 1,024 B.
const READ_LEN: usize = 1024;
const SEND_TIMEOUT: Duration = Duration::from_millis(500);
/// The reader looks at its stop flag at least this often.
const READER_TICK: Duration = Duration::from_millis(20);

/// What the reader hands over.
#[derive(Debug)]
pub enum Inbound {
    Body(Vec<u8>),
    Failed(String),
}

/// Lengths that end a transfer by themselves (a short last packet).
pub fn write_len_ok(len: usize) -> bool {
    (1..=1023).contains(&len) && !len.is_multiple_of(512)
}

#[derive(Debug)]
pub struct ParamChannel {
    out: Endpoint<Bulk, Out>,
    bodies: Receiver<Inbound>,
    stop: Arc<AtomicBool>,
    reader: Option<(JoinHandle<()>, Thread)>,
    _device: nusb::Device,
}

fn reader_loop(mut q: Endpoint<Interrupt, In>, tx: &Sender<Inbound>, stop: &AtomicBool) {
    if !crate::sys::raise_thread_priority() {
        log::debug!("Overbridge parameters: the reader keeps its priority");
    }
    for _ in 0..READS_PENDING {
        let b = q.allocate(READ_LEN);
        q.submit(b);
    }
    let waker = thread_waker();
    let mut cx = Context::from_waker(&waker);
    let mut split = Splitter::default();
    while !stop.load(Relaxed) {
        let c = match q.poll_next_complete(&mut cx) {
            Poll::Ready(c) => c,
            Poll::Pending => {
                std::thread::park_timeout(READER_TICK);
                continue;
            }
        };
        if let Err(e) = c.status {
            if !stop.load(Relaxed) && tx.send(Inbound::Failed(e.to_string())).is_err() {
                log::debug!("Overbridge parameters: nobody reads");
            }
            break;
        }
        // keep the reads pending first, then look at the data
        let b = q.allocate(READ_LEN);
        q.submit(b);
        // nobody listening is no reason to stop reading: the box needs reads
        split.push(&c.buffer, &mut |m| {
            let _ = tx.send(Inbound::Body(m));
        });
    }
    q.cancel_all();
    let end = std::time::Instant::now() + Duration::from_millis(500);
    while q.pending() > 0 && std::time::Instant::now() < end {
        if q.poll_next_complete(&mut cx).is_pending() {
            std::thread::park_timeout(Duration::from_millis(10));
        }
    }
    if split.skipped > 0 {
        log::info!(
            "Overbridge parameters: {} stray bytes skipped",
            split.skipped
        );
    }
}

impl ParamChannel {
    /// Opens the box `id`'s parameter channel. Fails when another program
    /// (or the maker's driver) holds interface 3.
    pub fn open(id: &BoxId) -> Result<Self, String> {
        let serial = (!id.serial.is_empty()).then_some(id.serial.as_str());
        let info = find_box(id.usb_pid, serial)?;
        let device = info.open().wait().map_err(|e| format!("open: {e}"))?;
        let intf = device.claim_interface(INTERFACE).wait().map_err(|e| {
            format!("cannot claim USB interface {INTERFACE} (another program may hold it): {e}")
        })?;
        let reads = intf
            .endpoint::<Interrupt, In>(EP_IN)
            .map_err(|e| format!("endpoint {EP_IN:#04x}: {e}"))?;
        let out = intf
            .endpoint::<Bulk, Out>(EP_OUT)
            .map_err(|e| format!("endpoint {EP_OUT:#04x}: {e}"))?;
        let (tx, bodies) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("ob-params".into())
            .spawn(move || reader_loop(reads, &tx, &stopping))
            .map_err(|e| e.to_string())?;
        let wake = thread.thread().clone();
        Ok(Self {
            out,
            bodies,
            stop,
            reader: Some((thread, wake)),
            _device: device,
        })
    }

    /// One body as one bulk transfer on EP 0x02.
    pub fn send(&mut self, body: &[u8]) -> Result<(), String> {
        if !write_len_ok(body.len()) {
            return Err(format!(
                "refused: a {}-byte body (USB writes are 1..1023 B, not 512)",
                body.len()
            ));
        }
        match self
            .out
            .transfer_blocking(body.to_vec().into(), SEND_TIMEOUT)
            .status
        {
            Ok(()) => Ok(()),
            Err(TransferError::Cancelled) => Err("writing to the box timed out".to_string()),
            Err(e) => Err(format!("write on EP {EP_OUT:#04x}: {e}")),
        }
    }

    /// The next body from the box, waiting at most `wait`.
    pub fn recv(&self, wait: Duration) -> Option<Inbound> {
        self.bodies.recv_timeout(wait).ok()
    }
}

impl Drop for ParamChannel {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some((thread, wake)) = self.reader.take() {
            wake.unpark();
            if thread.join().is_err() {
                log::warn!("Overbridge parameters: the reader ended in a panic");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_end_short() {
        assert!(write_len_ok(36) && write_len_ok(1023) && write_len_ok(513));
        assert!(!write_len_ok(0) && !write_len_ok(512) && !write_len_ok(1024));
    }
}

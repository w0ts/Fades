//! The devices behind a bridge box: what its messages say about them, and
//! each one handed to a driver as a [`HidPort`].

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::codec::{self, Joined, Joiner, SysexReader};
use super::descriptor::{self, HidInterface};
use super::message::{Attach, Down, Hello, Status, Up, setup};
use crate::bulk_port::BulkPort;
use crate::hid_port::{HidPort, PortError};

/// Where the hub's frames go: the tunnel port's MIDI output.
pub type Sink = Box<dyn Fn(&[u8]) + Send + Sync>;

/// The notice that carries a line of the box's own log.
const LOG_NOTICE: u8 = 6;
/// How long a control request waits for the box's answer.
const CONTROL_WAIT: Duration = Duration::from_millis(500);
/// Down limits until the box has said its own (the v1 boxes' values).
const FRAME_MAX_DEFAULT: usize = 256;
const MESSAGE_MAX_DEFAULT: usize = 1024;

/// One input transfer of a tunnelled device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// The box's clock when the transfer completed (wraps).
    pub time_us: u32,
    pub interface: u8,
    pub endpoint: u8,
    pub data: Vec<u8>,
}

struct Attached {
    attach: Arc<Attach>,
    generation: u64,
    inputs: Option<Sender<Input>>,
}

/// Where the answer to a control request goes.
type Answer = Sender<(Status, Vec<u8>)>;

#[derive(Default)]
struct State {
    reader: SysexReader,
    joiner: Joiner,
    hello: Option<Hello>,
    devices: HashMap<u8, Attached>,
    pending: HashMap<(u8, u8), Answer>,
    next_tag: u8,
    generation: u64,
}

#[derive(Default)]
pub struct Hub {
    state: Mutex<State>,
    sink: Mutex<Option<Sink>>,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub").finish_non_exhaustive()
    }
}

impl Hub {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets where frames go (`None` while the box's port is closed).
    pub fn set_sink(&self, sink: Option<Sink>) {
        *self.sink.lock().unwrap_or_else(PoisonError::into_inner) = sink;
    }

    /// The box went away: every device behind it is gone.
    pub fn reset(&self) {
        let mut s = self.state();
        s.devices.clear();
        s.pending.clear();
        s.hello = None;
        s.joiner.clear();
    }

    /// What the box said about itself, once it has.
    #[must_use]
    pub fn hello(&self) -> Option<Hello> {
        self.state().hello
    }

    /// The devices behind the box now, by number.
    #[must_use]
    pub fn devices(&self) -> Vec<(u8, Arc<Attach>)> {
        let mut v: Vec<_> = self
            .state()
            .devices
            .iter()
            .map(|(&n, d)| (n, Arc::clone(&d.attach)))
            .collect();
        v.sort_by_key(|&(n, _)| n);
        v
    }

    /// The product name of the first device with a MIDI interface: the
    /// controller whose MIDI the box's second cable carries.
    #[must_use]
    pub fn midi_product(&self) -> Option<String> {
        self.devices()
            .into_iter()
            .find(|(_, a)| descriptor::has_midi(&a.configuration))
            .and_then(|(_, a)| a.product.clone())
    }

    /// Sends a message to the box; false when it is too large or no port is open.
    pub fn send(&self, device: u8, message: &Down) -> bool {
        let (frame_max, message_max) = self
            .state()
            .hello
            .map_or((FRAME_MAX_DEFAULT, MESSAGE_MAX_DEFAULT), |h| {
                (usize::from(h.frame_max), usize::from(h.message_max))
            });
        let (kind, payload) = message.encode();
        if payload.len() > message_max {
            return false;
        }
        let frames = codec::frames(kind, device, &payload, frame_max);
        let sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sink) = sink.as_ref() else {
            return false;
        };
        for f in &frames {
            sink(f);
        }
        !frames.is_empty()
    }

    /// Asks the box to say hello and list its devices again.
    pub fn request_hello(&self) -> bool {
        self.send(0, &Down::HelloRequest)
    }

    /// MIDI bytes from the box's tunnel port.
    pub fn receive(&self, bytes: &[u8]) {
        let mut s = self.state();
        for sysex in s.reader.push(bytes) {
            let Some((header, payload)) = codec::parse(&sysex) else {
                continue;
            };
            if let Joined::Done(kind, device, payload) = s.joiner.push(header, payload)
                && let Some(message) = Up::decode(kind, &payload)
            {
                handle(&mut s, device, message);
            }
        }
    }

    /// Whether a driver has the device `vendor_id`:`product_id` (`claim`).
    #[must_use]
    pub fn drives(&self, vendor_id: u16, product_id: u16) -> bool {
        self.state().devices.values().any(|d| {
            d.inputs.is_some()
                && d.attach.vendor_id == vendor_id
                && d.attach.product_id == product_id
        })
    }

    /// The device `vendor_id`:`product_id` behind the box, for a driver to
    /// talk to as to a local HID device, when it is there, has a HID
    /// interface and no driver has it yet.
    pub fn claim(self: &Arc<Self>, vendor_id: u16, product_id: u16) -> Option<TunnelDevice> {
        self.claim_where(vendor_id, product_id, true)
    }

    /// The device behind the box, for a driver that talks to its endpoints
    /// itself ([`crate::bulk_port::BulkPort`]): with or without HID.
    pub fn claim_device(self: &Arc<Self>, vendor_id: u16, product_id: u16) -> Option<TunnelDevice> {
        self.claim_where(vendor_id, product_id, false)
    }

    fn claim_where(
        self: &Arc<Self>,
        vendor_id: u16,
        product_id: u16,
        needs_hid: bool,
    ) -> Option<TunnelDevice> {
        let mut s = self.state();
        let (&device, attached) = s.devices.iter_mut().find(|(_, d)| {
            d.inputs.is_none()
                && d.attach.vendor_id == vendor_id
                && d.attach.product_id == product_id
        })?;
        let hid = descriptor::hid_interface(&attached.attach.configuration);
        if needs_hid && hid.is_none() {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        attached.inputs = Some(tx);
        Some(TunnelDevice {
            hub: Arc::clone(self),
            device,
            generation: attached.generation,
            hid,
            attach: Arc::clone(&attached.attach),
            inputs: rx,
        })
    }

    fn release(&self, device: u8, generation: u64) {
        if let Some(d) = self.state().devices.get_mut(&device)
            && d.generation == generation
        {
            d.inputs = None;
        }
    }

    /// Sends a control request and waits for the box's answer.
    fn control(&self, device: u8, setup: [u8; 8], data: Vec<u8>) -> Result<Vec<u8>, PortError> {
        let (tx, rx) = std::sync::mpsc::channel();
        let tag = {
            let mut s = self.state();
            let tag = s.next_tag;
            s.next_tag = s.next_tag.wrapping_add(1);
            s.pending.insert((device, tag), tx);
            tag
        };
        if !self.send(device, &Down::Control { tag, setup, data }) {
            self.state().pending.remove(&(device, tag));
            return Err(PortError("the bridge box cannot take the request".into()));
        }
        match rx.recv_timeout(CONTROL_WAIT) {
            Ok((Status::Done, data)) => Ok(data),
            Ok((status, _)) => Err(PortError(format!("control request ended {status:?}"))),
            Err(_) => {
                self.state().pending.remove(&(device, tag));
                Err(PortError("no answer from the bridge box".into()))
            }
        }
    }
}

fn handle(s: &mut State, device: u8, message: Up) {
    match message {
        Up::Hello(hello) => {
            // The box started again (or answers a request and lists its
            // devices next): what was known of its devices is gone.
            s.hello = Some(hello);
            s.devices.clear();
            s.pending.clear();
        }
        Up::Attach(attach) => {
            s.generation += 1;
            let attached = Attached {
                attach: Arc::from(attach),
                generation: s.generation,
                inputs: None,
            };
            s.devices.insert(device, attached);
        }
        Up::Detach => {
            s.devices.remove(&device);
            s.pending.retain(|&(d, _), _| d != device);
        }
        Up::Input {
            time_us,
            interface,
            endpoint,
            data,
        } => {
            if let Some(tx) = s.devices.get(&device).and_then(|d| d.inputs.as_ref()) {
                drop(tx.send(Input {
                    time_us,
                    interface,
                    endpoint,
                    data,
                }));
            }
        }
        Up::ControlResult { tag, status, data } => {
            if let Some(tx) = s.pending.remove(&(device, tag)) {
                drop(tx.send((status, data)));
            }
        }
        Up::Notice {
            code: LOG_NOTICE,
            fields,
        } => {
            log::info!("bridge box says: {}", String::from_utf8_lossy(&fields));
        }
        Up::Notice { code, fields } => {
            log::info!("bridge box notice {code} (device {device}): {fields:02x?}");
        }
    }
}

/// A device behind the bridge box, claimed by one driver until dropped.
pub struct TunnelDevice {
    hub: Arc<Hub>,
    device: u8,
    generation: u64,
    hid: Option<HidInterface>,
    attach: Arc<Attach>,
    inputs: Receiver<Input>,
}

impl std::fmt::Debug for TunnelDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelDevice")
            .field("device", &self.device)
            .field("hid", &self.hid)
            .finish_non_exhaustive()
    }
}

impl Drop for TunnelDevice {
    fn drop(&mut self) {
        self.hub.release(self.device, self.generation);
    }
}

const GET_REPORT: u8 = 0x01;
const SET_REPORT: u8 = 0x09;
const TO_INTERFACE: u8 = 0x21;
const FROM_INTERFACE: u8 = 0xA1;
const INPUT_REPORT: u16 = 0x0100;
const OUTPUT_REPORT: u16 = 0x0200;
const FEATURE_REPORT: u16 = 0x0300;

/// A report's bytes on the wire: without the leading 0 a report without an
/// id carries for the HID API.
fn wire(report: &[u8]) -> &[u8] {
    match report.split_first() {
        Some((0, rest)) => rest,
        _ => report,
    }
}

impl TunnelDevice {
    /// The device's descriptors, as the box read them.
    #[must_use]
    pub fn attach(&self) -> &Attach {
        &self.attach
    }

    /// Sends a control request to the device and waits for its answer.
    ///
    /// # Errors
    /// When the box cannot carry it or the device does not answer.
    pub fn control(&self, setup: [u8; 8], data: Vec<u8>) -> Result<Vec<u8>, PortError> {
        self.hub.control(self.device, setup, data)
    }

    /// Asks the box to start (or stop) streaming an endpoint of the device.
    #[must_use]
    pub fn open_stream(&self, interface: u8, endpoint: u8, close: bool) -> bool {
        let message = Down::Open {
            interface,
            endpoint,
            close,
        };
        self.hub.send(self.device, &message)
    }

    fn hid(&self) -> Result<HidInterface, PortError> {
        self.hid
            .ok_or_else(|| PortError("the device has no HID interface".into()))
    }

    fn interface_of(&self, endpoint: u8) -> Result<u8, PortError> {
        descriptor::endpoints(&self.attach.configuration)
            .iter()
            .find(|e| e.address == endpoint)
            .map(|e| e.interface)
            .ok_or_else(|| PortError(format!("the device has no endpoint {endpoint:02x}")))
    }

    fn set_report(&self, kind: u16, report: &[u8]) -> Result<(), PortError> {
        let id = u16::from(report.first().copied().unwrap_or(0));
        let data = wire(report).to_vec();
        let length = u16::try_from(data.len()).map_err(|_| PortError("report too long".into()))?;
        let setup = setup(
            TO_INTERFACE,
            SET_REPORT,
            kind | id,
            u16::from(self.hid()?.interface),
            length,
        );
        self.hub.control(self.device, setup, data).map(drop)
    }

    fn get_report(&self, kind: u16, buf: &mut [u8]) -> Result<usize, PortError> {
        let id = u16::from(buf.first().copied().unwrap_or(0));
        let length = u16::try_from(buf.len()).unwrap_or(u16::MAX);
        let setup = setup(
            FROM_INTERFACE,
            GET_REPORT,
            kind | id,
            u16::from(self.hid()?.interface),
            length,
        );
        let data = self.hub.control(self.device, setup, Vec::new())?;
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        Ok(n)
    }
}

impl HidPort for TunnelDevice {
    fn write(&self, report: &[u8]) -> Result<usize, PortError> {
        let hid = self.hid()?;
        let Some(endpoint) = hid.output else {
            return self
                .set_report(OUTPUT_REPORT, report)
                .map(|()| report.len());
        };
        let message = Down::Output {
            interface: hid.interface,
            endpoint,
            data: wire(report).to_vec(),
        };
        if self.hub.send(self.device, &message) {
            Ok(report.len())
        } else {
            Err(PortError("the bridge box cannot take the report".into()))
        }
    }

    fn send_feature_report(&self, report: &[u8]) -> Result<(), PortError> {
        self.set_report(FEATURE_REPORT, report)
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize, PortError> {
        self.get_report(FEATURE_REPORT, buf)
    }

    fn get_input_report(&self, buf: &mut [u8]) -> Result<usize, PortError> {
        self.get_report(INPUT_REPORT, buf)
    }

    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, PortError> {
        let wait = Duration::from_millis(u64::try_from(timeout_ms.max(0)).unwrap_or(0));
        match self.inputs.recv_timeout(wait) {
            Ok(input) if input.interface == self.hid()?.interface => {
                let n = input.data.len().min(buf.len());
                buf[..n].copy_from_slice(&input.data[..n]);
                Ok(n)
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => Ok(0),
            Err(RecvTimeoutError::Disconnected) => {
                Err(PortError("the device left the bridge box".into()))
            }
        }
    }
}

/// How long a bulk write waits for room in the link before it gives up.
const BULK_WRITE_WAIT: Duration = Duration::from_millis(200);

impl BulkPort for TunnelDevice {
    fn start_reading(&self, endpoint: u8) -> Result<(), PortError> {
        if self.open_stream(self.interface_of(endpoint)?, endpoint, false) {
            Ok(())
        } else {
            Err(PortError("the bridge box cannot take the request".into()))
        }
    }

    fn write_bulk(&self, endpoint: u8, data: &[u8]) -> Result<(), PortError> {
        let message = Down::Output {
            interface: self.interface_of(endpoint)?,
            endpoint,
            data: data.to_vec(),
        };
        let started = std::time::Instant::now();
        while !self.hub.send(self.device, &message) {
            if started.elapsed() > BULK_WRITE_WAIT {
                return Err(PortError("the bridge box cannot take the transfer".into()));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    fn read_bulk(
        &self,
        endpoint: u8,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, PortError> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.inputs.recv_timeout(left) {
                Ok(input) if input.endpoint == endpoint => {
                    let n = input.data.len().min(buf.len());
                    buf[..n].copy_from_slice(&input.data[..n]);
                    return Ok(n);
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Ok(0),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(PortError("the device left the bridge box".into()));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "hub_tests.rs"]
pub(crate) mod tests;

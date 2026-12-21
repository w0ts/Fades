// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! One box's audio, opened by Fades itself: its interfaces claimed, its
//! blocks written into a shared ring of this process (named
//! `/fades.<pid>.<6 hex>`, removed when the stream ends), which the deck
//! reads like any other.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use nusb::MaybeFuture;

use super::devices::{self, Device};
use super::follow::Allow;
use super::owners::{self, Blocked};
use super::pipe::{AudioOptions, AudioPipe, AudioStats};
use super::region::{Region, RingWriter};
use super::stream::Stream;
use super::sync_region::SyncRegion;
use super::{BoxId, supported_boxes};

/// Every supported box on USB now. Lists the devices only: nothing is
/// opened or claimed. Empty (and logged) when the list cannot be read.
pub fn boxes_on_usb() -> Vec<BoxId> {
    match nusb::list_devices().wait() {
        Ok(devs) => {
            let devs: Vec<nusb::DeviceInfo> = devs.collect();
            supported_boxes(
                devs.iter()
                    .map(|d| (d.vendor_id(), d.product_id(), d.serial_number())),
            )
        }
        Err(e) => {
            log::warn!("Overbridge: cannot list USB devices: {e}");
            Vec::new()
        }
    }
}

/// Why a box's audio does not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// Its model speaks a protocol Fades does not stream.
    Unsupported(String),
    /// It is not on USB in its Overbridge mode.
    NotOnUsb,
    /// The maker's driver extension holds its audio interfaces.
    DriverHolds(String),
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "{what}"),
            Self::NotOnUsb => f.write_str("the box is not on USB in its Overbridge mode"),
            Self::DriverHolds(who) => {
                write!(f, "{who} holds the box's audio: {}", owners::DEXT_HINT)
            }
            Self::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// The box a stream serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub id: BoxId,
    /// The channels in the ring, box to host, in order.
    pub ins: Vec<&'static str>,
}

/// One box's audio stream. Dropping it stops the stream, gives the box's
/// interfaces back and removes the shared regions' names (a deck that
/// still reads keeps its mapping).
#[derive(Debug)]
pub struct BoxStream {
    pipe: AudioPipe,
    region: Arc<Region>,
    served: Served,
}

/// Opens in this process so far: each region's name is new.
static OPENED: AtomicU32 = AtomicU32::new(0);

/// FNV-1a over the box and the number of the open, cut to 24 bits.
fn tag(id: &BoxId, open: u32) -> u32 {
    id.usb_pid
        .to_le_bytes()
        .iter()
        .chain(id.serial.as_bytes())
        .chain(&open.to_le_bytes())
        .fold(0x811c_9dc5_u32, |h, &x| {
            (h ^ u32::from(x)).wrapping_mul(0x0100_0193)
        })
        & 0x00ff_ffff
}

/// The ring's name for this open of the box: at most 19 characters (macOS
/// allows 31), its sync region's 21.
fn region_name(pid: u32, id: &BoxId, open: u32) -> String {
    format!("/fades.{pid}.{:06x}", tag(id, open))
}

/// Whether the box's audio interfaces can be taken.
fn check_owners(model: &Device) -> Result<(), OpenError> {
    let owners = owners::interface_owners(model.pid).map_err(OpenError::Failed)?;
    match owners::audio_blocked(&owners) {
        None => Ok(()),
        Some(Blocked::Absent) => Err(OpenError::NotOnUsb),
        Some(Blocked::Missing(n)) => Err(OpenError::Failed(format!(
            "the {}'s USB interface {n} is not there",
            model.name
        ))),
        Some(Blocked::Driver(_, who)) => Err(OpenError::DriverHolds(who)),
    }
}

impl BoxStream {
    /// Opens the box `id` (the first of its model when its serial is
    /// empty): checks that its audio interfaces are free, makes the shared
    /// ring (and for the Digitone II the sync region beside it) and starts
    /// the USB pipe into it, `blocks` per transfer (`super::transfer`).
    pub fn open(id: &BoxId, blocks: usize) -> Result<Self, OpenError> {
        let model = devices::by_pid(id.usb_pid)
            .ok_or_else(|| OpenError::Unsupported(format!("USB product id {:04x}", id.usb_pid)))?;
        if !model.supported() {
            return Err(OpenError::Unsupported(format!(
                "the {} speaks Overbridge {}, which is not supported yet",
                model.name,
                model.version.label()
            )));
        }
        check_owners(model)?;
        let open = OPENED.fetch_add(1, Relaxed);
        let name = region_name(std::process::id(), id, open);
        let region =
            Region::create(&name, model.ins.len(), model.pid).map_err(OpenError::Failed)?;
        let sync = if id.is_digitone_ii() {
            Some(SyncRegion::create(&name).map_err(OpenError::Failed)?)
        } else {
            None
        };
        let sink = Stream::new(RingWriter::new(Arc::clone(&region)), sync, Allow::Song);
        let serial = (!id.serial.is_empty()).then_some(id.serial.as_str());
        let pipe = AudioPipe::start_box(
            model,
            serial,
            AudioOptions::for_transfer(blocks),
            Arc::new(AudioStats::default()),
            sink,
        )
        .map_err(OpenError::Failed)?;
        region.set_streaming(true);
        log::info!("Overbridge: \"{}\" streaming into {name}", pipe.name());
        let served = Served {
            id: BoxId {
                name: model.name.to_string(),
                ..id.clone()
            },
            ins: model.in_names().collect(),
        };
        Ok(Self {
            pipe,
            region,
            served,
        })
    }

    /// The ring's name, for `crate::shm::Shm::open` (and for the Digitone
    /// II `crate::hostsync::SyncShm::open`).
    pub fn shm_name(&self) -> &str {
        self.region.name()
    }

    pub fn served(&self) -> &Served {
        &self.served
    }

    /// Why the stream stopped, once it has.
    pub fn failure(&self) -> Option<String> {
        if self.pipe.is_running() {
            return None;
        }
        Some(
            self.pipe
                .failure()
                .unwrap_or_else(|| "the stream stopped".to_string()),
        )
    }

    /// The stream's counters, for the log.
    pub fn stats_line(&self) -> String {
        self.pipe.stats().line()
    }
}

impl Drop for BoxStream {
    fn drop(&mut self) {
        self.pipe.stop();
        self.region.set_streaming(false);
        log::info!(
            "Overbridge: {} stopped; {}",
            self.served.id.name,
            self.pipe.stats().line()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_open_has_a_name_of_its_own_that_macos_allows() {
        let id = BoxId {
            usb_pid: 0x0b34,
            serial: "000123456789".into(),
            name: "Digitone II".into(),
        };
        let a = region_name(99_999, &id, 0);
        let b = region_name(99_999, &id, 1);
        assert_ne!(a, b);
        assert!(a.starts_with("/fades.99999.") && a.len() == 19, "{a}");
        assert!(a.len() + 2 <= 31, "the sync region's name fits too");
        let other = BoxId {
            serial: "000123456780".into(),
            ..id.clone()
        };
        assert_ne!(region_name(1, &id, 0), region_name(1, &other, 0));
    }

    #[test]
    fn a_box_fades_does_not_stream_is_refused_before_usb_is_touched() {
        let tonverk = BoxId {
            usb_pid: 0x0b2a,
            ..BoxId::default()
        };
        assert!(matches!(
            BoxStream::open(&tonverk, crate::usb::transfer::DEFAULT_BLOCKS),
            Err(OpenError::Unsupported(_))
        ));
        let unknown = BoxId {
            usb_pid: 0x1234,
            ..BoxId::default()
        };
        assert!(matches!(
            BoxStream::open(&unknown, crate::usb::transfer::DEFAULT_BLOCKS),
            Err(OpenError::Unsupported(_))
        ));
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! An Overbridge box's audio over USB, inside Fades: no helper process.
//!
//! - `devices`: the boxes Fades knows, by USB product id; `blocks`: their
//!   audio blocks; `transfer`: the transfer sizes a box streams with (all
//!   pure, everywhere);
//! - `boxes_on_usb`: the supported boxes plugged in (listing only);
//! - `BoxStream`: one box's audio, from its USB interfaces 1 and 2 into a
//!   shared ring the deck reads (`crate::shm`), and for the Digitone II the
//!   deck's music back to it (`follow`, `sync_region`). While a stream runs,
//!   Fades owns the box's audio interfaces;
//! - `params`: the box's parameter channel (interface 3), for snapshots;
//!   `split` cuts what it reads into messages.
//!
//! The USB side builds on macOS and Linux (not on Windows, where the
//! maker's driver holds the box).

pub mod blocks;
pub mod devices;
pub mod split;
pub mod transfer;

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod fake_sync;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod follow;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod owners;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod params;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod pipe;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod region;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod rt;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod stream;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod sync_region;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod wait;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod box_stream;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use box_stream::{BoxStream, OpenError, Served, boxes_on_usb};

/// The USB vendor id of every Overbridge box.
pub const ELEKTRON_VID: u16 = 0x1935;

/// One Overbridge box: which model (its USB product id), which one of them
/// (its serial) and its name in the table.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct BoxId {
    pub usb_pid: u16,
    /// The USB serial number; empty when the box gives none, or for a box
    /// not on USB yet (any box of that model then).
    pub serial: String,
    pub name: String,
}

impl BoxId {
    /// A Digitone II that is not on USB in its Overbridge mode yet: the
    /// first one that comes.
    pub fn digitone_ii() -> Self {
        Self {
            usb_pid: devices::DIGITONE_II.pid,
            serial: String::new(),
            name: devices::DIGITONE_II.name.to_string(),
        }
    }

    /// The Digitone II, whose four track groups and sync it has.
    pub fn is_digitone_ii(&self) -> bool {
        self.usb_pid == devices::DIGITONE_II.pid
    }

    /// Whether `other` can be this box: the same model, and the same serial
    /// unless either does not know it.
    pub fn matches(&self, other: &Self) -> bool {
        self.usb_pid == other.usb_pid
            && (self.serial.is_empty() || other.serial.is_empty() || self.serial == other.serial)
    }
}

/// Is this USB device the box asked for? `want_serial` empty = any of that
/// product id.
pub fn is_box(vid: u16, pid: u16, serial: Option<&str>, want_pid: u16, want_serial: &str) -> bool {
    vid == ELEKTRON_VID
        && pid == want_pid
        && (want_serial.is_empty() || serial == Some(want_serial))
}

/// The supported boxes among these USB devices `(vendor, product,
/// serial)`, in their order.
pub fn supported_boxes<'a>(devs: impl Iterator<Item = (u16, u16, Option<&'a str>)>) -> Vec<BoxId> {
    devs.filter(|(vid, _, _)| *vid == ELEKTRON_VID)
        .filter_map(|(_, pid, serial)| {
            devices::supported(pid).map(|d| BoxId {
                usb_pid: pid,
                serial: serial.unwrap_or("").to_string(),
                name: d.name.to_string(),
            })
        })
        .collect()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
/// The box with this product id (and serial, unless empty) on USB.
pub(crate) fn find_box(pid: u16, serial: Option<&str>) -> Result<nusb::DeviceInfo, String> {
    use nusb::MaybeFuture;
    let name = devices::by_pid(pid).map_or("Overbridge box", |d| d.name);
    let want = serial.unwrap_or("");
    nusb::list_devices()
        .wait()
        .map_err(|e| format!("cannot list USB devices: {e}"))?
        .find(|d| is_box(d.vendor_id(), d.product_id(), d.serial_number(), pid, want))
        .ok_or_else(|| {
            format!("no {name} ({ELEKTRON_VID:04x}:{pid:04x}) in its Overbridge mode on USB")
        })
}

/// Opens the box's device. On Linux a refusal also says how this user gets
/// access.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn open_box(info: &nusb::DeviceInfo) -> Result<nusb::Device, String> {
    use nusb::MaybeFuture;
    info.open()
        .wait()
        .map_err(|e| format!("open: {e}{}", owners::OPEN_HINT))
}

/// Claims interface `n` of the box. On Linux a kernel driver bound to it
/// is detached first (none is expected on the box's vendor interfaces);
/// on macOS this is the plain claim.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn claim(dev: &nusb::Device, n: u8) -> Result<nusb::Interface, nusb::Error> {
    use nusb::MaybeFuture;
    dev.detach_and_claim_interface(n).wait()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_are_found_by_product_id_and_serial() {
        assert!(is_box(0x1935, 0x0b34, Some("A1"), 0x0b34, ""));
        assert!(is_box(0x1935, 0x0b34, Some("A1"), 0x0b34, "A1"));
        assert!(!is_box(0x1935, 0x0b34, Some("A1"), 0x0b34, "B2"));
        assert!(!is_box(0x1935, 0x0b34, None, 0x0b34, "A1"));
        assert!(!is_box(0x1234, 0x0b34, Some("A1"), 0x0b34, ""));
        assert!(!is_box(0x1935, 0x0b4a, Some("A1"), 0x0b34, ""));
        let devs = [
            (0x1935, 0x0b4a, Some("S1")),
            (0x05ac, 0x0b34, Some("X")),
            (0x1935, 0x0b2a, Some("T")),
            (0x1935, 0x0b34, None),
            (0x1935, 0x0b4b, Some("M")),
        ];
        let got = supported_boxes(devs.into_iter());
        assert_eq!(
            got,
            [
                BoxId {
                    usb_pid: 0x0b4a,
                    serial: "S1".into(),
                    name: "Syntakt".into()
                },
                BoxId {
                    usb_pid: 0x0b34,
                    serial: String::new(),
                    name: "Digitone II".into()
                },
            ],
            "version 3 and version 1 boxes are left out, as other vendors"
        );
    }

    #[test]
    fn a_box_without_a_serial_matches_any_of_its_model() {
        let a = BoxId {
            usb_pid: 0x0b34,
            serial: "A1".into(),
            name: "Digitone II".into(),
        };
        let b = BoxId {
            serial: "B2".into(),
            ..a.clone()
        };
        assert!(BoxId::digitone_ii().matches(&a) && a.matches(&BoxId::digitone_ii()));
        assert!(a.matches(&a) && !a.matches(&b));
        let syntakt = BoxId {
            usb_pid: 0x0b4a,
            ..BoxId::default()
        };
        assert!(!syntakt.matches(&BoxId::digitone_ii()));
        assert!(BoxId::digitone_ii().is_digitone_ii() && !syntakt.is_digitone_ii());
    }
}

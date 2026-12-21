// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Who holds a box's audio interfaces (1 and 2), read from the system's
//! device registry: nothing is opened. With the maker's driver extension
//! on, they show it as their exclusive owner (its class name holds
//! "elektron"); switched off and the box plugged in again, they show none.
//! The MIDI interface belongs to the MIDI server either way.
//!
//! Linux tells nobody's name: there the box's interfaces are listed when
//! the box is, and the claim itself reports another holder.

#[cfg(target_os = "macos")]
use std::process::Command;

use super::ELEKTRON_VID;

/// Why a claim of the box's interfaces may fail: on macOS the maker's
/// driver extension holds them.
#[cfg(target_os = "macos")]
pub const CLAIM_HINT: &str = "turn the \"Overbridge Engine\" driver extension off (System Settings > General > Login Items & Extensions > Driver Extensions), then plug the box in again";
/// Why a claim of the box's interfaces may fail on Linux.
#[cfg(not(target_os = "macos"))]
pub const CLAIM_HINT: &str = "another program holds the box's Overbridge interfaces";

/// Added to a refused open: on Linux, this user may not reach the box.
#[cfg(target_os = "linux")]
pub const OPEN_HINT: &str = " (this user may need access to USB devices of vendor 1935: install Fades' udev rules, see the Controllers page, Linux, then plug the box in again)";
/// Added to a refused open: nothing on macOS.
#[cfg(not(target_os = "linux"))]
pub const OPEN_HINT: &str = "";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceOwner {
    pub number: u8,
    /// `UsbExclusiveOwner`, if any (a driver's class, or "pid N, name" for a
    /// program).
    pub owner: Option<String>,
}

/// Why the audio interfaces cannot be taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    /// The box is not on USB (not in its Overbridge mode).
    Absent,
    /// An interface the audio needs is not there.
    Missing(u8),
    /// The maker's driver extension holds this interface.
    Driver(u8, String),
}

#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
struct Record {
    vid: Option<u32>,
    pid: Option<u32>,
    number: Option<u8>,
    owner: Option<String>,
}

#[cfg(any(target_os = "macos", test))]
fn value(line: &str, key: &str) -> Option<String> {
    let t = line.trim_start_matches([' ', '|']).trim();
    let rest = t.strip_prefix(&format!("\"{key}\" = "))?;
    Some(rest.trim().trim_matches('"').to_string())
}

#[cfg(any(target_os = "macos", test))]
fn flush(r: Option<Record>, pid: u16, out: &mut Vec<InterfaceOwner>) {
    if let Some(r) = r
        && r.vid == Some(u32::from(ELEKTRON_VID))
        && r.pid == Some(u32::from(pid))
        && let Some(number) = r.number
    {
        out.push(InterfaceOwner {
            number,
            owner: r.owner,
        });
    }
}

#[cfg(any(target_os = "macos", test))]
/// Parse `ioreg -r -c IOUSBHostInterface -l -w0` for the interfaces of
/// the boxes with USB product id `pid`: one record per top-level `+-o
/// IOUSBHostInterface` line; the properties of child nodes (a driver
/// attached below, indented `+-o`) are ignored.
pub fn parse_ioreg(text: &str, pid: u16) -> Vec<InterfaceOwner> {
    let mut out = Vec::new();
    let mut cur: Option<Record> = None;
    let mut in_child = false;
    for line in text.lines() {
        if line.starts_with("+-o ") {
            flush(cur.take(), pid, &mut out);
            cur = line.contains("IOUSBHostInterface").then(Record::default);
            in_child = false;
            continue;
        }
        if line.contains("+-o ") {
            in_child = true;
            continue;
        }
        let Some(r) = cur.as_mut() else { continue };
        if in_child {
            continue;
        }
        if let Some(v) = value(line, "idVendor") {
            r.vid = v.parse().ok();
        } else if let Some(v) = value(line, "idProduct") {
            r.pid = v.parse().ok();
        } else if let Some(v) = value(line, "bInterfaceNumber") {
            r.number = v.parse().ok();
        } else if let Some(v) = value(line, "UsbExclusiveOwner") {
            r.owner = Some(v);
        }
    }
    flush(cur, pid, &mut out);
    out.sort_by_key(|o| o.number);
    out
}

/// The interfaces of the boxes with product id `pid` and their owners,
/// from the registry (read only). Empty when no such box is on USB.
#[cfg(target_os = "macos")]
pub fn interface_owners(pid: u16) -> Result<Vec<InterfaceOwner>, String> {
    let o = Command::new("/usr/sbin/ioreg")
        .args(["-r", "-c", "IOUSBHostInterface", "-l", "-w0"])
        .output()
        .map_err(|e| format!("cannot run ioreg: {e}"))?;
    if !o.status.success() {
        return Err(format!("ioreg failed: {}", o.status));
    }
    Ok(parse_ioreg(&String::from_utf8_lossy(&o.stdout), pid))
}

/// The box's interfaces 1 to 3 with no owner known, when a box with
/// product id `pid` is on USB (listing only); empty when none is. Linux
/// does not tell who holds an interface: the claim reports it.
#[cfg(not(target_os = "macos"))]
pub fn interface_owners(pid: u16) -> Result<Vec<InterfaceOwner>, String> {
    use nusb::MaybeFuture;
    let there = nusb::list_devices()
        .wait()
        .map_err(|e| format!("cannot list USB devices: {e}"))?
        .any(|d| d.vendor_id() == ELEKTRON_VID && d.product_id() == pid);
    Ok(listed(there))
}

/// The interfaces a listed box is taken to have, when the system does not
/// tell their owners.
#[cfg(any(not(target_os = "macos"), test))]
fn listed(there: bool) -> Vec<InterfaceOwner> {
    if there {
        (1..=3)
            .map(|number| InterfaceOwner {
                number,
                owner: None,
            })
            .collect()
    } else {
        Vec::new()
    }
}

/// Whether the audio interfaces 1 and 2 can be taken: there, and not held
/// by the maker's driver. Another owner (another program of ours) is left
/// to the claim, which reports a real conflict.
pub fn audio_blocked(owners: &[InterfaceOwner]) -> Option<Blocked> {
    if owners.is_empty() {
        return Some(Blocked::Absent);
    }
    for n in 1..=2u8 {
        match owners.iter().find(|o| o.number == n) {
            None => return Some(Blocked::Missing(n)),
            Some(InterfaceOwner {
                owner: Some(who), ..
            }) if is_maker_driver(who) => return Some(Blocked::Driver(n, who.clone())),
            Some(_) => {}
        }
    }
    None
}

/// The maker's driver extension, as the registry names the owner.
fn is_maker_driver(owner: &str) -> bool {
    owner.to_ascii_lowercase().contains("elektron")
}

#[cfg(test)]
mod tests {
    use super::*;

    // ioreg -r -c IOUSBHostInterface -l -w0, a Digitone II with the driver
    // extension on (shortened)
    const DEXT_ON: &str = r#"+-o IOUSBHostInterface@0  <class IOUSBHostInterface, id 0x10000519b, registered>
      "idProduct" = 2868
      "USB Product Name" = "Elektron Digitone II"
      "idVendor" = 6453
      "bInterfaceNumber" = 0
+-o IOUSBHostInterface@1  <class IOUSBHostInterface, id 0x10000519c, registered>
  |   "idProduct" = 2868
  |   "UsbExclusiveOwner" = "se_elektron_overbridge_driverkit_driver"
  |   "bInterfaceNumber" = 1
  |   "idVendor" = 6453
  |
  +-o se_elektron_overbridge_driverkit_driver  <class IOUserService>
    |   "idProduct" = 2868
    |   "bInterfaceNumber" = 7
    |   "UsbExclusiveOwner" = "child, must be ignored"
    |   "idVendor" = 6453
+-o IOUSBHostInterface@2  <class IOUSBHostInterface, id 0x10000519d, registered>
      "idProduct" = 2868
      "UsbExclusiveOwner" = "se_elektron_overbridge_driverkit_driver"
      "bInterfaceNumber" = 2
      "idVendor" = 6453
+-o IOUSBHostInterface@3  <class IOUSBHostInterface, id 0x10000519e, registered>
      "idProduct" = 2868
      "UsbExclusiveOwner" = "se_elektron_overbridge_driverkit_driver"
      "bInterfaceNumber" = 3
      "idVendor" = 6453
+-o IOUSBHostInterface@5  <class IOUSBHostInterface, id 0x1000051a0, registered>
  |   "idProduct" = 2868
  |   "UsbExclusiveOwner" = "pid 1628, MIDIServer"
  |   "bInterfaceNumber" = 5
  |   "idVendor" = 6453
+-o IOUSBHostInterface@0  <class IOUSBHostInterface, id 0x100000dfa, registered>
  |   "idProduct" = 50475
  |   "UsbExclusiveOwner" = "someone"
  |   "bInterfaceNumber" = 0
  |   "idVendor" = 1133
"#;

    #[test]
    fn parses_the_box_s_interfaces_only() {
        let o = parse_ioreg(DEXT_ON, 0x0b34);
        assert_eq!(
            o.iter().map(|i| i.number).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 5]
        );
        assert_eq!(o[0].owner, None);
        assert_eq!(
            o[1].owner.as_deref(),
            Some("se_elektron_overbridge_driverkit_driver")
        );
        assert_eq!(o[4].owner.as_deref(), Some("pid 1628, MIDIServer"));
        assert!(parse_ioreg(DEXT_ON, 0x0b4a).is_empty(), "another box");
    }

    #[test]
    fn the_driver_extension_blocks_the_audio() {
        assert_eq!(
            audio_blocked(&parse_ioreg(DEXT_ON, 0x0b34)),
            Some(Blocked::Driver(
                1,
                "se_elektron_overbridge_driverkit_driver".into()
            ))
        );
    }

    #[test]
    fn free_interfaces_can_be_taken() {
        let off = DEXT_ON
            .lines()
            .filter(|l| !l.contains("se_elektron_overbridge_driverkit_driver\""))
            .collect::<Vec<_>>()
            .join("\n");
        let o = parse_ioreg(&off, 0x0b34);
        assert_eq!(o[1].owner, None);
        assert_eq!(audio_blocked(&o), None);
    }

    #[test]
    fn another_program_on_the_audio_is_left_to_the_claim() {
        let mine = |n| InterfaceOwner {
            number: n,
            owner: Some("pid 99539, monitor".into()),
        };
        assert_eq!(audio_blocked(&[mine(1), mine(2)]), None);
    }

    #[test]
    fn a_listed_box_without_owners_is_left_to_the_claim() {
        assert_eq!(audio_blocked(&listed(true)), None);
        assert_eq!(audio_blocked(&listed(false)), Some(Blocked::Absent));
    }

    #[test]
    fn no_box_or_a_missing_interface_blocks_the_audio() {
        assert_eq!(audio_blocked(&[]), Some(Blocked::Absent));
        let some = vec![
            InterfaceOwner {
                number: 1,
                owner: None,
            },
            InterfaceOwner {
                number: 3,
                owner: None,
            },
        ];
        assert_eq!(audio_blocked(&some), Some(Blocked::Missing(2)));
    }
}

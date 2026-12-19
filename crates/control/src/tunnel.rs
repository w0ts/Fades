//! Controllers behind the bridge box: a small USB host that carries each
//! controller's own USB traffic, unchanged, inside `SysEx` on one MIDI port
//! (tunnel protocol v1, `docs/bridge-tunnel.md`).
//! A tunnelled controller is handed to the same driver as a local one:
//! same vendor and product match, same report parser and light writer.
//!
//! The box is looked for on every system: its tunnel port is opened as
//! soon as it shows up.

pub mod boards;
pub mod codec;
pub mod descriptor;
pub mod firmware;
#[cfg(not(target_os = "ios"))]
pub mod flash;
pub mod hub;
mod link;
pub mod message;

use std::sync::Arc;

pub use hub::{Hub, Input, TunnelDevice};

const TUNNEL_NAME: &str = "Fades tunnel";
const BOX_NAME: &str = "Fades bridge";
const BOX_MIDI_NAME: &str = "Fades bridge MIDI";

/// Whether a MIDI port is the box's tunnel: named so by the box, or the
/// box's first numbered port where the system names its cables by number.
#[must_use]
pub fn is_tunnel_port(name: &str) -> bool {
    name.contains(TUNNEL_NAME)
        || (name.contains(BOX_NAME) && !name.contains("MIDI") && name.trim_end().ends_with('1'))
}

/// Whether a MIDI port is one of the box's plain MIDI cables (a
/// controller's own MIDI, passed through). The box names each after the
/// controller it carries; boxes with earlier firmware had a single cable,
/// "Fades bridge MIDI" or the second numbered port.
#[must_use]
pub fn is_box_midi_port(name: &str) -> bool {
    name.contains(BOX_NAME) && !is_tunnel_port(name) && !is_old_numbered_port(name)
}

/// A numbered port of an earlier box other than its MIDI cable (port 2).
fn is_old_numbered_port(name: &str) -> bool {
    let rest = name.trim_end();
    rest.rsplit_once(" Port ")
        .is_some_and(|(_, n)| n.parse::<u8>().is_ok_and(|n| n != 2))
}

/// What the port's name says of the controller behind it, without the
/// box's own name; None where the name is an earlier box's single cable.
fn named_product(port: &str) -> Option<String> {
    let rest = port.trim();
    let rest = rest.strip_prefix(BOX_NAME).unwrap_or(rest).trim();
    let old = rest.is_empty()
        || rest == "MIDI"
        || port.contains(BOX_MIDI_NAME)
        || rest.strip_prefix("Port ").is_some();
    (!old).then(|| rest.to_owned())
}

/// The hub of the bridge box's devices.
#[must_use]
pub fn shared() -> Option<Arc<Hub>> {
    link::shared()
}

/// Whether the device `vendor_id`:`product_id` is behind the bridge box.
#[must_use]
pub fn present(vendor_id: u16, product_id: u16) -> bool {
    shared().is_some_and(|hub| {
        hub.devices()
            .iter()
            .any(|(_, a)| a.vendor_id == vendor_id && a.product_id == product_id)
    })
}

/// Whether a driver has the device `vendor_id`:`product_id` through the
/// bridge box now.
#[must_use]
pub fn drives(vendor_id: u16, product_id: u16) -> bool {
    shared().is_some_and(|hub| hub.drives(vendor_id, product_id))
}

/// The device `vendor_id`:`product_id` behind the bridge box, for its driver.
#[must_use]
pub fn claim(vendor_id: u16, product_id: u16) -> Option<TunnelDevice> {
    shared()?.claim(vendor_id, product_id)
}

/// The firmware version of the bridge box connected now, once it has said.
#[must_use]
pub fn box_version() -> Option<[u8; 3]> {
    shared()?.hello().map(|h| h.version)
}

/// The device behind the bridge box for a driver that talks to its
/// endpoints itself, with or without a HID interface.
#[must_use]
pub fn claim_device(vendor_id: u16, product_id: u16) -> Option<TunnelDevice> {
    shared()?.claim_device(vendor_id, product_id)
}

/// The name of the controller whose MIDI the box's MIDI port carries, so a
/// profile can be picked for that port by the controller's own name.
#[must_use]
pub fn product_behind(port: &str) -> Option<String> {
    if !is_box_midi_port(port) {
        return None;
    }
    named_product(port).or_else(|| shared()?.midi_product())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_ports_are_told_apart() {
        for tunnel in [
            "Fades tunnel",
            "Fades bridge Fades tunnel",
            "Fades bridge Port 1",
        ] {
            assert!(is_tunnel_port(tunnel), "{tunnel}");
            assert!(!is_box_midi_port(tunnel), "{tunnel}");
        }
        for midi in [
            "Fades bridge MIDI",
            "Fades bridge Fades bridge MIDI",
            "Fades bridge Port 2",
            "Fades bridge DDJ-400",
            "Fades bridge Pads 2",
        ] {
            assert!(is_box_midi_port(midi), "{midi}");
            assert!(!is_tunnel_port(midi), "{midi}");
        }
        for other in ["DDJ-400", "Fades bridge Port 3", "Port 1"] {
            assert!(
                !is_tunnel_port(other) && !is_box_midi_port(other),
                "{other}"
            );
        }
        assert_eq!(product_behind("DDJ-400"), None);
        assert_eq!(
            product_behind("Fades bridge DDJ-400").as_deref(),
            Some("DDJ-400")
        );
        assert_eq!(named_product("Fades bridge Fades bridge MIDI"), None);
        assert_eq!(named_product("Fades bridge Port 2"), None);
    }
}

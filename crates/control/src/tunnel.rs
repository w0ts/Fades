//! Controllers behind the bridge box: a small USB host that carries each
//! controller's own USB traffic, unchanged, inside `SysEx` on one MIDI port
//! (tunnel protocol v1, `docs/controllers/bridge-tunnel.md` in the notes).
//! A tunnelled controller is handed to the same driver as a local one:
//! same vendor and product match, same report parser and light writer.
//!
//! On iOS the box is always looked for; on the desktop only when
//! `FADES_TUNNEL` is set (to try the box there).

pub mod codec;
pub mod descriptor;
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

/// Whether a MIDI port is the box's plain MIDI cable (the controller's own
/// MIDI interface, passed through).
#[must_use]
pub fn is_box_midi_port(name: &str) -> bool {
    name.contains(BOX_MIDI_NAME)
        || (name.contains(BOX_NAME)
            && !name.contains(TUNNEL_NAME)
            && name.trim_end().ends_with('2'))
}

/// The hub of the bridge box's devices, when the box is looked for here.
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

/// The device `vendor_id`:`product_id` behind the bridge box, for its driver.
#[must_use]
pub fn claim(vendor_id: u16, product_id: u16) -> Option<TunnelDevice> {
    shared()?.claim(vendor_id, product_id)
}

/// The product name of the controller whose MIDI the box's MIDI port
/// carries, so a profile can be picked for that port by the controller's
/// own name.
#[must_use]
pub fn product_behind(port: &str) -> Option<String> {
    if !is_box_midi_port(port) {
        return None;
    }
    shared()?.midi_product()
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
    }
}

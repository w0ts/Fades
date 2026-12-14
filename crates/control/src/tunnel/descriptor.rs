//! What a tunnelled device's configuration descriptor says: its interfaces
//! and their endpoints (alternate setting 0).

const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
const CLASS_HID: u8 = 0x03;
const CLASS_AUDIO: u8 = 0x01;
const SUBCLASS_MIDI_STREAMING: u8 = 0x03;
const INTERRUPT: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub interface: u8,
    pub class: u8,
    pub subclass: u8,
    pub address: u8,
    /// 0 control, 1 isochronous, 2 bulk, 3 interrupt.
    pub kind: u8,
    pub max_packet: u16,
}

impl Endpoint {
    #[must_use]
    pub fn is_in(&self) -> bool {
        self.address & 0x80 != 0
    }
}

/// The endpoints of alternate setting 0, in order, each with its
/// interface's class. A descriptor running past the end stops the walk.
#[must_use]
pub fn endpoints(config: &[u8]) -> Vec<Endpoint> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut interface: Option<(u8, u8, u8)> = None;
    while let Some(&len) = config.get(at) {
        let len = usize::from(len);
        let Some(d) = config.get(at..at + len).filter(|_| len >= 2) else {
            break;
        };
        match d[1] {
            INTERFACE if len >= 9 => interface = (d[3] == 0).then_some((d[2], d[5], d[6])),
            ENDPOINT if len >= 7 => {
                if let Some((number, class, subclass)) = interface {
                    out.push(Endpoint {
                        interface: number,
                        class,
                        subclass,
                        address: d[2],
                        kind: d[3] & 3,
                        max_packet: u16::from_le_bytes([d[4], d[5]]) & 0x7FF,
                    });
                }
            }
            _ => {}
        }
        at += len;
    }
    out
}

/// The HID interface a driver talks to, as the desktop HID stack opens it:
/// the first HID interface with an interrupt IN endpoint, and its interrupt
/// OUT endpoint when it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidInterface {
    pub interface: u8,
    pub input: u8,
    pub output: Option<u8>,
}

#[must_use]
pub fn hid_interface(config: &[u8]) -> Option<HidInterface> {
    let eps = endpoints(config);
    let hid = |e: &&Endpoint| e.class == CLASS_HID && e.kind == INTERRUPT;
    let input = eps.iter().filter(hid).find(|e| e.is_in())?;
    let output = eps
        .iter()
        .filter(hid)
        .find(|e| !e.is_in() && e.interface == input.interface)
        .map(|e| e.address);
    Some(HidInterface {
        interface: input.interface,
        input: input.address,
        output,
    })
}

/// Whether the device has a class-compliant MIDI interface (the box passes
/// it through on its second cable).
#[must_use]
pub fn has_midi(config: &[u8]) -> bool {
    endpoints(config)
        .iter()
        .any(|e| e.class == CLASS_AUDIO && e.subclass == SUBCLASS_MIDI_STREAMING)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A controller like the S4 MK2: MIDI streaming (bulk in and out), HID
    /// (interrupt in and out), a vendor interface, and an audio alternate
    /// setting with an isochronous endpoint.
    pub(crate) const CONFIG: &[u8] = &[
        9, 2, 0, 0, 4, 1, 0, 0x80, 250, //
        9, 4, 0, 0, 0, 1, 2, 0x20, 0, //
        9, 4, 0, 1, 1, 1, 2, 0x20, 0, //
        7, 5, 0x01, 0x05, 0x00, 0x01, 1, //
        9, 4, 1, 0, 2, 1, 3, 0, 0, //
        9, 5, 0x02, 0x02, 64, 0, 0, 0, 0, //
        9, 5, 0x83, 0x02, 64, 0, 0, 0, 0, //
        9, 4, 2, 0, 2, 3, 0, 0, 0, //
        9, 0x21, 0x11, 0x01, 0, 1, 0x22, 21, 0, //
        7, 5, 0x84, 0x03, 64, 0, 1, //
        7, 5, 0x04, 0x03, 64, 0, 2, //
        9, 4, 3, 0, 2, 0xFF, 0xF0, 0, 0, //
        7, 5, 0x85, 0x02, 64, 0, 0, //
    ];

    #[test]
    fn walks_alternate_setting_zero_only() {
        let eps = endpoints(CONFIG);
        assert_eq!(eps.len(), 5, "{eps:?}");
        assert!(eps.iter().all(|e| e.kind != 1), "no isochronous endpoint");
        assert_eq!(eps[2].address, 0x84);
        assert_eq!(eps[2].max_packet, 64);
        assert!(has_midi(CONFIG));
    }

    #[test]
    fn the_hid_interface_and_its_endpoints() {
        assert_eq!(
            hid_interface(CONFIG),
            Some(HidInterface {
                interface: 2,
                input: 0x84,
                output: Some(0x04)
            })
        );
        assert_eq!(hid_interface(&CONFIG[..40]), None, "cut short");
    }
}

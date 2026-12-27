// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The FM-1 on USB: found by its ids, its product name ("FM1-XXXX", four
//! hex digits of its own) and an audio streaming interface (a firmware
//! built without USB audio has none). Its sound is an ordinary audio input
//! of the computer, so nothing here opens it.

use super::BoxId;

/// The ids it shares with other test devices: its name tells it apart.
pub const VID: u16 = 0x1209;
pub const PID: u16 = 0x0001;
/// Its model's name in the picker.
pub const NAME: &str = "FM-1";
const LABEL: &str = "FM1-";
const LABEL_DIGITS: usize = 4;
/// USB's audio class, and its streaming subclass (MIDI is another one).
const AUDIO_STREAMING: (u8, u8) = (1, 2);

/// Whether a product name is an FM-1's own ("FM1-620C").
pub fn is_label(product: &str) -> bool {
    product.strip_prefix(LABEL).is_some_and(|digits| {
        digits.len() == LABEL_DIGITS && digits.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// The FM-1 a USB device is, if it is one that streams: `interfaces` are
/// its interfaces' classes and subclasses.
pub fn found(
    (vid, pid): (u16, u16),
    product: Option<&str>,
    serial: Option<&str>,
    mut interfaces: impl Iterator<Item = (u8, u8)>,
) -> Option<Plugged> {
    let label = product.filter(|p| is_label(p))?;
    ((vid, pid) == (VID, PID) && interfaces.any(|i| i == AUDIO_STREAMING)).then(|| Plugged {
        id: BoxId {
            usb_pid: PID,
            serial: serial.filter(|s| !s.is_empty()).unwrap_or(label).to_owned(),
            name: NAME.to_owned(),
        },
        label: label.to_owned(),
    })
}

/// An FM-1 plugged in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugged {
    pub id: BoxId,
    /// Its product name, which its audio input's name starts with.
    pub label: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUDIO: [(u8, u8); 3] = [(1, 1), (1, 3), (1, 2)];

    #[test]
    fn an_fm1_is_known_by_its_name_and_its_audio() {
        let ids = (VID, PID);
        let fm1 = found(ids, Some("FM1-620C"), Some("S9"), AUDIO.into_iter()).unwrap();
        assert_eq!(
            (fm1.id.name.as_str(), fm1.id.serial.as_str()),
            ("FM-1", "S9")
        );
        assert_eq!(fm1.label, "FM1-620C");
        assert!(fm1.id.is_fm1() && !fm1.id.is_digitone_ii());
        let nameless = found(ids, Some("FM1-620C"), None, AUDIO.into_iter()).unwrap();
        assert_eq!(nameless.id.serial, "FM1-620C", "told apart all the same");
        let midi_only = [(1, 1), (1, 3)];
        assert_eq!(
            found(ids, Some("FM1-620C"), None, midi_only.into_iter()),
            None
        );
        assert_eq!(found(ids, Some("Other"), None, AUDIO.into_iter()), None);
        assert_eq!(found(ids, None, None, AUDIO.into_iter()), None);
        assert_eq!(
            found((0x1935, PID), Some("FM1-620C"), None, AUDIO.into_iter()),
            None
        );
    }

    #[test]
    fn only_four_hex_digits_make_a_label() {
        assert!(is_label("FM1-00aF"));
        assert!(!is_label("FM1-62"));
        assert!(!is_label("FM1-620G"));
        assert!(!is_label("FM1-620C In"));
    }
}

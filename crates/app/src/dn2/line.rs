//! The DN2's MIDI port as another part of Fades uses it next to the
//! Overbridge keeper: what it sends goes out at once, and it hears every
//! message the DN2 sends (its `SysEx` and its real-time bytes). The port is
//! the keeper's (`port::KeeperPort`), opened once.

pub use launchpad::run::{Line as Dn2Line, Listener};

/// Whether a message from the DN2 is one a listener hears: a `SysEx` or a
/// transport real-time byte (clock, start, continue, stop).
#[cfg(any(target_os = "macos", windows, test))]
pub fn heard(message: &[u8]) -> bool {
    matches!(message.first(), Some(0xF0 | 0xF8 | 0xFA | 0xFB | 0xFC))
}

#[cfg(test)]
mod tests {
    use super::heard;

    #[test]
    fn a_listener_hears_sysex_and_the_transport_only() {
        assert!(heard(&[0xF0, 0x00, 0xF7]));
        assert!(heard(&[0xF8]) && heard(&[0xFA]) && heard(&[0xFB]) && heard(&[0xFC]));
        assert!(!heard(&[0x90, 60, 100]) && !heard(&[0xFE]) && !heard(&[]));
    }
}

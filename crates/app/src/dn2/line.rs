//! The DN2's MIDI port as another part of Fades uses it next to the
//! Overbridge keeper: what it sends goes out at once, and it hears every
//! message the DN2 sends (its `SysEx` and its real-time bytes). The port is
//! the keeper's (`port::KeeperPort`), opened once.

/// Who hears the DN2's messages.
pub type Listener = Box<dyn Fn(&[u8]) + Send>;

/// One DN2's MIDI port, shared.
pub trait Dn2Line: Send + Sync + std::fmt::Debug {
    /// Sends one whole message now; `false` when the port is not open.
    fn send(&self, bytes: &[u8]) -> bool;
    /// Every message the DN2 sends from now on goes to `to` (`None`:
    /// nobody listens any more). `to` runs on the port's own thread.
    fn listen(&self, to: Option<Listener>);
    /// The port is open.
    #[cfg(any(target_os = "macos", windows))]
    fn is_open(&self) -> bool;
}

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

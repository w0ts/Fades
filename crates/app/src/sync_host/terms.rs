//! The sharing terms: before a device becomes someone else's on this one,
//! the person agrees to them, once for each such device. One's own devices
//! are never asked. Until the yes nothing is listed, accepted or changed;
//! Cancel leaves everything as it was. The rules and the words only: the
//! dialog is `prefs::fades_sync_terms`.

use fades_bep::DeviceId;

use super::guests::Role;
use super::nearby::Device;
use super::pending::Answer;

/// The dialog's title.
pub(crate) const TITLE: &str = "Sharing with someone else";
/// What the person agrees to.
pub(crate) const TEXT: &str = "Only share music that you both have the right to use. \
     You are responsible for what you send and receive. \
     The makers of Fades have no access to your music and take no responsibility for what is shared.";
/// The button that agrees.
pub(crate) const AGREE: &str = "I agree";

/// The device added in the Add device dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Added {
    /// The one whose ID was typed, pasted or scanned.
    Typed,
    /// The one picked nearby.
    Nearby(Device),
}

/// What waits for the person's yes to the terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pairing {
    /// The device added in the Add device dialog.
    Add(Added),
    /// The device that asked to connect, accepted as someone else's.
    Request(DeviceId),
    /// One of own devices (its ID and name) made someone else's.
    Matched { id: String, name: String },
    /// Accepting the list (shared at `since`) of one of own devices that
    /// lists this one as someone else's, into `collection`: the answer
    /// makes it someone else's here.
    Offer {
        id: String,
        list: String,
        since: u64,
        collection: String,
    },
}

/// Whether listing a device in `role` asks for the terms first: someone
/// else's does, one's own never.
pub(crate) fn asked_for(role: Role) -> bool {
    role == Role::Someone
}

/// The pairing that waits for the terms when the device asking to connect
/// (`id`) is answered with `answer`; `None` when the answer goes ahead as it
/// is (own device, Reject, Ignore).
pub(crate) fn for_answer(id: DeviceId, answer: Answer) -> Option<Pairing> {
    match answer {
        Answer::Accept(role) if asked_for(role) => Some(Pairing::Request(id)),
        Answer::Accept(_) | Answer::Reject | Answer::Ignore => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    #[test]
    fn only_someone_elses_device_asks_for_the_terms() {
        assert!(asked_for(Role::Someone));
        assert!(!asked_for(Role::Me), "own devices are never asked");
    }

    #[test]
    fn only_accepting_as_someone_elses_waits_for_the_terms() {
        assert_eq!(
            for_answer(id(2), Answer::Accept(Role::Someone)),
            Some(Pairing::Request(id(2)))
        );
        assert_eq!(for_answer(id(2), Answer::Accept(Role::Me)), None);
        assert_eq!(for_answer(id(2), Answer::Reject), None);
        assert_eq!(for_answer(id(2), Answer::Ignore), None);
    }

    #[test]
    fn the_terms_say_who_is_responsible() {
        assert!(TEXT.contains("the right to use"));
        assert!(TEXT.contains("You are responsible"));
        assert!(TEXT.contains("no access to your music"));
    }
}

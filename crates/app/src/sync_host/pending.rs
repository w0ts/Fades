//! Devices that asked to connect: a device that is not in the list
//! connected, greeted this one and was refused (`NodeEvent::PendingDevice`);
//! the person is asked once whether to accept it. The rules, without the
//! network or the screen: one question per device (never a flood), never a
//! question about a listed or rejected device, never an automatic yes.

use std::collections::BTreeSet;
use std::time::SystemTime;

use fades_bep::DeviceId;

use super::guests::Role;
use super::settings::{SyncSettings, clean_name};

/// The most requests waiting at once; more are not queued (a device that
/// keeps trying is asked about once a place is free).
pub(crate) const MAX_WAITING: usize = 4;

/// One device asking to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub id: DeviceId,
    /// The name it gave itself (cleaned; may be empty).
    pub name: String,
    /// Where it connected from.
    pub address: String,
    pub at: SystemTime,
    /// How it lists this device, as its greeting said (`None`: not said).
    pub said: Option<Role>,
}

/// The person's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Add it to the list, as one of this person's own devices (it takes
    /// what to sync as chosen on the page) or as someone else's (nothing is
    /// shared with it until a playlist is ticked). Chosen once, here.
    Accept(Role),
    /// Never ask about it again (until unrejected).
    Reject,
    /// Not now: not asked again while Fades runs.
    Ignore,
}

/// The requests waiting for an answer, and the devices set aside for now.
#[derive(Debug, Clone, Default)]
pub(crate) struct Requests {
    waiting: Vec<Request>,
    ignored: BTreeSet<DeviceId>,
}

impl Requests {
    /// A device asked. `true` when it is a new question; a device listed,
    /// rejected, set aside, already waiting (its name and address are
    /// refreshed), this device itself, or one past [`MAX_WAITING`] is not.
    pub fn heard(&mut self, request: Request, settings: &SyncSettings, own: DeviceId) -> bool {
        if request.id == own || settings.knows(request.id) || self.ignored.contains(&request.id) {
            return false;
        }
        let request = Request {
            name: clean_name(&request.name),
            ..request
        };
        if let Some(slot) = self.waiting.iter_mut().find(|r| r.id == request.id) {
            if !request.name.is_empty() {
                slot.name = request.name;
            }
            slot.address = request.address;
            if request.said.is_some() {
                slot.said = request.said;
            }
            return false;
        }
        if self.waiting.len() >= MAX_WAITING {
            return false;
        }
        self.waiting.push(request);
        true
    }

    /// The question to show now: the oldest request.
    pub fn first(&self) -> Option<&Request> {
        self.waiting.first()
    }

    /// Every waiting request, oldest first (the page shows each).
    pub fn waiting(&self) -> &[Request] {
        &self.waiting
    }

    /// The person answered about `id`: the request leaves the queue, and
    /// the settings to keep are returned for Accept and Reject (`Ok(None)`
    /// for Ignore or an unknown request; `Err` when the device cannot be
    /// added, for example this device itself).
    pub fn answer(
        &mut self,
        id: DeviceId,
        answer: Answer,
        settings: &SyncSettings,
        own: DeviceId,
    ) -> Result<Option<SyncSettings>, String> {
        let Some(at) = self.waiting.iter().position(|r| r.id == id) else {
            return Ok(None);
        };
        if let Answer::Accept(role) = answer
            && !super::roles::accept_choices(self.waiting[at].said).contains(&role)
        {
            return Err(
                "It lists this device as someone else's: accept it as someone else's.".to_owned(),
            );
        }
        let request = self.waiting.remove(at);
        match answer {
            Answer::Accept(role) => settings.with_role(role, id, &request.name, own).map(Some),
            Answer::Reject => Ok(Some(settings.with_refused(id, &request.name))),
            Answer::Ignore => {
                self.ignored.insert(id);
                Ok(None)
            }
        }
    }

    /// Drops the requests of devices the settings list or reject now (added
    /// by hand, or from another place).
    pub fn settle(&mut self, settings: &SyncSettings) {
        self.waiting.retain(|r| !settings.knows(r.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn asked(n: u8, name: &str) -> Request {
        Request {
            id: id(n),
            name: name.to_owned(),
            address: "192.168.1.9:50000".to_owned(),
            at: SystemTime::UNIX_EPOCH,
            said: None,
        }
    }

    #[test]
    fn a_device_is_asked_about_once_however_often_it_tries() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        assert!(r.heard(asked(2, "iPad\u{7}"), &s, id(1)));
        for _ in 0..50 {
            assert!(!r.heard(asked(2, "iPad again"), &s, id(1)), "no flood");
        }
        assert_eq!(r.waiting().len(), 1);
        assert_eq!(r.first().map(|q| q.name.as_str()), Some("iPad again"));
        assert!(!r.heard(asked(1, "me"), &s, id(1)), "never this device");
    }

    #[test]
    fn listed_rejected_and_set_aside_devices_are_not_asked_about() {
        let s = SyncSettings::default()
            .with_device(&id(2).to_string(), id(1))
            .expect("listed")
            .with_paused(&id(2).to_string(), true)
            .with_refused(id(3), "Stranger");
        let mut r = Requests::default();
        assert!(
            !r.heard(asked(2, "Listed"), &s, id(1)),
            "listed, even paused"
        );
        assert!(!r.heard(asked(3, "Stranger"), &s, id(1)), "rejected");
        assert!(r.heard(asked(4, "Laptop"), &s, id(1)));
        assert_eq!(r.answer(id(4), Answer::Ignore, &s, id(1)), Ok(None));
        assert!(!r.heard(asked(4, "Laptop"), &s, id(1)), "set aside for now");
        assert!(r.first().is_none());
    }

    #[test]
    fn many_strangers_fill_only_a_few_places() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        let new = (10..30)
            .filter(|n| r.heard(asked(*n, "x"), &s, id(1)))
            .count();
        assert_eq!(new, MAX_WAITING);
    }

    #[test]
    fn accept_lists_the_device_and_reject_remembers_it() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        r.heard(asked(2, "iPad"), &s, id(1));
        r.heard(asked(3, "Stranger"), &s, id(1));
        let accepted = r
            .answer(id(2), Answer::Accept(Role::Me), &s, id(1))
            .expect("ok")
            .expect("settings");
        assert_eq!(accepted.devices.len(), 1);
        assert_eq!(accepted.devices[0].name, "iPad");
        assert!(accepted.devices[0].scope.is_whole());
        let rejected = r
            .answer(id(3), Answer::Reject, &accepted, id(1))
            .expect("ok")
            .expect("settings");
        assert_eq!(rejected.refused.len(), 1);
        assert!(
            !r.heard(asked(3, "Stranger"), &rejected, id(1)),
            "not again"
        );
        assert!(r.first().is_none());
        assert_eq!(
            r.answer(id(9), Answer::Accept(Role::Me), &s, id(1)),
            Ok(None),
            "unknown"
        );
    }

    #[test]
    fn a_request_settled_elsewhere_leaves_the_queue() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        r.heard(asked(2, "iPad"), &s, id(1));
        let listed = s.with_device(&id(2).to_string(), id(1)).expect("listed");
        r.settle(&listed);
        assert!(r.first().is_none());
    }

    #[test]
    fn accept_as_someone_else_lists_a_guest_with_nothing_shared() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        r.heard(asked(2, "Sam's Mac"), &s, id(1));
        let next = r
            .answer(id(2), Answer::Accept(Role::Someone), &s, id(1))
            .expect("ok")
            .expect("settings");
        assert!(next.devices.is_empty(), "not one of my own devices");
        assert_eq!(next.guests.len(), 1);
        assert_eq!(next.guests[0].name, "Sam's Mac");
        assert_eq!(next.guests[0].shares.len(), 0);
        assert!(next.knows(id(2)));
        assert!(!r.heard(asked(2, "again"), &next, id(1)), "not asked twice");
    }

    #[test]
    fn accept_as_me_is_what_it_always_was() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        r.heard(asked(2, "iPad"), &s, id(1));
        let next = r
            .answer(id(2), Answer::Accept(Role::Me), &s, id(1))
            .expect("ok")
            .expect("settings");
        let before = s.with_accepted(id(2), "iPad", id(1)).expect("accepted");
        assert_eq!(next, before, "the same settings, field for field");
        assert_eq!(next.guests.len(), 0);
    }

    #[test]
    fn a_device_that_lists_this_one_as_someone_elses_is_not_accepted_as_my_own() {
        let s = SyncSettings::default();
        let mut r = Requests::default();
        r.heard(asked(2, "Salim"), &s, id(1));
        let said = Request {
            said: Some(Role::Someone),
            ..asked(2, "Salim")
        };
        assert!(!r.heard(said, &s, id(1)), "the same question, refreshed");
        assert_eq!(r.first().and_then(|q| q.said), Some(Role::Someone));
        assert!(
            r.answer(id(2), Answer::Accept(Role::Me), &s, id(1))
                .is_err()
        );
        assert!(r.first().is_some(), "still waiting for an answer");
        let next = r
            .answer(id(2), Answer::Accept(Role::Someone), &s, id(1))
            .expect("ok")
            .expect("settings");
        assert!(next.devices.is_empty() && next.guests.len() == 1);
    }
}

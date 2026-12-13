//! Both sides of a pairing pick a role for each other (see `guests::Role`),
//! and each tells the other the one it picked when it connects (the
//! greeting carries it). The rules, without the network or the screen:
//!
//! - The roles agree when both sides picked the same, or the other side has
//!   not said (an earlier version, or not connected yet).
//! - They differ when one side lists the other as its own device and the
//!   other lists it as someone else's. One of own devices whose other side
//!   says "someone else's" is then treated as someone else's here
//!   ([`SyncSettings::agreed`]): nothing of the library, the settings or the
//!   music goes to it or comes from it, only playlists it shares are offered
//!   (asked about on arrival). The card says so, with a button that makes it
//!   someone else's here too ([`SyncSettings::with_role_matched`]).
//! - A device asking to connect that lists this one as someone else's can
//!   only be accepted as someone else's ([`accept_choices`]).

use std::borrow::Cow;

use super::guests::{Guest, Role};
use super::settings::{SyncDevice, SyncSettings};

/// Whether the roles differ: this side picked `here`, the other side said
/// `there`.
pub(crate) fn differ(here: Role, there: Option<Role>) -> bool {
    there.is_some_and(|t| t != here)
}

/// The roles a device asking to connect may be accepted in, given what it
/// said of this one: never as one of own devices when it says someone
/// else's.
pub(crate) fn accept_choices(said: Option<Role>) -> &'static [Role] {
    match said {
        Some(Role::Someone) => &[Role::Someone],
        _ => &[Role::Me, Role::Someone],
    }
}

impl SyncDevice {
    /// The other device lists this one as someone else's.
    pub(crate) fn roles_differ(&self) -> bool {
        differ(Role::Me, self.peer_role)
    }
}

impl Guest {
    /// The other device lists this one as its own.
    pub(crate) fn roles_differ(&self) -> bool {
        differ(Role::Someone, self.peer_role)
    }
}

/// The guest one of own devices is treated as, or turned into: the same
/// name, address and pause, nothing shared, nothing accepted.
fn as_guest(d: &SyncDevice) -> Guest {
    Guest {
        id: d.id.clone(),
        name: d.name.clone(),
        learned: d.learned,
        paused: d.paused,
        address: d.address.clone(),
        peer_role: d.peer_role,
        ..Guest::default()
    }
}

impl SyncSettings {
    /// The role this side picked for device `id`, when the other side says
    /// another one; `None` when they agree, the other side has not said, or
    /// `id` is not listed.
    pub(crate) fn roles_differ(&self, id: &str) -> Option<Role> {
        if self.devices.iter().any(|d| d.id == id && d.roles_differ()) {
            return Some(Role::Me);
        }
        self.listed_guests()
            .any(|g| g.id == id && g.roles_differ())
            .then_some(Role::Someone)
    }

    /// The settings as they are followed: one of own devices whose other
    /// side lists this one as someone else's is someone else's (nothing
    /// shared with it). Borrowed when no roles differ.
    pub(crate) fn agreed(&self) -> Cow<'_, Self> {
        if !self.devices.iter().any(SyncDevice::roles_differ) {
            return Cow::Borrowed(self);
        }
        let mut next = self.clone();
        let (differ, agree): (Vec<SyncDevice>, Vec<SyncDevice>) =
            next.devices.into_iter().partition(SyncDevice::roles_differ);
        next.devices = agree;
        next.guests.extend(differ.iter().map(as_guest));
        Cow::Owned(next)
    }

    /// The settings with own device `id` made someone else's, to agree
    /// with the other side (nothing shared with it until playlists are
    /// ticked); unchanged when it is not one of own devices.
    pub(crate) fn with_role_matched(&self, id: &str) -> Self {
        let Some(at) = self.devices.iter().position(|d| d.id == id) else {
            return self.clone();
        };
        let mut next = self.clone();
        let device = next.devices.remove(at);
        next.guests.retain(|g| g.id != id);
        next.guests.push(as_guest(&device));
        next
    }

    /// The settings with how each connected device lists this one, as
    /// `heard` says it (`None`: not heard); `None` when nothing changes. The
    /// app puts them in, so they are saved.
    pub(crate) fn with_peer_roles(&self, heard: impl Fn(&str) -> Option<Role>) -> Option<Self> {
        let mut next = self.clone();
        for d in &mut next.devices {
            if let Some(role) = heard(&d.id) {
                d.peer_role = Some(role);
            }
        }
        for g in &mut next.guests {
            if let Some(role) = heard(&g.id) {
                g.peer_role = Some(role);
            }
        }
        (next != *self).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use fades_bep::DeviceId;

    use super::*;
    use crate::sync_host::settings::Music;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// This device lists device 2 as its own, with what to sync chosen.
    fn mine() -> SyncSettings {
        SyncSettings::default()
            .with_device(&id(2).to_string(), id(1))
            .expect("added")
            .with_music(Music::All)
    }

    fn said(role: Role) -> impl Fn(&str) -> Option<Role> {
        move |d| (d == id(2).to_string()).then_some(role)
    }

    #[test]
    fn roles_differ_only_when_both_sides_said_and_disagree() {
        assert!(!differ(Role::Me, None), "not said: agree");
        assert!(!differ(Role::Me, Some(Role::Me)));
        assert!(!differ(Role::Someone, Some(Role::Someone)));
        assert!(differ(Role::Me, Some(Role::Someone)));
        assert!(differ(Role::Someone, Some(Role::Me)));
    }

    #[test]
    fn a_device_that_says_someone_else_can_only_be_accepted_so() {
        assert_eq!(accept_choices(Some(Role::Someone)), [Role::Someone]);
        assert_eq!(accept_choices(Some(Role::Me)), [Role::Me, Role::Someone]);
        assert_eq!(accept_choices(None), [Role::Me, Role::Someone]);
    }

    #[test]
    fn an_own_device_that_says_someone_else_gets_nothing_of_the_library() {
        let s = mine();
        assert_eq!(s.active().len(), 1);
        assert!(matches!(s.agreed(), Cow::Borrowed(_)), "nothing said yet");
        let heard = s.with_peer_roles(said(Role::Someone)).expect("heard");
        assert_eq!(heard.roles_differ(&id(2).to_string()), Some(Role::Me));
        assert!(heard.with_peer_roles(said(Role::Someone)).is_none(), "once");
        let agreed = heard.agreed();
        assert!(agreed.devices.is_empty(), "not one of own devices");
        assert!(agreed.active().is_empty() && agreed.takes().is_empty());
        assert_eq!(agreed.guests.len(), 1);
        assert!(agreed.guests[0].shares.is_empty(), "nothing shared");
        assert!(agreed.sharing().is_empty(), "nothing offered to it");
        // Its offers are read like any guest's.
        assert_eq!(super::super::guest_folders::hosts(&agreed), [id(2)]);
        // Saying "my own" again, it is one of own devices as before.
        let back = heard.with_peer_roles(said(Role::Me)).expect("heard");
        assert_eq!(back.roles_differ(&id(2).to_string()), None);
        assert_eq!(back.agreed().active().len(), 1);
    }

    #[test]
    fn making_it_someone_elses_keeps_its_name_and_ends_the_difference() {
        let s = mine()
            .with_name(&id(2).to_string(), "Laptop")
            .with_peer_roles(said(Role::Someone))
            .expect("heard");
        let two = id(2).to_string();
        let fixed = s.with_role_matched(&two);
        assert!(fixed.devices.is_empty(), "no longer one of own devices");
        assert_eq!(fixed.guests.len(), 1);
        assert_eq!(fixed.guests[0].name, "Laptop");
        assert_eq!(fixed.guests[0].peer_role, Some(Role::Someone));
        assert_eq!(fixed.roles_differ(&two), None);
        assert_eq!(fixed.with_role_matched(&two), fixed, "only own devices");
    }

    #[test]
    fn a_guest_whose_side_says_my_own_shows_the_difference_and_stays_a_guest() {
        let s = SyncSettings::default()
            .with_guest_accepted(id(2), "Sam", id(1))
            .expect("guest")
            .with_peer_roles(said(Role::Me))
            .expect("heard");
        assert_eq!(s.roles_differ(&id(2).to_string()), Some(Role::Someone));
        assert!(matches!(s.agreed(), Cow::Borrowed(_)), "already safe");
    }

    #[test]
    fn answering_a_share_of_a_device_whose_roles_differ_makes_it_someone_elses() {
        let two = id(2).to_string();
        let s = mine().with_peer_roles(said(Role::Someone)).expect("heard");
        let answered = s.with_answer(&two, "vari", 7, true);
        assert!(answered.devices.is_empty(), "someone else's now");
        assert_eq!(answered.guests[0].answers.len(), 1);
        assert!(answered.guests[0].answers[0].accepted);
        // One that agrees is not touched by an answer.
        let agreeing = mine().with_answer(&two, "vari", 7, true);
        assert_eq!(agreeing, mine());
    }

    #[test]
    fn old_settings_read_with_the_other_side_not_known() {
        let old = format!(
            r#"{{"devices":[{{"id":"{}"}}],"guests":[{{"id":"{}"}}]}}"#,
            id(2),
            id(3)
        );
        let s: SyncSettings = serde_json::from_str(&old).expect("old");
        assert_eq!(s.devices[0].peer_role, None, "not known, never own");
        assert_eq!(s.guests[0].peer_role, None);
        let saved = serde_json::to_string(&s).expect("save");
        assert!(!saved.contains("peer_role"), "nothing new written: {saved}");
        let odd = format!(
            r#"{{"devices":[{{"id":"{}","peer_role":"boss"}}],"guests":[{{"id":"{}","peer_role":7}}]}}"#,
            id(2),
            id(3)
        );
        let s: SyncSettings = serde_json::from_str(&odd).expect("tolerant");
        assert_eq!(
            (s.devices[0].peer_role, s.guests[0].peer_role),
            (None, None)
        );
        let known = mine().with_peer_roles(said(Role::Someone)).expect("heard");
        let back: SyncSettings =
            serde_json::from_str(&serde_json::to_string(&known).expect("save")).expect("read");
        assert_eq!(back, known);
    }
}

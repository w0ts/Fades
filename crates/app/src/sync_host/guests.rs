//! Someone else's devices: a device that is not one of this person's own.
//! It lives in its own list (`SyncSettings::guests`), never among
//! `SyncSettings::devices`, so every rule about the person's own devices
//! (what they take, what they are offered, the Music choice) stays exactly
//! as it was and can never reach a guest by accident. An older Fades that
//! reads and saves the file again does not know the list: it does not
//! connect to a guest (safe) and the guests are lost on that save.
//!
//! A guest gets nothing until a playlist is ticked for it, and then only
//! that playlist with its tracks (see `syncdata::share_export`). The role is
//! chosen when the device is added or accepted. Each side tells the other
//! the role it picked (see `roles`): one of own devices whose other side
//! says "someone else's" is treated as someone else's, and can be switched
//! to it from its card.

use fades_bep::DeviceId;
use serde::{Deserialize, Deserializer, Serialize};

use super::settings::{SyncSettings, clean_name};

/// Which kind of device a new one is, chosen when it is added or accepted
/// (never by default: the person picks it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// One of this person's own devices: the library is shared both ways.
    Me,
    /// Someone else's: only the ticked playlists, one way.
    Someone,
}

impl Role {
    /// What choosing it means, wherever the choice is offered.
    pub(crate) fn explains(self) -> &'static str {
        match self {
            Self::Me => "It syncs with this one what you chose under What to sync.",
            Self::Someone => "It gets nothing until you tick the playlists to share with it.",
        }
    }

    /// The word kept in the settings and told to the other device.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Me => "me",
            Self::Someone => "someone",
        }
    }

    /// The role a word names; any other word (empty, a later version's)
    /// names none.
    pub(crate) fn from_word(word: &str) -> Option<Self> {
        match word {
            "me" => Some(Self::Me),
            "someone" => Some(Self::Someone),
            _ => None,
        }
    }
}

impl Serialize for Role {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.word())
    }
}

/// How the other device lists this one, as kept: anything unreadable reads
/// as not known (never as one of its own).
pub(crate) fn readable_role<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Role>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_str().and_then(Role::from_word))
}

/// What a guest may do with a shared playlist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Access {
    /// It listens and uses the playlist; nothing it does comes back.
    #[default]
    Read,
    /// Also changes it: adds, removes and reorders its tracks, and its name
    /// and notes.
    ReadWrite,
}

impl Serialize for Access {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_text())
    }
}

/// An access level a later version wrote reads as the narrowest.
impl<'de> Deserialize<'de> for Access {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(match value.as_str() {
            Some("read_write") => Self::ReadWrite,
            _ => Self::Read,
        })
    }
}

impl Access {
    /// The text kept in the settings and in the share's manifest.
    pub fn as_text(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::ReadWrite => "read_write",
        }
    }
}

/// One playlist (or folder, with all under it) shared with a guest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Share {
    /// Its sync identity: the key it has on every device.
    pub list: String,
    pub access: Access,
    /// When it was ticked: shared anew after an untick, it is asked about
    /// again by the other side (0: ticked by an earlier version).
    pub since: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The person's answer about one thing a guest shares with this device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answered {
    /// The key the list has at the host.
    pub list: String,
    /// The `Share::since` that was answered.
    pub since: u64,
    /// Declined unless it reads as accepted.
    pub accepted: bool,
}

/// What a guest has been told so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Told {
    /// Nothing was ever shared with it.
    #[default]
    Nothing,
    /// Something was shared with it at some time: with nothing ticked now
    /// it is still told so (an empty cut), and asks its person once.
    Shared,
    /// Removed by the person: no longer listed, kept only until it has been
    /// told that nothing is shared any more.
    Leaving,
}

impl Serialize for Told {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Nothing => "nothing",
            Self::Shared => "shared",
            Self::Leaving => "leaving",
        })
    }
}

/// A value a later version wrote reads as nothing told.
impl<'de> Deserialize<'de> for Told {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(match value.as_str() {
            Some("shared") => Self::Shared,
            Some("leaving") => Self::Leaving,
            _ => Self::Nothing,
        })
    }
}

/// How much of a guest's share is fetched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fetched {
    /// Only the list of what it offers.
    #[default]
    Offer,
    /// All of it: something was accepted at some time (what it stops sharing
    /// has to show from then on).
    All,
}

impl Serialize for Fetched {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Offer => "offer",
            Self::All => "all",
        })
    }
}

/// A value a later version wrote reads as the narrower.
impl<'de> Deserialize<'de> for Fetched {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(match value.as_str() {
            Some("all") => Self::All,
            _ => Self::Offer,
        })
    }
}

/// A device of someone else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guest {
    /// The device ID as text (the canonical form).
    pub id: String,
    /// The name shown (as `SyncDevice::name`).
    pub name: String,
    pub learned: bool,
    /// Paused: not connected, nothing shared, kept in the list.
    pub paused: bool,
    pub address: String,
    /// What is shared with it. Nothing, to begin with.
    #[serde(deserialize_with = "readable_shares")]
    pub shares: Vec<Share>,
    /// An earlier version's switch "receive their playlists". Read only to
    /// count what it shares now as accepted (see `offers::reconciled`).
    pub takes_shares: bool,
    /// What the person answered about what it shares with this device.
    #[serde(deserialize_with = "readable_answers")]
    pub answers: Vec<Answered>,
    /// How much of what it shares is fetched.
    pub fetched: Fetched,
    /// What it has been told so far.
    pub told: Told,
    /// How it lists this device, as it said when it connected (`None`: not
    /// known yet, or an earlier version).
    #[serde(
        deserialize_with = "readable_role",
        skip_serializing_if = "Option::is_none"
    )]
    pub peer_role: Option<Role>,
    /// The collection its music goes into here: the last one picked when
    /// something of it was accepted; empty: not picked yet.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub collection: String,
}

impl Guest {
    /// Whether the node connects to it: not paused.
    pub(crate) fn connects(&self) -> bool {
        !self.paused
    }

    /// Removed, and only kept until it has been told.
    pub(super) fn leaving(&self) -> bool {
        self.told == Told::Leaving
    }

    /// Whether it has something to be told: ticked playlists, or that
    /// there are none any more.
    fn has_cut(&self) -> bool {
        !self.shares.is_empty() || self.told != Told::Nothing
    }

    /// What is left of a removed guest: the notice that nothing is shared,
    /// or `None` when it was never shared anything.
    pub(super) fn removed(&self) -> Option<Self> {
        (self.has_cut() && !self.leaving()).then(|| Self {
            shares: Vec::new(),
            takes_shares: false,
            answers: Vec::new(),
            fetched: Fetched::Offer,
            paused: false,
            told: Told::Leaving,
            ..self.clone()
        })
    }
}

impl SyncSettings {
    /// The guests in the list (not the removed ones still being told).
    pub(crate) fn listed_guests(&self) -> impl Iterator<Item = &Guest> {
        self.guests.iter().filter(|g| !g.leaving())
    }

    /// Drops what is left of a removed device that is being added again,
    /// and says whether it had been told of a share.
    pub(super) fn forget_leaving(&mut self, id: DeviceId) -> bool {
        let before = self.guests.len();
        self.guests
            .retain(|g| !(g.leaving() && DeviceId::parse(&g.id).ok() == Some(id)));
        self.guests.len() != before
    }
}

/// The shares that read; an unreadable or empty entry is passed over (never
/// widened).
fn readable_shares<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Share>, D::Error> {
    let entries = Vec::<serde_json::Value>::deserialize(d)?;
    let mut out: Vec<Share> = Vec::new();
    for share in entries
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Share>(v).ok())
        .filter(|s| !s.list.is_empty())
    {
        if !out.iter().any(|o| o.list == share.list) {
            out.push(share);
        }
    }
    Ok(out)
}

/// The answers that read; an unreadable entry is passed over (and asked
/// again).
fn readable_answers<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Answered>, D::Error> {
    let entries = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(entries
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Answered>(v).ok())
        .filter(|a| !a.list.is_empty())
        .collect())
}

/// The guests that read; an unreadable entry is passed over.
pub(super) fn readable_guests<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Guest>, D::Error> {
    let entries = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(entries
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Guest>(v).ok())
        .filter(|g| DeviceId::parse(&g.id).is_ok())
        .collect())
}

impl SyncSettings {
    /// The settings with device `id` listed in `role`: the one way a new
    /// device gets its role, whether it asked to connect or was added here
    /// (`name` is then empty, until it announces one).
    pub(crate) fn with_role(
        &self,
        role: Role,
        id: DeviceId,
        name: &str,
        own: DeviceId,
    ) -> Result<Self, String> {
        match role {
            Role::Me => self.with_accepted(id, name, own),
            Role::Someone => self.with_guest_accepted(id, name, own),
        }
    }

    /// The settings with a device listed as someone else's: with the name
    /// it gave itself, no longer rejected, and nothing shared with it yet.
    pub(crate) fn with_guest_accepted(
        &self,
        id: DeviceId,
        name: &str,
        own: DeviceId,
    ) -> Result<Self, String> {
        // The same checks as for an own device (itself, already listed).
        self.with_device(&id.to_string(), own)?;
        let mut next = self.clone();
        let told = if next.forget_leaving(id) {
            Told::Shared
        } else {
            Told::Nothing
        };
        next.refused
            .retain(|r| DeviceId::parse(&r.id).ok() != Some(id));
        let name = clean_name(name);
        next.guests.push(Guest {
            id: id.to_string(),
            learned: !name.is_empty(),
            name,
            told,
            ..Guest::default()
        });
        Ok(next)
    }

    /// The settings with the playlist `list` shared with guest `id`, Read
    /// only (nothing changes when it is shared already).
    pub(crate) fn with_share(&self, id: &str, list: &str) -> Self {
        let mut next = self.clone();
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            if !list.is_empty() && !g.shares.iter().any(|s| s.list == list) {
                g.shares.push(Share {
                    list: list.to_owned(),
                    access: Access::Read,
                    since: now_ms(),
                });
                g.told = Told::Shared;
            }
        }
        next
    }

    /// The settings with the access of a playlist already shared with guest
    /// `id` set.
    pub(crate) fn with_access(&self, id: &str, list: &str, access: Access) -> Self {
        let mut next = self.clone();
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            for share in g.shares.iter_mut().filter(|s| s.list == list) {
                share.access = access;
            }
        }
        next
    }

    /// The settings with the playlist `list` no longer shared with guest
    /// `id`.
    pub(crate) fn without_share(&self, id: &str, list: &str) -> Self {
        let mut next = self.clone();
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            if !g.shares.is_empty() {
                g.told = Told::Shared;
            }
            g.shares.retain(|s| s.list != list);
        }
        next
    }

    /// The settings with the person's answer about the list `list` that
    /// guest `id` shares with this device (shared at `since`). One of own
    /// devices that lists this one as someone else's is made someone else's
    /// here first: its shares are answered like any guest's.
    pub(crate) fn with_answer(&self, id: &str, list: &str, since: u64, accepted: bool) -> Self {
        let mut next = if self.roles_differ(id) == Some(Role::Me) {
            self.with_role_matched(id)
        } else {
            self.clone()
        };
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            g.answers.retain(|a| a.list != list);
            g.answers.push(Answered {
                list: list.to_owned(),
                since,
                accepted,
            });
            if accepted {
                g.fetched = Fetched::All;
            }
        }
        next
    }

    /// The guests that are offered something now: not switched off, not
    /// paused, with a valid ID and a playlist shared at some time (with none
    /// ticked now the cut is empty, which tells them so).
    pub(crate) fn sharing(&self) -> Vec<(DeviceId, &Guest)> {
        if self.off {
            return Vec::new();
        }
        self.guests
            .iter()
            .filter(|g| g.connects() && g.has_cut())
            .filter_map(|g| Some((DeviceId::parse(&g.id).ok()?, g)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    #[test]
    fn old_settings_have_no_guests_and_every_device_is_my_own() {
        let me = id(1);
        let old = format!(
            r#"{{"devices":[{{"id":"{}","name":"Mac","scope":{{"kind":"whole"}}}}],"discoverable":true}}"#,
            id(2)
        );
        let s: SyncSettings = serde_json::from_str(&old).expect("old settings");
        assert_eq!(s.guests.len(), 0);
        assert_eq!(s.devices.len(), 1);
        assert!(s.with_device(&id(3).to_string(), me).is_ok());
        // Saved again, nothing of the guests shows until there are some.
        let back: SyncSettings =
            serde_json::from_str(&serde_json::to_string(&s).expect("save")).expect("read");
        assert_eq!(back, s);
    }

    #[test]
    fn guests_round_trip_and_an_unreadable_access_reads_read_only() {
        let s = SyncSettings::default()
            .with_guest_accepted(id(2), "Sam", id(1))
            .expect("guest")
            .with_share(&id(2).to_string(), "list-a")
            .with_share(&id(2).to_string(), "list-b");
        let back: SyncSettings =
            serde_json::from_str(&serde_json::to_string(&s).expect("save")).expect("read");
        assert_eq!(back, s);
        // Read and write is stored as it is, though nothing offers it yet.
        let rw = r#"{"list":"x","access":"read_write"}"#;
        let share: Share = serde_json::from_str(rw).expect("share");
        assert_eq!(share.access, Access::ReadWrite);
        assert_eq!(
            serde_json::to_string(&share).expect("save"),
            r#"{"list":"x","access":"read_write","since":0}"#
        );
        let odd = format!(
            r#"{{"guests":[{{"id":"{}","shares":[{{"list":"a","access":"owner_only_later"}},{{"list":"a"}},{{"list":""}},5,{{"list":"b","access":7}}]}},{{"id":"not an id"}},3]}}"#,
            id(2)
        );
        let read: SyncSettings = serde_json::from_str(&odd).expect("tolerant");
        assert_eq!(read.guests.len(), 1, "an unreadable guest is passed over");
        let shares = &read.guests[0].shares;
        assert_eq!(
            shares,
            &[
                Share {
                    list: "a".into(),
                    access: Access::Read,
                    since: 0
                },
                Share {
                    list: "b".into(),
                    access: Access::Read,
                    since: 0
                }
            ],
            "unknown access reads as Read only, empty and double entries go"
        );
    }

    #[test]
    fn a_guest_is_not_among_the_devices_an_old_reader_sees() {
        let s = SyncSettings::default()
            .with_guest_accepted(id(2), "Sam", id(1))
            .expect("guest");
        assert!(s.devices.is_empty(), "no own device: nothing is shared");
        assert_eq!(s.active().len(), 0);
        assert!(s.takes().is_empty());
        // An older version reads the file with the key it knows only.
        let value: serde_json::Value = serde_json::to_value(&s).expect("value");
        let mut old = value;
        old.as_object_mut().expect("object").remove("guests");
        let read: SyncSettings = serde_json::from_value(old).expect("old reader");
        assert!(read.guests.is_empty() && read.devices.is_empty());
    }

    #[test]
    fn a_removed_guest_leaves_the_list_but_is_still_told_once() {
        let two = id(2).to_string();
        let fresh = SyncSettings::default()
            .with_guest_accepted(id(2), "Sam", id(1))
            .expect("guest");
        assert!(
            fresh.without_device(&two).guests.is_empty(),
            "nothing was ever shared: nothing to say"
        );
        let shared = fresh.with_share(&two, "x").with_answer(&two, "y", 1, true);
        let removed = shared.with_paused(&two, true).without_device(&two);
        assert_eq!(removed.listed_guests().count(), 0);
        assert!(!removed.knows(id(2)));
        let left = &removed.guests[0];
        assert!(left.leaving() && left.shares.is_empty());
        assert_eq!(left.fetched, Fetched::Offer);
        assert!(left.answers.is_empty() && !left.takes_shares);
        assert_eq!(removed.sharing().len(), 1, "the empty cut is offered");
        let back = removed
            .with_guest_accepted(id(2), "Sam", id(1))
            .expect("again");
        assert_eq!(back.guests.len(), 1);
        assert_eq!(back.guests[0].told, Told::Shared);
        let mine = removed.with_device(&two, id(1)).expect("as my own");
        assert!(mine.guests.is_empty() && mine.devices.len() == 1);
        let read: SyncSettings =
            serde_json::from_str(&serde_json::to_string(&removed).expect("save")).expect("read");
        assert_eq!(read, removed);
    }

    #[test]
    fn answers_round_trip_and_an_unreadable_one_never_reads_as_accepted() {
        let two = id(2).to_string();
        let s = SyncSettings::default()
            .with_guest_accepted(id(2), "Sam", id(1))
            .expect("guest")
            .with_answer(&two, "a", 5, false);
        assert_eq!(s.guests[0].fetched, Fetched::Offer, "declined");
        let s = s
            .with_answer(&two, "a", 5, true)
            .with_answer(&two, "b", 6, false);
        assert_eq!(s.guests[0].fetched, Fetched::All);
        assert_eq!(s.guests[0].answers.len(), 2, "one answer per list");
        let back: SyncSettings =
            serde_json::from_str(&serde_json::to_string(&s).expect("save")).expect("read");
        assert_eq!(back, s);
        let odd = format!(
            r#"{{"guests":[{{"id":"{two}","takes_shares":true,"answers":[{{"list":"a"}},{{"list":""}},7,{{"list":"b","accepted":"yes"}}]}}]}}"#
        );
        let read: SyncSettings = serde_json::from_str(&odd).expect("tolerant");
        assert!(read.guests[0].takes_shares, "the old switch is still read");
        assert_eq!(read.guests[0].answers.len(), 1);
        assert!(!read.guests[0].answers[0].accepted);
    }

    #[test]
    fn a_device_added_by_hand_is_listed_in_the_chosen_role() {
        let two = id(2).to_string();
        let s = SyncSettings::default().with_refused(id(2), "Sam");
        let mine = s.with_role(Role::Me, id(2), "", id(1)).expect("me");
        let by_id = s.with_device(&two, id(1)).expect("as before");
        assert_eq!(mine.devices, by_id.devices, "my own: as it always was");
        assert!(mine.guests.is_empty() && mine.refused.is_empty());
        let theirs = s.with_role(Role::Someone, id(2), "", id(1)).expect("guest");
        assert!(theirs.devices.is_empty() && theirs.refused.is_empty());
        assert!(theirs.sharing().is_empty(), "nothing until ticked");
        assert!(theirs.guests[0].connects(), "connected, so it can accept");
        let named = theirs.with_learned_names(|_| Some("Sam")).expect("learned");
        assert_eq!(named.guests[0].name, "Sam");
        for listed in [mine, theirs] {
            for role in [Role::Me, Role::Someone] {
                assert!(listed.with_role(role, id(2), "", id(1)).is_err(), "once");
            }
        }
    }

    #[test]
    fn a_guest_starts_with_nothing_shared_and_is_known() {
        let s = SyncSettings::default()
            .with_guest_accepted(id(2), "Sam\n", id(1))
            .expect("guest");
        assert_eq!(s.guests[0].name, "Sam");
        assert_eq!(s.guests[0].shares.len(), 0);
        assert!(s.knows(id(2)), "never asked about again");
        assert!(s.sharing().is_empty(), "nothing ticked: nothing offered");
        assert!(s.with_guest_accepted(id(2), "", id(1)).is_err(), "twice");
        assert!(s.with_device(&id(2).to_string(), id(1)).is_err(), "as own");
        assert!(
            s.with_guest_accepted(id(1), "", id(1)).is_err(),
            "not this device"
        );
        let shared = s.with_share(&id(2).to_string(), "x");
        assert_eq!(shared.sharing().len(), 1);
        assert_eq!(
            shared.with_paused(&id(2).to_string(), true).sharing().len(),
            0
        );
        assert_eq!(shared.with_off(true).sharing().len(), 0);
        let none = shared.without_share(&id(2).to_string(), "x");
        assert_eq!(
            none.sharing().len(),
            1,
            "unticked: still told that nothing is shared"
        );
        assert_eq!(
            shared.with_share(&id(2).to_string(), "x"),
            shared,
            "ticking twice changes nothing"
        );
    }
}

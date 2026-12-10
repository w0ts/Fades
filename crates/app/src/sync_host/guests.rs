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
//! chosen once, when the device is accepted; it is not switched later (the
//! device is removed and added again to change it).

use fades_bep::DeviceId;
use serde::{Deserialize, Deserializer, Serialize};

use super::settings::{SyncSettings, clean_name};

/// Which kind of device a new one is, chosen when it is accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// One of this person's own devices: the library is shared both ways.
    Me,
    /// Someone else's: only the ticked playlists, one way.
    Someone,
}

/// What a guest may do with a shared playlist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Access {
    /// It listens and uses the playlist; nothing it does comes back.
    #[default]
    Read,
    /// Also changes it (a later stage: stored, not offered, not applied).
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
    /// Take the playlists it shares with this device (off to begin with:
    /// nothing is taken from someone else's device unless this is ticked).
    pub takes_shares: bool,
}

impl Guest {
    /// Whether the node connects to it: listed and not paused.
    pub(crate) fn connects(&self) -> bool {
        !self.paused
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
    /// The settings with a device that asked to connect accepted as someone
    /// else's: listed with the name it gave itself, no longer rejected,
    /// and nothing shared with it yet.
    pub(crate) fn with_guest_accepted(
        &self,
        id: DeviceId,
        name: &str,
        own: DeviceId,
    ) -> Result<Self, String> {
        // The same checks as for an own device (itself, already listed).
        self.with_device(&id.to_string(), own)?;
        let mut next = self.clone();
        next.refused
            .retain(|r| DeviceId::parse(&r.id).ok() != Some(id));
        let name = clean_name(name);
        next.guests.push(Guest {
            id: id.to_string(),
            learned: !name.is_empty(),
            name,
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
                });
            }
        }
        next
    }

    /// The settings with the playlist `list` no longer shared with guest
    /// `id`.
    pub(crate) fn without_share(&self, id: &str, list: &str) -> Self {
        let mut next = self.clone();
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            g.shares.retain(|s| s.list != list);
        }
        next
    }

    /// The settings with taking the playlists guest `id` shares with this
    /// device switched on or off.
    pub(crate) fn with_takes_shares(&self, id: &str, takes: bool) -> Self {
        let mut next = self.clone();
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            g.takes_shares = takes;
        }
        next
    }

    /// The guests that are offered something now: not switched off, not
    /// paused, with a valid ID and at least one playlist shared.
    pub(crate) fn sharing(&self) -> Vec<(DeviceId, &Guest)> {
        if self.off {
            return Vec::new();
        }
        self.guests
            .iter()
            .filter(|g| g.connects() && !g.shares.is_empty())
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
            r#"{"list":"x","access":"read_write"}"#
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
                    access: Access::Read
                },
                Share {
                    list: "b".into(),
                    access: Access::Read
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
        assert_eq!(none.sharing().len(), 0);
        assert_eq!(
            shared.with_share(&id(2).to_string(), "x"),
            shared,
            "ticking twice changes nothing"
        );
    }
}

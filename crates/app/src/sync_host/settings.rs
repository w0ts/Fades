//! What Fades Sync keeps in the settings file, and the rules about it that
//! need no network: adding a device by its ID, which folders are shared,
//! which network features run. The identity (the key) is kept apart, in a
//! private file of the sync folder (`sync_host::Paths::identity`).

use std::collections::BTreeSet;

use fades_bep::DeviceId;
use fades_syncdata::{Scope, Switches};
use serde::{Deserialize, Serialize};

/// One of this person's own devices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncDevice {
    /// The device ID as text (the canonical form).
    pub id: String,
    /// The name shown: the one the person gave it, or the one the device
    /// announced when it connected; empty: neither yet.
    pub name: String,
    /// `name` was learned from the device (it announces its own name when
    /// it connects) and a later announcement may replace it. False for a
    /// name the person typed or renamed to, which nothing overwrites; also
    /// false in earlier settings, whose names were all typed.
    pub learned: bool,
    /// Paused: not connected, nothing exchanged, kept in the list.
    pub paused: bool,
    /// Where to reach it (`host`, `host:port`); empty: found by discovery
    /// and relays. Only a hint: it is tried first, and discovery and relays
    /// are still asked (see `sync_host::peer_of`).
    pub address: String,
    /// What this device gets from it: its whole library, or only some of
    /// its playlists and collections (with their tracks and audio files).
    /// Set from [`SyncSettings::music`] (the one choice for every device);
    /// the choice is made here and applied here, the other device makes its
    /// own choice of what it gets from this one.
    pub scope: Scope,
    /// Lists the person chose to remove here when the choice shrank.
    pub remove: BTreeSet<String>,
    /// Whether the audio files come with the records ("Music: None" leaves
    /// them).
    pub audio_files: AudioFiles,
    /// How it lists this device, as it said when it connected (`None`: not
    /// known yet, or an earlier version). When it says someone else's, it
    /// is treated as someone else's here too (see `roles`).
    #[serde(
        deserialize_with = "super::guests::readable_role",
        skip_serializing_if = "Option::is_none"
    )]
    pub peer_role: Option<super::guests::Role>,
    /// Earlier versions paired its collections with ones here by name. The
    /// collections are matched by identity now: what an earlier file holds
    /// is read and dropped, never used.
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "dropped_pairs"
    )]
    pub collections: Vec<Paired>,
    /// What this device and it share, both ways (see `given`). Each tick
    /// here is the pair's; the other device's copy is folded in when its
    /// summary arrives. What the version before shared with it (`shared`)
    /// is passed over: every pair starts empty.
    pub pair: fades_syncdata::pair::Pair,
    /// Whether what it offers (the collections it shares with this device)
    /// is added here by itself, into the default folder; `None`: as its
    /// role says (on for the own devices).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_offers: Option<bool>,
}

/// The name pairings of an earlier version, read and dropped.
fn dropped_pairs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Paired>, D::Error> {
    serde::de::IgnoredAny::deserialize(d)?;
    Ok(Vec::new())
}

/// A collection of another own device and the one here its music went into
/// (earlier versions; kept so their files read).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paired {
    /// Its name on the other device.
    pub theirs: String,
    /// The name of the collection here.
    pub ours: String,
}

/// Whether the audio files of what this device gets come with the records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFiles {
    #[default]
    Taken,
    /// The records only. Also what a later version's unknown value reads
    /// as: never more than was chosen.
    #[serde(other)]
    Left,
}

/// What this device gets from every other one, chosen once for all of
/// them (the page's "Music" choice). The library records follow the
/// Library switch; this says which lists and which audio files come.
/// Saved as `{"kind": "none" | "all" | "some", ...}`, the picks of "some"
/// as a scope's (`collections`, `playlists`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Music {
    /// No list and no track: nothing of the other libraries, only the
    /// settings, mappings and kits that are switched on.
    NoAudio,
    /// Everything, with every audio file.
    All,
    /// The picked playlists and collections, their tracks and audio files.
    Picked(fades_syncdata::Parts),
}

impl Serialize for Music {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::NoAudio => serde_json::json!({ "kind": "none" }),
            Self::All => serde_json::json!({ "kind": "all" }),
            Self::Picked(p) => {
                let mut v = Scope::Parts(p.clone()).to_value();
                v["kind"] = "some".into();
                v
            }
        };
        value.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Music {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = serde_json::Value::deserialize(d)?;
        match value.get("kind").and_then(serde_json::Value::as_str) {
            Some("none") => Ok(Self::NoAudio),
            Some("all") => Ok(Self::All),
            Some("some") => {
                value["kind"] = "parts".into();
                match Scope::from_value(&value) {
                    Scope::Parts(p) if !p.unreadable => Ok(Self::Picked(p)),
                    _ => Err(serde::de::Error::custom("unreadable picks")),
                }
            }
            _ => Err(serde::de::Error::custom("unknown music choice")),
        }
    }
}

impl Music {
    /// The scope and the audio files each device is given.
    pub(crate) fn applied(&self) -> (Scope, AudioFiles) {
        match self {
            Self::NoAudio => (
                Scope::Parts(fades_syncdata::Parts::default()),
                AudioFiles::Left,
            ),
            Self::All => (Scope::Whole, AudioFiles::Taken),
            Self::Picked(p) => (Scope::Parts(p.clone()), AudioFiles::Taken),
        }
    }
}

/// The Music choice, or none (not chosen yet) when it cannot be read: a
/// later version's choice is asked again, never widened.
fn readable_music<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Music>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(d)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

impl SyncDevice {
    /// Whether the node connects to it: listed and not paused. Before the
    /// choice of what to sync it is connected for the small list of
    /// playlists and collections only (what the page lists), nothing else.
    pub(crate) fn connects(&self) -> bool {
        !self.paused
    }
}

/// One network feature of Fades Sync. Each runs only while a device is
/// listed, and each is on until it is turned off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// Announce this device to the discovery servers and look devices up.
    Discovery,
    /// Reach and be reached through relays.
    Relay,
    /// Ask the router to forward the port.
    Nat,
    /// Find devices on the local network by mDNS.
    Mdns,
    /// Find devices on the local network by broadcast (never on iOS).
    LocalDiscovery,
}

impl Feature {
    pub const ALL: [Self; 5] = [
        Self::Discovery,
        Self::Relay,
        Self::Nat,
        Self::Mdns,
        Self::LocalDiscovery,
    ];
}

/// Fades Sync's settings: the devices, what travels, what the network side
/// may do. Every switch is on until it is turned off. Audio files have no
/// switch: what each device gets (its choice) says which travel. The
/// `audio` switch of earlier settings is passed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSettings {
    pub devices: Vec<SyncDevice>,
    /// Mappings, kits, the portable preferences.
    pub settings: Switches,
    /// What this device gets from all the others, once chosen. `None`: not
    /// chosen yet, and nothing flows with any device (only the small list
    /// of playlists and collections). The one "chosen" state of this
    /// device: settings of earlier versions have none, so the person
    /// chooses again before anything syncs.
    #[serde(deserialize_with = "readable_music")]
    pub music: Option<Music>,
    /// The network features turned off (all run by default).
    #[serde(deserialize_with = "known_features")]
    pub network_off: BTreeSet<Feature>,
    /// Discoverable as saved; [`Self::findable`] says whether it holds.
    pub discoverable: bool,
    /// The person switched Discoverable themselves, or gave this device's
    /// ID to another one.
    pub discoverable_chosen: bool,
    /// Syncing switched off (the checkbox on the page): the choice is kept,
    /// and nothing flows with any device until it is on again.
    pub off: bool,
    /// Devices whose request to connect the person rejected: never asked
    /// about again until unrejected.
    #[serde(deserialize_with = "readable_refused")]
    pub refused: Vec<Refused>,
    /// Devices of someone else (see `guests`): kept apart from `devices`, so
    /// nothing meant for the person's own devices reaches them.
    #[serde(deserialize_with = "super::guests::readable_guests")]
    pub guests: Vec<super::guests::Guest>,
    /// How a phone or tablet syncs.
    pub mobile: Mobile,
    /// The collections other devices offer that the person chose to ignore
    /// (their identities): not listed as offered, never added by
    /// themselves.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignored: Vec<String>,
}

/// How a phone or tablet syncs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mobile {
    /// Sync may use cellular data; off by default: it waits for a Wi-Fi or
    /// wired network.
    pub cellular: bool,
    /// The screen is kept on while a sync copies music, so the device does
    /// not lock and stop it. On by default.
    pub keep_awake: bool,
}

impl Default for Mobile {
    fn default() -> Self {
        Self {
            cellular: false,
            keep_awake: true,
        }
    }
}

/// A device whose request to connect was rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Refused {
    pub id: String,
    /// The name it gave itself when it asked.
    pub name: String,
}

/// The features of a list this version knows; a later version's are passed
/// over, so they never cost the rest of the settings.
fn known_features<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeSet<Feature>, D::Error> {
    let names = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(names
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// The rejected devices that read; an unreadable entry is passed over.
fn readable_refused<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Refused>, D::Error> {
    let entries = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(entries
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            devices: Vec::new(),
            settings: Switches::default(),
            music: None,
            network_off: BTreeSet::new(),
            discoverable: true,
            discoverable_chosen: false,
            off: false,
            refused: Vec::new(),
            guests: Vec::new(),
            mobile: Mobile::default(),
            ignored: Vec::new(),
        }
    }
}

/// The network features a node runs with, after the platform's limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Network(BTreeSet<Feature>);

impl Network {
    /// Everything off: tests and tools that must not reach the network.
    pub const OFF: Self = Self(BTreeSet::new());

    pub fn runs(&self, feature: Feature) -> bool {
        self.0.contains(&feature)
    }
}

impl SyncSettings {
    /// Whether the switch of `feature` is on.
    pub(crate) fn feature_on(&self, feature: Feature) -> bool {
        !self.network_off.contains(&feature)
    }

    /// The settings with the switch of `feature` turned on or off.
    pub(crate) fn with_feature(&self, feature: Feature, on: bool) -> Self {
        let mut next = self.clone();
        if on {
            next.network_off.remove(&feature);
        } else {
            next.network_off.insert(feature);
        }
        next
    }

    /// The network features to run: the switches, with broadcast discovery
    /// never on iOS.
    pub(crate) fn network(&self, ios: bool) -> Network {
        Network(
            Feature::ALL
                .into_iter()
                .filter(|f| self.feature_on(*f))
                .filter(|f| !(ios && *f == Feature::LocalDiscovery))
                .collect(),
        )
    }

    /// Whether this device listens and announces itself (with the network
    /// features that are on) even with no device listed, so a device that
    /// adds this one by its ID can ask to connect. Only once the person uses
    /// Fades Sync or Fades Share, or asked for it: before that nothing
    /// listens and nothing is contacted.
    pub(crate) fn findable(&self) -> bool {
        let used = self.chosen() || !self.devices.is_empty() || !self.guests.is_empty();
        self.discoverable && (self.discoverable_chosen || used)
    }

    /// These settings with Discoverable switched by the person.
    pub(crate) fn with_findable(&self, on: bool) -> Self {
        Self {
            discoverable: on,
            discoverable_chosen: true,
            ..self.clone()
        }
    }

    /// These settings once this device's ID was given to another device,
    /// which can then reach it; a Discoverable switched off stays off.
    pub(crate) fn with_id_given(&self) -> Self {
        Self {
            discoverable_chosen: true,
            ..self.clone()
        }
    }

    /// Whether the person has chosen what to sync (the Music choice, made
    /// once): before it nothing flows with any device.
    pub(crate) fn chosen(&self) -> bool {
        self.music.is_some()
    }

    /// Whether data flows: chosen, and not switched off.
    pub(crate) fn flowing(&self) -> bool {
        self.chosen() && !self.off
    }

    /// These settings with syncing switched  or on.
    pub(crate) fn with_off(&self, off: bool) -> Self {
        Self {
            off,
            ..self.clone()
        }
    }

    /// Whether device `d` takes part now: what to sync chosen, and `d` not
    /// paused. Only such a device is offered the library, the settings and
    /// the audio; nothing flows to or from any other.
    pub(crate) fn takes_part(&self, d: &SyncDevice) -> bool {
        self.chosen() && !self.off && !d.paused
    }

    /// The devices that take part now (see [`Self::takes_part`]), with a
    /// valid ID.
    pub(crate) fn active(&self) -> Vec<(DeviceId, String)> {
        self.devices
            .iter()
            .filter(|d| self.takes_part(d))
            .filter_map(|d| Some((DeviceId::parse(&d.id).ok()?, d.name.clone())))
            .collect()
    }

    /// The settings with a device added by its ID alone (its name arrives
    /// when it connects; an address can be set later), or why it cannot be.
    /// It takes the choice of what to sync when one was made; before it,
    /// nothing flows with it either.
    pub(crate) fn with_device(&self, typed_id: &str, own: DeviceId) -> Result<Self, String> {
        let id = parse_device(typed_id)?;
        if id == own {
            return Err(
                "That is this device's own ID. Type the ID shown on the other device.".to_owned(),
            );
        }
        if self
            .devices
            .iter()
            .map(|d| &d.id)
            .chain(self.listed_guests().map(|g| &g.id))
            .any(|d| DeviceId::parse(d).ok() == Some(id))
        {
            return Err("That device is in the list already.".to_owned());
        }
        let mut device = SyncDevice {
            id: id.to_string(),
            ..SyncDevice::default()
        };
        self.inherit(&mut device);
        let mut next = self.clone();
        next.forget_leaving(id);
        next.devices.push(device);
        Ok(next)
    }

    /// What this device takes from each listed device, by its ID: a device
    /// that does not take part (paused, or nothing chosen yet) gives nothing.
    pub(crate) fn takes(&self) -> fades_syncdata::Takes {
        self.devices
            .iter()
            .map(|d| {
                let local = fades_syncdata::Local {
                    scope: d.scope.clone(),
                    remove: d.remove.clone(),
                    held: !self.takes_part(d),
                    no_audio: d.audio_files == AudioFiles::Left,
                    // An own device takes all it is given.
                    ..fades_syncdata::Local::default()
                };
                (d.id.clone(), local)
            })
            .collect()
    }

    /// The settings with the device `id` renamed by the person: kept as
    /// typed from now on. An empty name lets the device's own name come
    /// back at its next connection.
    pub(crate) fn with_name(&self, id: &str, typed: &str) -> Self {
        let mut next = self.clone();
        for d in next.devices.iter_mut().filter(|d| d.id == id) {
            d.name = clean_name(typed);
            d.learned = false;
        }
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            g.name = clean_name(typed);
            g.learned = false;
        }
        next
    }

    /// The settings with the device `id` reached at `typed` first (empty:
    /// found by discovery and relays), or why the address is not one.
    pub(crate) fn with_address(&self, id: &str, typed: &str) -> Result<Self, String> {
        let address = clean_address(typed)?;
        let mut next = self.clone();
        for d in next.devices.iter_mut().filter(|d| d.id == id) {
            d.address.clone_from(&address);
        }
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            g.address.clone_from(&address);
        }
        Ok(next)
    }

    /// The settings with the names the devices announced (`announced`:
    /// device ID and name, as heard) where [`learned_name`] allows it;
    /// `None` when nothing changes.
    pub(crate) fn with_learned_names<'a>(
        &self,
        announced: impl Fn(&str) -> Option<&'a str>,
    ) -> Option<Self> {
        let mut next = self.clone();
        let mut changed = false;
        for d in &mut next.devices {
            if let Some(name) = announced(&d.id).and_then(|a| learned_name(d, a)) {
                d.name = name;
                d.learned = true;
                changed = true;
            }
        }
        for g in &mut next.guests {
            let as_device = SyncDevice {
                name: g.name.clone(),
                learned: g.learned,
                ..SyncDevice::default()
            };
            if let Some(name) = announced(&g.id).and_then(|a| learned_name(&as_device, a)) {
                g.name = name;
                g.learned = true;
                changed = true;
            }
        }
        changed.then_some(next)
    }

    /// The settings without the device `id`.
    pub(crate) fn without_device(&self, id: &str) -> Self {
        let mut next = self.clone();
        next.devices.retain(|d| d.id != id);
        next.guests = self
            .guests
            .iter()
            .filter_map(|g| {
                if g.id == id {
                    g.removed()
                } else {
                    Some(g.clone())
                }
            })
            .collect();
        next
    }

    /// The settings with a device that asked to connect accepted: listed
    /// with the name it gave itself (learned, so a later announcement may
    /// update it), no longer rejected, and taking the choice of what to sync
    /// (none made: nothing flows with it yet).
    pub(crate) fn with_accepted(
        &self,
        id: DeviceId,
        name: &str,
        own: DeviceId,
    ) -> Result<Self, String> {
        let mut next = self.with_device(&id.to_string(), own)?;
        next.refused
            .retain(|r| DeviceId::parse(&r.id).ok() != Some(id));
        if let Some(d) = next.devices.last_mut() {
            d.name = clean_name(name);
            d.learned = !d.name.is_empty();
        }
        Ok(next)
    }

    /// A new device takes the Music choice when one was made.
    fn inherit(&self, d: &mut SyncDevice) {
        if let Some(music) = &self.music {
            let (scope, audio_files) = music.applied();
            d.scope = scope;
            d.audio_files = audio_files;
        }
    }

    /// A collection here renamed: the people's choices follow it (the own
    /// devices know it by its identity).
    pub(crate) fn with_collection_renamed(&self, old: &str, new: &str) -> Self {
        let mut next = self.clone();
        let was = |n: &str| n.to_lowercase() == old.to_lowercase();
        for g in next.guests.iter_mut().filter(|g| was(&g.collection)) {
            new.clone_into(&mut g.collection);
        }
        next
    }

    /// The collection the music of person `id` goes into from now on.
    pub(crate) fn with_guest_collection(&self, id: &str, collection: &str) -> Self {
        let mut next = self.clone();
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            collection.clone_into(&mut g.collection);
        }
        next
    }

    /// The settings with what this device takes of every other one set at
    /// once, and of the devices added later; from now on things flow. It
    /// counts for the devices that do not say what they share (an earlier
    /// version).
    pub(crate) fn with_music(&self, music: Music) -> Self {
        let mut next = self.clone();
        let (scope, audio_files) = music.applied();
        for d in &mut next.devices {
            d.scope = scope.clone();
            d.audio_files = audio_files;
            if scope.is_whole() {
                d.remove.clear();
            }
        }
        next.music = Some(music);
        next
    }

    /// The settings with device `id` rejected: it is not asked about again.
    pub(crate) fn with_refused(&self, id: DeviceId, name: &str) -> Self {
        let mut next = self.without_refused(&id.to_string());
        next.refused.push(Refused {
            id: id.to_string(),
            name: clean_name(name),
        });
        next
    }

    /// The settings with device `id` no longer rejected (it may ask again).
    pub(crate) fn without_refused(&self, id: &str) -> Self {
        let mut next = self.clone();
        let wanted = DeviceId::parse(id).ok();
        next.refused
            .retain(|r| r.id != id && (wanted.is_none() || DeviceId::parse(&r.id).ok() != wanted));
        next
    }

    /// Whether device `id` is listed (paused or not) or was rejected: either
    /// way, it is not asked about.
    pub(crate) fn knows(&self, id: DeviceId) -> bool {
        let same = |text: &str| DeviceId::parse(text).ok() == Some(id);
        self.devices.iter().any(|d| same(&d.id))
            || self.listed_guests().any(|g| same(&g.id))
            || self.refused.iter().any(|r| same(&r.id))
    }

    /// The settings with the device `id` paused or going on.
    pub(crate) fn with_paused(&self, id: &str, paused: bool) -> Self {
        let mut next = self.clone();
        for d in next.devices.iter_mut().filter(|d| d.id == id) {
            d.paused = paused;
        }
        for g in next.guests.iter_mut().filter(|g| g.id == id) {
            g.paused = paused;
        }
        next
    }
}

/// A typed device ID, or a plain reason it is not one.
pub(crate) fn parse_device(text: &str) -> Result<DeviceId, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type or paste the other device's ID.".to_owned());
    }
    DeviceId::parse(text).map_err(|e| format!("That is not a device ID: {e}"))
}

/// The name `device` takes from what it announced, or `None` to keep its
/// own: a name the person gave is never replaced; an empty or learned one
/// takes the announcement (cleaned, when it is not empty and differs).
pub(crate) fn learned_name(device: &SyncDevice, announced: &str) -> Option<String> {
    let announced = clean_name(announced);
    let replaceable = device.name.is_empty() || device.learned;
    (replaceable && !announced.is_empty() && announced != device.name).then_some(announced)
}

/// A device name as kept: one line, trimmed, at most 60 characters.
pub(crate) fn clean_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// An address as kept: empty (found by discovery), or one `host[:port]`
/// with an optional `tcp://`.
pub(crate) fn clean_address(text: &str) -> Result<String, String> {
    let text = text.trim();
    let bare = text.strip_prefix("tcp://").unwrap_or(text);
    if bare
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '/')
    {
        return Err(
            "The address is one host name or IP address, with an optional :port.".to_owned(),
        );
    }
    Ok(bare.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    #[test]
    fn everything_is_on_and_an_old_file_reads_the_same() {
        let s = SyncSettings::default();
        assert_eq!(s.settings, Switches::default());
        assert!(Feature::ALL.iter().all(|f| s.feature_on(*f)));
        let read: SyncSettings = serde_json::from_str("{}").expect("empty");
        assert_eq!(read, s);
        // The audio switch of earlier settings is passed over.
        for old in [r#"{"audio":true}"#, r#"{"audio":false}"#] {
            let read: SyncSettings = serde_json::from_str(old).expect("earlier");
            assert_eq!(read, s, "{old}");
        }
        // A name a later version wrote is passed over; the rest is kept.
        let partial: SyncSettings =
            serde_json::from_str(r#"{"network_off":["relay","later_feature",5]}"#)
                .expect("tolerant");
        assert!(!partial.feature_on(Feature::Relay) && partial.feature_on(Feature::Discovery));
        let back = partial.with_feature(Feature::Relay, true);
        assert_eq!(back, SyncSettings::default());
        let off = back.with_feature(Feature::Nat, false);
        assert!(!off.network(false).runs(Feature::Nat));
    }

    #[test]
    fn broadcast_discovery_never_runs_on_ios() {
        let s = SyncSettings::default();
        assert!(s.network(false).runs(Feature::LocalDiscovery));
        let ios = s.network(true);
        assert!(!ios.runs(Feature::LocalDiscovery));
        assert!(ios.runs(Feature::Mdns) && ios.runs(Feature::Relay));
    }

    #[test]
    fn a_device_is_added_by_id_once_and_never_this_one() {
        let s = SyncSettings::default();
        let typed = id(2).to_string().to_lowercase().replace('-', " ");
        let added = s.with_device(&typed, id(1)).expect("added");
        assert_eq!(added.devices.len(), 1);
        assert_eq!(added.devices[0].id, id(2).to_string());
        assert_eq!(
            added.devices[0].name, "",
            "its name arrives when it connects"
        );
        assert_eq!(added.devices[0].address, "", "found by discovery");
        assert!(
            added.with_device(&id(2).to_string(), id(1)).is_err(),
            "twice"
        );
        assert!(s.with_device(&id(1).to_string(), id(1)).is_err(), "itself");
        assert!(s.with_device("", id(1)).is_err());
        assert!(s.with_device("not an id", id(1)).is_err());
    }

    #[test]
    fn an_announced_name_fills_an_empty_or_learned_name_but_never_a_typed_one() {
        let empty = SyncDevice::default();
        assert_eq!(
            learned_name(&empty, " Studio Mac\n").as_deref(),
            Some("Studio Mac")
        );
        assert_eq!(learned_name(&empty, "  "), None, "nothing announced");
        let learned = SyncDevice {
            name: "Old name".into(),
            learned: true,
            ..SyncDevice::default()
        };
        assert_eq!(
            learned_name(&learned, "New name").as_deref(),
            Some("New name")
        );
        assert_eq!(learned_name(&learned, "Old name"), None, "unchanged");
        let typed = SyncDevice {
            name: "My iPad".into(),
            ..SyncDevice::default()
        };
        assert_eq!(
            learned_name(&typed, "iPad"),
            None,
            "the person's name stays"
        );
    }

    #[test]
    fn learned_names_are_kept_until_the_person_renames_and_old_names_count_as_typed() {
        let id2 = id(2).to_string();
        let s = SyncSettings::default()
            .with_device(&id2, id(1))
            .expect("added");
        let heard = |_: &str| Some("Laptop");
        let learned = s.with_learned_names(heard).expect("learned");
        assert_eq!(
            (learned.devices[0].name.as_str(), learned.devices[0].learned),
            ("Laptop", true)
        );
        assert!(learned.with_learned_names(heard).is_none(), "nothing new");
        assert!(s.with_learned_names(|_| None).is_none(), "not heard");
        let renamed = learned.with_name(&id2, " Gig laptop ");
        assert_eq!(
            (renamed.devices[0].name.as_str(), renamed.devices[0].learned),
            ("Gig laptop", false)
        );
        assert!(renamed.with_learned_names(heard).is_none(), "typed wins");
        let cleared = renamed.with_name(&id2, "");
        assert_eq!(
            cleared.with_learned_names(heard).expect("back").devices[0].name,
            "Laptop"
        );
        // Earlier settings carried no flag: their names were typed.
        let old: SyncSettings = serde_json::from_str(&format!(
            r#"{{"devices":[{{"id":"{id2}","name":"Studio"}}]}}"#
        ))
        .expect("earlier settings");
        assert!(!old.devices[0].learned);
        assert!(old.with_learned_names(heard).is_none());
        let text = serde_json::to_string(&learned).expect("json");
        assert_eq!(
            serde_json::from_str::<SyncSettings>(&text).expect("back"),
            learned
        );
    }

    #[test]
    fn an_address_is_optional_and_checked() {
        let id2 = id(2).to_string();
        let s = SyncSettings::default()
            .with_device(&id2, id(1))
            .expect("added");
        let set = s.with_address(&id2, " tcp://nas.local:22000 ").expect("ok");
        assert_eq!(set.devices[0].address, "nas.local:22000");
        assert!(s.with_address(&id2, "two words").is_err());
        assert!(s.with_address(&id2, "host/path").is_err());
        let back = set.with_address(&id2, "").expect("cleared");
        assert_eq!(back.devices[0].address, "", "dynamic again");
    }

    #[test]
    fn a_device_has_the_whole_library_until_given_parts_and_reads_tolerantly() {
        let s = SyncSettings::default()
            .with_device(&id(2).to_string(), id(1))
            .expect("added");
        assert_eq!(s.devices[0].scope, Scope::Whole);
        let old: SyncSettings =
            serde_json::from_str(&format!(r#"{{"devices":[{{"id":"{}"}}]}}"#, id(2)))
                .expect("earlier settings");
        assert_eq!(old.devices[0].scope, Scope::Whole, "as before scopes");
        assert!(!old.chosen() && old.active().is_empty(), "but asked again");
        let odd: SyncSettings = serde_json::from_str(&format!(
            r#"{{"devices":[{{"id":"{}","scope":{{"kind":"later"}}}}]}}"#,
            id(2)
        ))
        .expect("tolerant");
        assert!(!odd.devices[0].scope.is_whole() && odd.devices[0].scope.unreadable());
    }

    #[test]
    fn paused_and_removed_devices_take_no_part() {
        let s = SyncSettings::default()
            .with_device(&id(2).to_string(), id(1))
            .and_then(|s| s.with_device(&id(3).to_string(), id(1)))
            .expect("two")
            .with_name(&id(2).to_string(), "A")
            .with_name(&id(3).to_string(), "B")
            .with_music(Music::All);
        assert_eq!(s.active().len(), 2);
        let paused = s.with_paused(&id(2).to_string(), true);
        assert_eq!(paused.active(), vec![(id(3), "B".to_owned())]);
        assert_eq!(paused.devices.len(), 2, "kept in the list");
        let removed = s.without_device(&id(3).to_string());
        assert_eq!(removed.active(), vec![(id(2), "A".to_owned())]);
    }

    #[test]
    fn nothing_syncs_with_any_device_until_what_to_sync_is_chosen() {
        let id2 = id(2).to_string();
        let added = SyncSettings::default()
            .with_device(&id2, id(1))
            .expect("added");
        assert!(!added.chosen() && !added.takes_part(&added.devices[0]));
        assert!(added.active().is_empty(), "nothing flows");
        assert!(added.devices[0].connects(), "connected for its list only");
        assert!(added.takes()[&id2].held, "nothing of it is taken");
        // Kept so through a save and a read (an app restart).
        let text = serde_json::to_string(&added).expect("json");
        let read: SyncSettings = serde_json::from_str(&text).expect("back");
        assert!(read.active().is_empty() && !read.chosen());
        // Earlier settings (a choice per device, flags of their own) read as
        // not chosen: the person chooses again before anything flows.
        let old: SyncSettings = serde_json::from_str(&format!(
            r#"{{"devices":[{{"id":"{id2}","question":1,"scope_unchosen":false,"scope":{{"kind":"parts","playlists":["p"]}}}}]}}"#
        ))
        .expect("earlier settings");
        assert!(!old.chosen() && old.active().is_empty());
        assert!(old.takes()[&id2].held);
        // Resuming does not get round the choice; choosing does.
        assert_eq!(added.with_paused(&id2, false).active(), []);
        let chosen = added.with_music(Music::All);
        assert_eq!(chosen.active(), vec![(id(2), String::new())]);
        assert!(!chosen.takes()[&id2].held);
        assert!(
            chosen.with_paused(&id2, true).active().is_empty(),
            "a paused device takes no part"
        );
        assert!(!chosen.with_paused(&id2, true).devices[0].connects());
        let accepted = SyncSettings::default()
            .with_accepted(id(3), "iPad", id(1))
            .expect("accepted");
        assert!(accepted.active().is_empty(), "an accepted device waits too");
    }

    #[test]
    fn one_music_choice_applies_to_every_device_and_to_those_added_later() {
        let id2 = id(2).to_string();
        let s = SyncSettings::default()
            .with_device(&id2, id(1))
            .expect("added");
        assert!(s.music.is_none() && s.active().is_empty(), "nothing before");
        let none = s.with_music(Music::NoAudio);
        assert_eq!(none.active().len(), 1);
        let take = &none.takes()[&id2];
        assert!(
            take.scope == Scope::Parts(fades_syncdata::Parts::default()) && take.no_audio,
            "no tracks, no audio"
        );
        let parts = fades_syncdata::Parts {
            playlists: ["p1".to_owned()].into(),
            ..fades_syncdata::Parts::default()
        };
        let some = none.with_music(Music::Picked(parts.clone()));
        assert_eq!(some.devices[0].scope, Scope::Parts(parts.clone()));
        assert_eq!(some.devices[0].audio_files, AudioFiles::Taken);
        // A device added or accepted later takes it at once.
        let more = some
            .with_device(&id(3).to_string(), id(1))
            .and_then(|s| s.with_accepted(id(4), "iPad", id(1)))
            .expect("more");
        assert_eq!(more.active().len(), 3);
        assert!(
            more.devices
                .iter()
                .all(|d| d.scope == Scope::Parts(parts.clone()))
        );
        // Kept through a save; a later version's choice is asked again.
        let text = serde_json::to_string(&more).expect("json");
        assert_eq!(
            serde_json::from_str::<SyncSettings>(&text).expect("back"),
            more
        );
        let odd: SyncSettings =
            serde_json::from_str(r#"{"music":{"kind":"later"}}"#).expect("tolerant");
        assert!(odd.music.is_none());
        let all: SyncSettings = serde_json::from_str(r#"{"music":{"kind":"all"}}"#).expect("all");
        assert_eq!(all.music, Some(Music::All));
    }

    #[test]
    fn this_device_is_findable_only_once_sync_is_used_or_it_was_asked_for() {
        let fresh = SyncSettings::default();
        assert!(!fresh.findable(), "a new install reaches nothing");
        let old: SyncSettings =
            serde_json::from_str(r#"{"audio":true,"discoverable":true}"#).expect("earlier");
        assert!(!old.findable(), "saved by itself, never used");
        assert_eq!(old.refused, SyncSettings::default().refused);

        assert!(fresh.with_findable(true).findable(), "switched on");
        assert!(fresh.with_id_given().findable(), "its ID was given");
        assert!(fresh.with_music(Music::NoAudio).findable(), "Sync is on");
        let me = id(1);
        let paired = fresh.with_device(&id(2).to_string(), me).expect("a device");
        assert!(paired.findable(), "a device is listed");
        let shared = fresh
            .with_guest_accepted(id(2), "Sam", me)
            .expect("a friend");
        assert!(shared.findable(), "a friend is listed");

        let off = paired.with_findable(false);
        assert!(
            !off.findable() && !off.with_id_given().findable(),
            "stays off"
        );
        let earlier_off: SyncSettings =
            serde_json::from_str(r#"{"discoverable":false}"#).expect("earlier");
        assert!(
            !earlier_off.with_id_given().findable(),
            "switched off before"
        );
        let odd: SyncSettings = serde_json::from_str(&format!(
            r#"{{"refused":[{{"id":"{}","name":"x"}}, 7, "junk"]}}"#,
            id(4)
        ))
        .expect("tolerant");
        assert_eq!(odd.refused.len(), 1, "unreadable entries are passed over");
    }

    #[test]
    fn an_accepted_device_is_listed_named_whole_and_unrejected() {
        let s = SyncSettings::default().with_refused(id(2), "Old iPad");
        assert!(s.knows(id(2)) && !s.knows(id(3)));
        let accepted = s.with_accepted(id(2), " iPad\n", id(1)).expect("accepted");
        let d = &accepted.devices[0];
        assert_eq!(
            (d.id.as_str(), d.name.as_str(), d.learned),
            (id(2).to_string().as_str(), "iPad", true)
        );
        assert!(d.scope.is_whole() && !d.paused);
        assert!(accepted.active().is_empty(), "nothing before the choice");
        assert!(accepted.refused.is_empty(), "no longer rejected");
        assert!(accepted.knows(id(2)));
        assert!(
            accepted.with_accepted(id(2), "iPad", id(1)).is_err(),
            "twice"
        );
        assert!(s.with_accepted(id(1), "me", id(1)).is_err(), "itself");
        let nameless = SyncSettings::default()
            .with_accepted(id(3), "", id(1))
            .expect("accepted");
        assert!(!nameless.devices[0].learned, "a name can still arrive");
    }

    #[test]
    fn a_rejected_device_is_kept_once_until_unrejected() {
        let s = SyncSettings::default()
            .with_refused(id(2), "Stranger")
            .with_refused(id(2), "Stranger again");
        assert_eq!(s.refused.len(), 1);
        assert_eq!(s.refused[0].name, "Stranger again");
        let lower = id(2).to_string().to_lowercase();
        let back = s.without_refused(&lower);
        assert!(back.refused.is_empty() && !back.knows(id(2)));
    }
}

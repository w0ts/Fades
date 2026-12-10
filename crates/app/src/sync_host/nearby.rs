//! The devices heard nearby while the Add device dialog is open: the rules
//! without the network or the screen. A device is listed once (its ID is
//! the key; a newer sighting refreshes its name and address), is forgotten
//! after [`EXPIRY`] without being heard again, never is this device itself
//! or one already listed or rejected, and the list holds at most
//! [`MAX_SHOWN`] devices so a hostile network cannot flood the dialog.
//!
//! What is heard is a claim, not proof: the name is only a label and the ID
//! comes from the announcement. Adding a device lists it on this side and
//! dials it; the other device still asks its person, and the secure
//! connection pins the certificate to the full ID.

use std::time::{Duration, Instant};

use fades_bep::DeviceId;
use fades_bep::mdns::Found;

use super::settings::{SyncSettings, clean_name};

/// How long a device stays listed without being heard again (about three
/// announcement intervals).
pub(crate) const EXPIRY: Duration = Duration::from_secs(90);

/// The most devices listed at once.
pub(crate) const MAX_SHOWN: usize = 20;

/// A device heard nearby, as the dialog shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    pub id: DeviceId,
    /// The name it announced (cleaned); empty when it announced none.
    pub name: String,
    /// Where it was heard, `host:port`, to dial first; empty when none.
    pub address: String,
}

#[derive(Debug, Clone)]
struct Item {
    device: Device,
    heard: Instant,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Nearby {
    items: Vec<Item>,
}

/// The address to dial first from what was heard: an IPv4 one when there is
/// one, as `host:port`.
fn dial_hint(found: &Found) -> String {
    let all = found.as_addresses();
    let pick = all
        .iter()
        .find(|a| !a.starts_with("tcp://["))
        .or_else(|| all.first());
    pick.map_or_else(String::new, |a| {
        a.strip_prefix("tcp://").unwrap_or(a).to_owned()
    })
}

impl Nearby {
    /// A device was heard. `true` when it is new on the list; this device,
    /// a listed or rejected one, and any past [`MAX_SHOWN`] are not listed.
    pub fn hear(
        &mut self,
        found: &Found,
        settings: &SyncSettings,
        own: DeviceId,
        now: Instant,
    ) -> bool {
        self.expire(now);
        if found.device == own || settings.knows(found.device) {
            return false;
        }
        let device = Device {
            id: found.device,
            name: clean_name(found.name.as_deref().unwrap_or_default()),
            address: dial_hint(found),
        };
        if let Some(item) = self.items.iter_mut().find(|i| i.device.id == device.id) {
            *item = Item { device, heard: now };
            return false;
        }
        if self.items.len() >= MAX_SHOWN {
            return false;
        }
        self.items.push(Item { device, heard: now });
        true
    }

    /// Forgets the devices not heard for [`EXPIRY`].
    pub fn expire(&mut self, now: Instant) {
        self.items
            .retain(|i| now.saturating_duration_since(i.heard) < EXPIRY);
    }

    /// Forgets the devices the settings list or reject now.
    pub fn settle(&mut self, settings: &SyncSettings) {
        self.items.retain(|i| !settings.knows(i.device.id));
    }

    /// Forgets everything (the dialog closed).
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// The devices to show, by name (unnamed last), then by ID.
    pub fn shown(&self) -> Vec<Device> {
        let mut out: Vec<Device> = self.items.iter().map(|i| i.device.clone()).collect();
        out.sort_by(|a, b| {
            (a.name.is_empty(), a.name.to_lowercase(), a.id).cmp(&(
                b.name.is_empty(),
                b.name.to_lowercase(),
                b.id,
            ))
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn found(n: u8, name: Option<&str>, addresses: &[&str]) -> Found {
        Found {
            device: id(n),
            addresses: addresses.iter().map(|a| a.parse().expect("ip")).collect(),
            port: 22000,
            name: name.map(str::to_owned),
        }
    }

    #[test]
    fn a_device_is_listed_once_and_refreshed() {
        let (t0, mut n) = (Instant::now(), Nearby::default());
        let s = SyncSettings::default();
        assert!(n.hear(&found(1, Some("iPad"), &["192.168.1.4"]), &s, id(9), t0));
        assert!(!n.hear(
            &found(1, Some("Studio iPad"), &["192.168.1.5"]),
            &s,
            id(9),
            t0
        ));
        let shown = n.shown();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name, "Studio iPad");
        assert_eq!(shown[0].address, "192.168.1.5:22000");
    }

    #[test]
    fn this_device_and_known_ones_are_left_out() {
        let (t0, mut n) = (Instant::now(), Nearby::default());
        let s = SyncSettings::default();
        assert!(
            !n.hear(&found(9, None, &["192.168.1.4"]), &s, id(9), t0),
            "self"
        );
        let listed = s.with_device(&id(2).to_string(), id(9)).expect("listed");
        assert!(!n.hear(&found(2, None, &["192.168.1.4"]), &listed, id(9), t0));
        let refused = s.with_refused(id(3), "x");
        assert!(!n.hear(&found(3, None, &["192.168.1.4"]), &refused, id(9), t0));
        assert_eq!(n.shown(), []);
        // One that was heard, then listed from elsewhere, goes.
        assert!(n.hear(&found(4, None, &["192.168.1.4"]), &s, id(9), t0));
        n.settle(&s.with_device(&id(4).to_string(), id(9)).expect("listed"));
        assert_eq!(n.shown(), []);
    }

    #[test]
    fn a_device_not_heard_again_expires() {
        let (t0, mut n) = (Instant::now(), Nearby::default());
        let s = SyncSettings::default();
        n.hear(&found(1, None, &["192.168.1.4"]), &s, id(9), t0);
        n.hear(
            &found(2, None, &["192.168.1.6"]),
            &s,
            id(9),
            t0 + EXPIRY / 2,
        );
        n.expire(t0 + EXPIRY / 2 + EXPIRY / 3);
        assert_eq!(n.shown().len(), 2);
        n.expire(t0 + EXPIRY);
        assert_eq!(n.shown().len(), 1, "the first is gone");
        n.expire(t0 + EXPIRY * 2);
        assert_eq!(n.shown(), []);
    }

    #[test]
    fn the_list_is_capped_and_a_flood_does_not_push_others_out() {
        let (t0, mut n) = (Instant::now(), Nearby::default());
        let s = SyncSettings::default();
        for k in 1..=40u8 {
            n.hear(&found(k, None, &["10.0.0.1"]), &s, id(99), t0);
        }
        assert_eq!(n.shown().len(), MAX_SHOWN);
        assert!(!n.hear(&found(50, None, &["10.0.0.1"]), &s, id(99), t0));
        // A listed one is still refreshed.
        assert!(!n.hear(&found(1, Some("Kept"), &["10.0.0.2"]), &s, id(99), t0));
        assert!(n.shown().iter().any(|d| d.name == "Kept"));
        // And room comes back with expiry.
        assert!(n.hear(&found(50, None, &["10.0.0.1"]), &s, id(99), t0 + EXPIRY));
    }

    #[test]
    fn names_are_cleaned_and_the_address_is_a_dial_hint() {
        let (t0, mut n) = (Instant::now(), Nearby::default());
        let s = SyncSettings::default();
        let long = "n".repeat(300);
        n.hear(
            &found(1, Some(&long), &["fd00::4", "192.168.1.4"]),
            &s,
            id(9),
            t0,
        );
        n.hear(&found(2, Some("a\u{7}b"), &["fd00::5"]), &s, id(9), t0);
        n.hear(&found(3, None, &["fe80::1"]), &s, id(9), t0);
        let shown = n.shown();
        let by = |k: u8| {
            shown
                .iter()
                .find(|d| d.id == id(k))
                .expect("listed")
                .clone()
        };
        assert_eq!(by(1).name.chars().count(), 60);
        assert_eq!(by(1).address, "192.168.1.4:22000", "IPv4 first");
        assert_eq!(by(2).name, "ab");
        assert_eq!(by(2).address, "[fd00::5]:22000");
        assert_eq!(by(3).address, "", "link-local only: no hint");
        assert_eq!(shown.last().map(|d| d.id), Some(id(3)), "unnamed last");
    }
}

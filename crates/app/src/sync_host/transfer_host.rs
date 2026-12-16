//! The progress on the device cards, the host's side: the engine's byte
//! counters read for each listed device about once a second, what is left
//! read from its indexes on a thread of its own while the Fades Sync page
//! shows (`left_read`), and what the screen is given of them (the rules and
//! the words are `overall`, the speeds `rate`).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use fades_bep::DeviceId;
use fades_bep::proto::FolderType;
use fades_bep::traffic::Transferred;

use super::left_read::{Ask, Carries, Reader};
use super::overall::{Course, Kinds, Reading, Transfer};
use super::peers::Link;
use super::rate::Meter;
use super::settings::SyncSettings;
use super::{Running, SyncHost, View, audio, library_root, shares};

/// How often the counters are read.
const SAMPLE: Duration = Duration::from_secs(1);

/// What is followed of one device.
#[derive(Debug, Default)]
struct Followed {
    received: Meter,
    sent: Meter,
    /// The counters by folder as last read.
    folders: BTreeMap<String, Transferred>,
    course: Course,
}

impl Followed {
    /// Takes the counters read at `now`, and what is left if it is known.
    fn step(
        mut self,
        now: Instant,
        folders: BTreeMap<String, Transferred>,
        reading: Option<Reading>,
    ) -> Self {
        let sum = |of: fn(&Transferred) -> u64| folders.values().map(of).sum();
        self.received.record(now, sum(|t| t.received));
        self.sent.record(now, sum(|t| t.sent));
        let moved = |of: fn(&Transferred) -> u64| {
            folders
                .iter()
                .filter(|(id, t)| of(t) > self.folders.get(*id).map_or(0, of))
                .map(|(id, _)| Kinds::of_folder(id))
                .fold(Kinds::default(), Kinds::and)
        };
        let flows = (
            self.received
                .flow(now, reading.and_then(|r| r.incoming), moved(|t| t.received)),
            self.sent
                .flow(now, reading.and_then(|r| r.outgoing), moved(|t| t.sent)),
        );
        Self {
            course: self.course.step(now, reading, flows),
            folders,
            ..self
        }
    }
}

/// Each listed device's progress (by ID as text).
#[derive(Debug, Default)]
pub(crate) struct Traffic {
    devices: BTreeMap<String, Followed>,
    read: Option<Instant>,
    left: Reader,
}

impl Traffic {
    /// What each card shows (only the devices a sync goes on with).
    pub fn shown(&self) -> BTreeMap<String, Transfer> {
        self.devices
            .iter()
            .map(|(id, d)| (id.clone(), d.course.shown()))
            .filter(|(_, t)| t.on())
            .collect()
    }

    /// Whether bytes of audio files move with any device now: not the lists
    /// and settings of a round, nor music that waits for space.
    pub fn copying_audio(&self) -> bool {
        self.devices.values().any(|d| {
            let shown = d.course.shown();
            [shown.incoming, shown.outgoing]
                .into_iter()
                .flatten()
                .any(|flow| flow.kinds.tracks && flow.rate > 0.0)
        })
    }

    /// As if the device `id` had said what it takes (tests of the page).
    #[cfg(test)]
    pub fn hear_taken(&mut self, id: &str, taken: super::device_shares::Taken) {
        self.left.hear_taken(id, taken);
    }

    /// What was last read as left with the device `id` (tests).
    #[cfg(test)]
    pub fn reading(&self, id: &str) -> Option<Reading> {
        self.left.of(id)
    }

    /// Card progress as if it had been worked out (tests of the page).
    #[cfg(test)]
    pub fn show(&mut self, id: &str, reading: Reading, (folder, received, sent): (&str, u64, u64)) {
        let start = Instant::now().checked_sub(Duration::from_secs(2));
        let start = start.expect("a clock past its first seconds");
        let total = |received, sent| [(folder.to_owned(), Transferred { received, sent })].into();
        let followed = Followed::default()
            .step(start, total(0, 0), Some(reading))
            .step(Instant::now(), total(received, sent), Some(reading));
        self.devices.insert(id.to_owned(), followed);
    }
}

impl SyncHost {
    /// Follows what moves with every listed device, at most once a
    /// `SAMPLE`; forgets it all while the node is stopped.
    pub(super) fn sample_traffic(&mut self, settings: &SyncSettings, now: Instant) {
        if self.running.is_none() {
            self.traffic = Traffic::default();
            return;
        }
        if self
            .traffic
            .read
            .is_some_and(|at| now.saturating_duration_since(at) < SAMPLE)
        {
            return;
        }
        let listed: Vec<(String, DeviceId)> = settings
            .devices
            .iter()
            .map(|d| &d.id)
            .chain(settings.guests.iter().map(|g| &g.id))
            .filter_map(|id| Some((id.clone(), DeviceId::parse(id).ok()?)))
            .collect();
        let connected: Vec<(String, DeviceId)> = listed
            .iter()
            .filter(|(_, peer)| self.peers.get(*peer).link != Link::Offline)
            .cloned()
            .collect();
        self.read_left(&listed, now);
        let Some(running) = &self.running else {
            return;
        };
        let mut before = std::mem::take(&mut self.traffic.devices);
        self.traffic.devices = listed
            .into_iter()
            .map(|(id, peer)| {
                let reading = connected
                    .iter()
                    .any(|(c, _)| *c == id)
                    .then(|| self.traffic.left.of(&id))
                    .flatten();
                let folders = running.engine.transferred_by_folder(peer);
                let followed = before.remove(&id).unwrap_or_default();
                (id, followed.step(now, folders, reading))
            })
            .collect();
        self.traffic.read = Some(now);
    }

    /// How much the device `id` takes of the collections here, as it said.
    pub fn taken_by(&self, id: &str) -> super::device_shares::Taken {
        self.traffic.left.taken(id)
    }

    /// Has what is left with the devices `listed` read (and what they take)
    /// while the page shows; what is left is let go once it does not.
    fn read_left(&mut self, listed: &[(String, DeviceId)], now: Instant) {
        if !self.page_shows() {
            self.traffic.left.forget();
            return;
        }
        let (Some(running), Some(dir), Some(own)) =
            (&self.running, &self.config.dir, self.device_id())
        else {
            return;
        };
        let asks = || {
            listed
                .iter()
                .map(|(id, peer)| Ask {
                    id: id.clone(),
                    peer: *peer,
                    folders: folders_with(running, &self.audio, own, *peer),
                })
                .collect()
        };
        let place = (library_root(dir), own);
        self.traffic.left.follow(&running.engine, place, asks, now);
    }
}

/// The folders shared with `peer` now, and what can be known of each.
fn folders_with(
    running: &Running,
    plan: &shares::AudioPlan,
    own: DeviceId,
    peer: DeviceId,
) -> Vec<(String, Carries)> {
    let own_audio = audio::send_folder(own);
    running
        .folders
        .iter()
        .filter(|f| f.devices.contains(&peer))
        .map(|f| {
            let carries = match f.kind {
                FolderType::ReceiveOnly => Carries::In {
                    held_back: plan
                        .receive
                        .iter()
                        .any(|r| r.folder == f.id && !r.open && r.problem.is_none()),
                },
                FolderType::SendOnly if f.id == own_audio => Carries::OwnAudio,
                FolderType::SendOnly => Carries::OutUnknown,
                _ => Carries::Both,
            };
            (f.id.clone(), carries)
        })
        .collect()
}

impl View {
    /// What the card of device `id` shows of its sync.
    pub fn transfer_of(&self, id: &str) -> Transfer {
        self.moving.get(id).copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use fades_bep::standing::Amount;

    use super::*;

    #[test]
    fn only_audio_files_that_move_count_as_copying() {
        let reading = Reading {
            comparing: false,
            incoming: Some(Amount {
                have: 1_000_000,
                total: 22_000_000_000,
            }),
            outgoing: None,
        };
        let copying = |folder: &str, received, sent| {
            let mut traffic = Traffic::default();
            traffic.show("A", reading, (folder, received, sent));
            traffic.copying_audio()
        };
        assert!(copying("fades-audio-X", 1_000_000, 0), "received");
        assert!(copying("fades-audio-X", 0, 1_000_000), "sent");
        assert!(!copying("fades-audio-X", 0, 0), "waits for space");
        assert!(!copying("fades-settings", 1_000_000, 0), "a round");
    }

    #[test]
    fn only_devices_with_something_to_show_are_given() {
        let mut traffic = Traffic::default();
        let amount = |have, total| Some(Amount { have, total });
        let reading = |have| Reading {
            comparing: false,
            incoming: amount(have, 4_000_000),
            outgoing: amount(0, 0),
        };
        traffic.show("A", reading(1_000_000), ("fades-settings", 1_000_000, 0));
        traffic.show("B", reading(4_000_000), ("fades-settings", 0, 0));
        let shown = traffic.shown();
        assert_eq!(shown.len(), 1);
        let coming = shown["A"].incoming.expect("a line for what comes");
        assert_eq!(coming.amount, amount(1_000_000, 4_000_000));
        assert!((coming.rate - 500_000.0).abs() < 5_000.0, "{}", coming.rate);
        assert!(coming.kinds.settings && !coming.kinds.tracks);
        assert_eq!(shown["A"].outgoing, None);
    }
}

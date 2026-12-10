//! The folders shared with someone else, and the ones taken from a host.
//!
//! Towards a guest (someone else's device), and only when a playlist is
//! ticked for it: `fades-share-<own>-<guest>`, the cut of the ticked
//! playlists written by `syncdata::share_export`, and `fades-shareaudio-
//! <own>-<guest>`, the audio files of the tracks in them, read in place.
//! Both are offered to that one guest, send-only: nothing is ever taken
//! from a guest. Not a single folder of the person's own devices (the
//! library, the settings, the catalog, the audio of the own devices) is
//! offered to a guest; `shares::configs` never lists one.
//!
//! From a host (any listed device or guest that is not paused), the same
//! two folders named for this device, receive-only, land in `share-in/<host>`
//! (records) and the audio folder. They are inert until the host offers
//! them.

use std::path::{Path, PathBuf};

use fades_bep::DeviceId;
use fades_bep::folder::FolderConfig;
use fades_bep::proto::FolderType;
use fades_syncdata::share_export::{GuestShare, ShareList};

use super::guests::Guest;
use super::settings::SyncSettings;
use super::shares::AudioPlan;

/// The folder the cut of `host` for `guest` travels in.
pub(crate) fn share_folder(host: DeviceId, guest: DeviceId) -> String {
    format!("fades-share-{}-{}", host.short_text(), guest.short_text())
}

/// The folder the audio of the cut of `host` for `guest` travels in.
pub(crate) fn share_audio_folder(host: DeviceId, guest: DeviceId) -> String {
    format!(
        "fades-shareaudio-{}-{}",
        host.short_text(),
        guest.short_text()
    )
}

/// Where the cut for `guest` is written (the folder's directory).
pub(crate) fn out_dir(dir: &Path, guest: DeviceId) -> PathBuf {
    dir.join("share-out").join(guest.short_text())
}

/// Where the cut of `host` arrives (the folder's directory).
pub(crate) fn in_dir(dir: &Path, host: DeviceId) -> PathBuf {
    dir.join("share-in").join(host.short_text())
}

/// The lists ticked for a guest, as the cut takes them.
pub(crate) fn lists_of(guest: &Guest) -> Vec<ShareList> {
    guest
        .shares
        .iter()
        .map(|s| ShareList {
            key: s.list.clone(),
            access: s.access.as_text().to_owned(),
        })
        .collect()
}

/// What to cut for each guest that is offered something now.
pub(crate) fn cuts(
    settings: &SyncSettings,
    dir: &Path,
    own: DeviceId,
    host_name: &str,
) -> Vec<GuestShare> {
    settings
        .sharing()
        .into_iter()
        .map(|(id, g)| GuestShare {
            guest: id.to_string(),
            host_name: host_name.to_owned(),
            folder: share_folder(own, id),
            dir: out_dir(dir, id),
            lists: lists_of(g),
        })
        .collect()
}

/// The hosts this device takes shares from: the guests (someone else's
/// devices) it was told to take from, not paused, with a valid ID, while
/// syncing is not switched off. Never one of the own devices, and never a
/// guest by default: what a guest publishes is merged into this library
/// only after the person ticked it.
pub(crate) fn hosts(settings: &SyncSettings) -> Vec<DeviceId> {
    if settings.off {
        return Vec::new();
    }
    settings
        .guests
        .iter()
        .filter(|g| g.connects() && g.takes_shares)
        .filter_map(|g| DeviceId::parse(&g.id).ok())
        .collect()
}

/// The directories of the shares received from hosts, those with something
/// in them: what a round merges into the library.
pub(crate) fn received(settings: &SyncSettings, dir: &Path) -> Vec<PathBuf> {
    hosts(settings)
        .into_iter()
        .map(|h| in_dir(dir, h))
        .filter(|p| p.join(fades_syncdata::shard::RECORDS_DIR).is_dir())
        .collect()
}

/// The folders offered to guests (send-only, one guest each) and taken from
/// hosts (receive-only), for the engine.
pub(crate) fn configs(
    settings: &SyncSettings,
    dir: &Path,
    own: DeviceId,
    plan: &AudioPlan,
) -> Vec<FolderConfig> {
    let mut out = Vec::new();
    for (guest, _) in settings.sharing() {
        let mut cfg = FolderConfig::new(share_folder(own, guest), out_dir(dir, guest))
            .with_kind(FolderType::SendOnly);
        "Fades share".clone_into(&mut cfg.label);
        cfg.devices = vec![guest];
        out.push(cfg);
        if let Some(files) = plan.guest_send.get(&guest).filter(|f| !f.is_empty()) {
            let mut cfg = FolderConfig::mapped(
                share_audio_folder(own, guest),
                dir.join("share-audio-out").join(guest.short_text()),
                files.clone(),
            );
            "Fades share audio".clone_into(&mut cfg.label);
            cfg.devices = vec![guest];
            out.push(cfg);
        }
    }
    for host in hosts(settings) {
        let mut cfg = FolderConfig::new(share_folder(host, own), in_dir(dir, host))
            .with_kind(FolderType::ReceiveOnly);
        "Fades share (received)".clone_into(&mut cfg.label);
        cfg.devices = vec![host];
        out.push(cfg);
    }
    out
}

/// The name to show for a host: the one given on this device, else the
/// start of its ID.
fn host_name(settings: &SyncSettings, host: DeviceId) -> String {
    let id = host.to_string();
    let named = settings
        .devices
        .iter()
        .find(|d| d.id == id)
        .map(|d| d.name.as_str())
        .or_else(|| {
            settings
                .guests
                .iter()
                .find(|g| g.id == id)
                .map(|g| g.name.as_str())
        })
        .filter(|n| !n.is_empty());
    named.map_or_else(|| host.short_text(), str::to_owned)
}

/// The audio coming from the hosts' cuts, each let in once the engine knows
/// what it would bring and the space is checked (the same care as the audio
/// of the own devices). The host cut the list: nothing here filters it.
pub(crate) fn receive_plan(
    settings: &SyncSettings,
    own: DeviceId,
    audio_dir: &Path,
    engine: &fades_bep::engine::SyncEngine,
) -> Vec<super::shares::Receive> {
    let mut out = Vec::new();
    for host in hosts(settings) {
        let folder = share_audio_folder(host, own);
        let path = audio_dir.join(format!("share-{}", host.short_text()));
        let known = engine
            .peer_progress(&folder, host)
            .is_some_and(|(_, sequence)| sequence > 0);
        let name = host_name(settings, host);
        let closed = vec!["*".to_owned()];
        let need = engine.needed(&folder, None).filter(|_| known);
        let (rules, open, problem) = match need {
            None => (closed, false, None),
            Some(need) => {
                let disk = crate::wifi_sync::audio::existing_ancestor(&path);
                let free = crate::wifi_sync::space::free_bytes(disk);
                match super::audio::fits(need.bytes, free, &name) {
                    Ok(()) => (Vec::new(), true, None),
                    Err(why) => (closed, false, Some(why)),
                }
            }
        };
        out.push(super::shares::Receive {
            peer: host,
            name,
            folder,
            path,
            rules,
            open,
            problem,
            share: true,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use fades_syncdata::{FOLDER_CATALOG, FOLDER_LIBRARY, FOLDER_SETTINGS};

    use super::*;
    use crate::sync_host::settings::{Music, SyncDevice};
    use crate::sync_host::shares;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// Device 2 is my own and takes everything; device 3 is someone else's
    /// with one playlist ticked.
    fn settings() -> SyncSettings {
        let mine = SyncDevice {
            id: id(2).to_string(),
            ..SyncDevice::default()
        };
        let s = SyncSettings {
            devices: vec![mine],
            ..SyncSettings::default()
        }
        .with_music(Music::All);
        s.with_guest_accepted(id(3), "Sam", id(1))
            .expect("guest")
            .with_share(&id(3).to_string(), "list-a")
    }

    fn plan() -> AudioPlan {
        AudioPlan {
            send: [("u9/own.mp3".to_owned(), PathBuf::from("/m/own.mp3"))].into(),
            receive: Vec::new(),
            guest_send: [(
                id(3),
                BTreeMap::from([("u1/a.mp3".to_owned(), PathBuf::from("/m/a.mp3"))]),
            )]
            .into(),
        }
    }

    #[test]
    fn a_guest_is_offered_its_share_folders_and_nothing_of_my_own() {
        let dir = Path::new("/sync");
        let cfgs = shares::configs(&settings(), dir, id(1), &plan());
        let guest = id(3);
        let offered: BTreeSet<&str> = cfgs
            .iter()
            .filter(|c| c.devices.contains(&guest))
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(
            offered,
            BTreeSet::from([
                share_folder(id(1), guest).as_str(),
                share_audio_folder(id(1), guest).as_str(),
            ]),
            "only its two share folders (and nothing taken from it)"
        );
        // The hard gate: none of the own-device folders names the guest, and
        // an empty device list (which would mean everyone) never happens.
        for c in &cfgs {
            assert!(!c.devices.is_empty(), "{} would be offered to all", c.id);
        }
        for own in [FOLDER_CATALOG, FOLDER_LIBRARY, FOLDER_SETTINGS] {
            let c = cfgs.iter().find(|c| c.id == own).expect("own folder");
            assert_eq!(c.devices, [id(2)], "{own}: my own device only");
        }
        let audio = cfgs
            .iter()
            .find(|c| c.id == crate::sync_host::audio::send_folder(id(1)))
            .expect("own audio");
        assert_eq!(audio.devices, [id(2)]);
    }

    #[test]
    fn share_folders_are_send_only_one_guest_each_and_read_in_place() {
        let dir = Path::new("/sync");
        let cfgs = shares::configs(&settings(), dir, id(1), &plan());
        let cut = cfgs
            .iter()
            .find(|c| c.id == share_folder(id(1), id(3)))
            .expect("cut");
        assert_eq!(cut.kind, FolderType::SendOnly);
        assert_eq!(cut.devices, [id(3)]);
        assert_eq!(cut.path, out_dir(dir, id(3)));
        let audio = cfgs
            .iter()
            .find(|c| c.id == share_audio_folder(id(1), id(3)))
            .expect("audio");
        assert_eq!(audio.kind, FolderType::SendOnly);
        assert!(audio.mapped.is_some(), "read in place, nothing copied");
        assert_eq!(
            audio
                .mapped
                .as_ref()
                .map(|m| m.keys().cloned().collect::<Vec<_>>()),
            Some(vec!["u1/a.mp3".to_owned()]),
            "the shared tracks only, not the audio my own devices take"
        );
    }

    #[test]
    fn nothing_ticked_paused_or_switched_off_offers_a_guest_nothing() {
        let dir = Path::new("/sync");
        let ticked = settings();
        let none = ticked.without_share(&id(3).to_string(), "list-a");
        let offered = |s: &SyncSettings| {
            shares::configs(s, dir, id(1), &plan())
                .iter()
                .any(|c| c.devices.contains(&id(3)))
        };
        assert!(offered(&ticked));
        assert!(!offered(&none), "no playlist ticked: no folder at all");
        assert!(!offered(&ticked.with_paused(&id(3).to_string(), true)));
        assert!(!offered(&ticked.with_off(true)));
        assert_eq!(cuts(&none, dir, id(1), "Me").len(), 0);
        assert_eq!(cuts(&ticked, dir, id(1), "Me").len(), 1);
    }

    #[test]
    fn without_guests_the_folders_are_what_they_were() {
        let dir = Path::new("/sync");
        let mut s = settings();
        s.guests.clear();
        let cfgs = shares::configs(&s, dir, id(1), &AudioPlan::default());
        let ids: BTreeSet<&str> = cfgs.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            BTreeSet::from([FOLDER_CATALOG, FOLDER_LIBRARY, FOLDER_SETTINGS]),
            "the own devices' folders and no other"
        );
    }

    #[test]
    fn a_host_cut_is_received_only_when_ticked_and_only_into_its_directory() {
        let dir = Path::new("/sync");
        let ticked = settings();
        let received = |s: &SyncSettings| {
            shares::configs(s, dir, id(1), &AudioPlan::default())
                .into_iter()
                .find(|c| c.id == share_folder(id(3), id(1)))
        };
        assert!(
            received(&ticked).is_none(),
            "nothing is taken from someone else's device by default"
        );
        let taking = ticked.with_takes_shares(&id(3).to_string(), true);
        let got = received(&taking).expect("received");
        assert_eq!(got.kind, FolderType::ReceiveOnly);
        assert_eq!(got.devices, [id(3)]);
        assert_eq!(got.path, in_dir(dir, id(3)));
        assert!(received(&taking.with_paused(&id(3).to_string(), true)).is_none());
        assert!(received(&taking.with_off(true)).is_none());
        // An own device is never a host: its folders are the old ones.
        let mine = taking.devices[0].id.clone();
        assert!(!hosts(&taking).iter().any(|h| h.to_string() == mine));
    }
}

//! The folders of Read and write: what goes from a guest back to a host.
//!
//! - `fades-shareback-<host>-<guest>`: the guest's changes to the playlists
//!   it may write (`syncdata::share_back`), send-only there. The host takes
//!   it receive-only into `share-back/<guest>`, and only while something is
//!   Read and write for that guest; `syncdata::share_intake` filters it.
//! - `fades-shareback-audio-<host>-<guest>`: the audio of the tracks the
//!   guest brought. The host lets in the folders of the tracks it is waiting
//!   for and nothing else, into `share-from-<guest>` of the audio folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fades_bep::DeviceId;
use fades_bep::engine::SyncEngine;
use fades_bep::folder::FolderConfig;
use fades_bep::proto::FolderType;
use fades_syncdata::{BackOut, Intake};

use super::audio;
use super::guest_folders::{in_dir, lists_of, received, taking};
use super::guests::{Access, Guest};
use super::settings::SyncSettings;
use super::shares::{AudioPlan, Receive};

/// The most the records of one guest may bring.
const MAX_RECORD_BYTES: u64 = 64 << 20;
/// The most audio waiting from one guest that is let in at once.
const MAX_AUDIO_BYTES: u64 = 20 << 30;

pub(crate) fn back_folder(host: DeviceId, guest: DeviceId) -> String {
    format!(
        "fades-shareback-{}-{}",
        host.short_text(),
        guest.short_text()
    )
}

pub(crate) fn back_audio_folder(host: DeviceId, guest: DeviceId) -> String {
    format!(
        "fades-shareback-audio-{}-{}",
        host.short_text(),
        guest.short_text()
    )
}

/// Where what goes back to `host` is written.
pub(crate) fn out_dir(dir: &Path, host: DeviceId) -> PathBuf {
    dir.join("share-back-out").join(host.short_text())
}

/// Where what `guest` sends back arrives.
pub(crate) fn from_dir(dir: &Path, guest: DeviceId) -> PathBuf {
    dir.join("share-back").join(guest.short_text())
}

fn audio_from(audio_dir: &Path, guest: DeviceId) -> PathBuf {
    audio_dir.join(format!("share-from-{}", guest.short_text()))
}

/// The guests that may write something now: the one place that decides it,
/// from the settings as they are.
pub(crate) fn writers(settings: &SyncSettings) -> Vec<(DeviceId, &Guest)> {
    settings
        .sharing()
        .into_iter()
        .filter(|(_, g)| g.shares.iter().any(|s| s.access == Access::ReadWrite))
        .collect()
}

/// What a round takes back from each of them. `confirmed`: the guest whose
/// large removal the person said yes to.
pub(crate) fn intakes(
    settings: &SyncSettings,
    dir: &Path,
    audio_dir: Option<&Path>,
    confirmed: Option<&str>,
) -> Vec<Intake> {
    writers(settings)
        .into_iter()
        .map(|(id, g)| Intake {
            guest: id.to_string(),
            dir: from_dir(dir, id),
            audio: audio_dir.map(|a| audio_from(a, id)),
            lists: lists_of(g),
            extensions: crate::AUDIO_EXTENSIONS,
            confirmed: confirmed == Some(id.to_string().as_str()),
        })
        .collect()
}

/// What a round writes back to each host whose playlists are here.
pub(crate) fn outs(settings: &SyncSettings, dir: &Path, own: DeviceId) -> Vec<BackOut> {
    let taking = taking(settings);
    received(settings, dir)
        .into_iter()
        .filter_map(|r| {
            let host = DeviceId::parse(&r.host)
                .ok()
                .filter(|h| taking.contains(h))?;
            Some(BackOut {
                host: r.host,
                received: r.dir,
                dir: out_dir(dir, host),
                folder: back_folder(host, own),
            })
        })
        .collect()
}

/// The folders of both directions.
pub(crate) fn configs(
    settings: &SyncSettings,
    dir: &Path,
    own: DeviceId,
    plan: &AudioPlan,
) -> Vec<FolderConfig> {
    let mut out = Vec::new();
    let mut add = |mut cfg: FolderConfig, label: &str, peer: DeviceId| {
        label.clone_into(&mut cfg.label);
        cfg.devices = vec![peer];
        out.push(cfg);
    };
    for host in taking(settings) {
        add(
            FolderConfig::new(back_folder(host, own), out_dir(dir, host))
                .with_kind(FolderType::SendOnly),
            "Fades share (sent back)",
            host,
        );
        if let Some(files) = plan.back_send.get(&host).filter(|f| !f.is_empty()) {
            add(
                FolderConfig::mapped(
                    back_audio_folder(host, own),
                    dir.join("share-back-audio-out").join(host.short_text()),
                    files.clone(),
                ),
                "Fades share audio (sent back)",
                host,
            );
        }
    }
    for (guest, _) in writers(settings) {
        let mut records = FolderConfig::new(back_folder(own, guest), from_dir(dir, guest))
            .with_kind(FolderType::ReceiveOnly);
        if plan.back_closed.contains(&guest) {
            records.ignore = vec!["*".to_owned()];
        }
        add(records, "Fades share (from a friend)", guest);
        for r in plan.back_receive.iter().filter(|r| r.peer == guest) {
            let mut cfg = FolderConfig::new(&r.folder, &r.path).with_kind(FolderType::ReceiveOnly);
            cfg.keep_deleted = true;
            cfg.ignore.clone_from(&r.rules);
            add(cfg, "Fades share audio (from a friend)", guest);
        }
    }
    out
}

/// The audio of the tracks added to a host's playlists, per host.
pub(crate) fn send_maps(
    lib: &mut fades_library::Library,
    settings: &SyncSettings,
    dir: &Path,
) -> Result<BTreeMap<DeviceId, BTreeMap<String, PathBuf>>, String> {
    let hosts = taking(settings);
    if hosts.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut out = BTreeMap::new();
    let mut files = None;
    for host in hosts {
        let added = fades_syncdata::share_back::added(
            lib.sync_connection(),
            &host.to_string(),
            &in_dir(dir, host),
        )
        .map_err(|e| e.to_string())?;
        if added.is_empty() {
            continue;
        }
        if files.is_none() {
            let all = fades_syncdata::scope_db::audio_files(lib.sync_connection());
            files = Some(all.map_err(|e| e.to_string())?);
        }
        out.insert(
            host,
            audio::guest_files(files.as_deref().unwrap_or_default(), &added),
        );
    }
    Ok(out)
}

/// The audio awaited from each guest, let in once its size is known, within
/// the quota and the free space; and the guests whose records are too big to
/// take.
pub(crate) fn receive_plan(
    lib: &mut fades_library::Library,
    settings: &SyncSettings,
    own: DeviceId,
    audio_dir: Option<&Path>,
    engine: &SyncEngine,
) -> Result<(Vec<Receive>, Vec<DeviceId>), String> {
    let mut out = Vec::new();
    let mut closed_records = Vec::new();
    for (guest, g) in writers(settings) {
        if engine
            .needed(&back_folder(own, guest), None)
            .is_some_and(|n| n.bytes > MAX_RECORD_BYTES)
        {
            closed_records.push(guest);
        }
        let Some(audio_dir) = audio_dir else { continue };
        let awaited = fades_syncdata::awaited(lib.sync_connection(), &guest.to_string())
            .map_err(|e| e.to_string())?;
        if awaited.is_empty() {
            continue;
        }
        let folder = back_audio_folder(own, guest);
        let path = audio_from(audio_dir, guest);
        let name = if g.name.is_empty() {
            guest.short_text()
        } else {
            g.name.clone()
        };
        let open_rules = audio::rules(&awaited);
        let closed = vec!["*".to_owned()];
        let known = engine
            .peer_progress(&folder, guest)
            .is_some_and(|(_, sequence)| sequence > 0);
        let need = engine.needed(&folder, Some(&open_rules)).filter(|_| known);
        let (rules, open, problem) = match need {
            None => (closed, false, None),
            Some(need) if need.bytes > MAX_AUDIO_BYTES => {
                let why = format!("{} {name}", crate::i18n::tr("Too much audio from"));
                (closed, false, Some(why))
            }
            Some(need) => {
                let disk = crate::wifi_sync::audio::existing_ancestor(&path);
                let free = crate::wifi_sync::space::free_bytes(disk);
                match audio::fits(need.bytes, free, &name) {
                    Ok(()) => (open_rules, true, None),
                    Err(why) => (closed, false, Some(why)),
                }
            }
        };
        out.push(Receive {
            short: None,
            peer: guest,
            name,
            folder,
            path,
            rules,
            open,
            problem,
            share: true,
        });
    }
    Ok((out, closed_records))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_host::shares;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// Device 3 is someone else's, with one playlist ticked.
    fn settings(access: Access) -> SyncSettings {
        SyncSettings::default()
            .with_guest_accepted(id(3), "Sam", id(1))
            .expect("guest")
            .with_share(&id(3).to_string(), "list-a")
            .with_access(&id(3).to_string(), "list-a", access)
    }

    fn folder(settings: &SyncSettings, name: &str) -> Option<FolderConfig> {
        shares::configs(settings, Path::new("/sync"), id(1), &AudioPlan::default())
            .into_iter()
            .find(|c| c.id == name)
    }

    #[test]
    fn nothing_is_taken_from_a_guest_without_read_and_write() {
        let read = settings(Access::Read);
        assert!(folder(&read, &back_folder(id(1), id(3))).is_none());
        assert!(intakes(&read, Path::new("/sync"), None, None).is_empty());
        let write = settings(Access::ReadWrite);
        let got = folder(&write, &back_folder(id(1), id(3))).expect("taken");
        assert_eq!(got.kind, FolderType::ReceiveOnly);
        assert_eq!(got.devices, [id(3)]);
        assert_eq!(got.path, from_dir(Path::new("/sync"), id(3)));
        for stopped in [
            write.with_paused(&id(3).to_string(), true),
            write.with_off(true),
            write.without_share(&id(3).to_string(), "list-a"),
        ] {
            assert!(folder(&stopped, &back_folder(id(1), id(3))).is_none());
            assert!(intakes(&stopped, Path::new("/sync"), None, None).is_empty());
        }
    }

    #[test]
    fn a_yes_counts_for_that_guest_only() {
        let write = settings(Access::ReadWrite);
        let dir = Path::new("/sync");
        let guest = id(3).to_string();
        assert!(!intakes(&write, dir, None, None)[0].confirmed);
        assert!(!intakes(&write, dir, None, Some("other"))[0].confirmed);
        assert!(intakes(&write, dir, None, Some(&guest))[0].confirmed);
    }

    #[test]
    fn a_guest_sends_back_to_its_host_only() {
        let taking = settings(Access::Read).with_answer(&id(3).to_string(), "list-x", 1, true);
        let sent = folder(&taking, &back_folder(id(3), id(1))).expect("sent back");
        assert_eq!(sent.kind, FolderType::SendOnly);
        assert_eq!(sent.devices, [id(3)]);
    }

    /// Both sides call the audio folder the same.
    #[test]
    fn the_brought_audio_is_offered_under_the_name_the_host_takes() {
        let taking = settings(Access::Read).with_answer(&id(3).to_string(), "list-x", 1, true);
        let plan = AudioPlan {
            back_send: [(
                id(3),
                [("ab/a.mp3".to_owned(), PathBuf::from("/m/a.mp3"))].into(),
            )]
            .into(),
            ..AudioPlan::default()
        };
        let cfgs = configs(&taking, Path::new("/sync"), id(1), &plan);
        // Device 3 is the host here, this one (1) its guest.
        let name = back_audio_folder(id(3), id(1));
        let sent = cfgs.iter().find(|c| c.id == name).expect("offered");
        assert!(sent.mapped.is_some());
        assert_eq!(sent.devices, [id(3)]);
    }
}

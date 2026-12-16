//! Which folders are shared, with whom, and how (the host only applies
//! them to the engine):
//!
//! - `fades-catalog`, the small list of playlists and collections each
//!   device shares, with every listed device that is not paused, before
//!   any choice: what the other device's picker shows.
//! - The library records and the settings, only with the devices whose
//!   choice is made (none chosen: not shared at all).
//! - The audio this device offers (mapped, read in place) and, from each
//!   chosen device, the audio this device takes (see `audio`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fades_bep::DeviceId;
use fades_bep::engine::SyncEngine;
use fades_bep::folder::FolderConfig;
use fades_bep::proto::FolderType;
use fades_syncdata::{FOLDER_CATALOG, FOLDER_LIBRARY, FOLDER_SETTINGS, Short};

use super::audio;
use super::removals::Apart;
use super::settings::{SyncDevice, SyncSettings};
use crate::i18n::tr;
use crate::transfer_list::{TransferList, display_name};

/// The audio coming from one chosen device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Receive {
    pub peer: DeviceId,
    pub name: String,
    pub folder: String,
    pub path: PathBuf,
    /// The patterns it is shared with now.
    pub rules: Vec<String>,
    /// The wanted tracks are let in (else only those already here, until
    /// the engine knows their size and the space is checked).
    pub open: bool,
    /// Why it is held back (not enough space).
    pub problem: Option<String>,
    /// What it needs and what is free, while it does not fit.
    pub short: Option<Short>,
    /// It comes from a host's cut of playlists shared with this device
    /// (`guest_folders`), not from one of the own devices: it does not
    /// depend on the Music choice.
    pub share: bool,
}

/// The audio folders, as last worked out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AudioPlan {
    /// The files this device offers: name → where it is here.
    pub send: BTreeMap<String, PathBuf>,
    pub receive: Vec<Receive>,
    /// The audio offered to each guest: only the tracks of the playlists
    /// ticked for it (name → where the file is here).
    pub guest_send: BTreeMap<DeviceId, BTreeMap<String, PathBuf>>,
    /// The audio of the tracks added to a host's playlists, per host.
    pub back_send: BTreeMap<DeviceId, BTreeMap<String, PathBuf>>,
    /// The audio awaited from guests with Read and write. Apart from
    /// `receive`: what arrives is never added to the library as it is, the
    /// intake links it to its track.
    pub back_receive: Vec<Receive>,
    /// Guests whose records are too big to take.
    pub back_closed: Vec<DeviceId>,
}

impl AudioPlan {
    /// A receive folder waits for the engine to know what it would bring.
    pub fn pending(&self) -> bool {
        self.receive
            .iter()
            .chain(&self.back_receive)
            .any(|r| !r.open && r.problem.is_none())
    }

    /// Where a file of folder `id` arrived, when it is a receive folder.
    pub fn arrived(&self, id: &str, name: &str) -> Option<PathBuf> {
        self.receive
            .iter()
            .find(|r| r.folder == id)
            .map(|r| r.path.join(name))
    }
}

fn ids(settings: &SyncSettings, keep: impl Fn(&SyncDevice) -> bool) -> Vec<DeviceId> {
    settings
        .devices
        .iter()
        .filter(|d| keep(d))
        .filter_map(|d| DeviceId::parse(&d.id).ok())
        .collect()
}

/// The name to show for a device: its own, else the start of its ID.
pub(crate) fn shown(d: &SyncDevice) -> String {
    if d.name.is_empty() {
        d.id.chars().take(7).collect()
    } else {
        d.name.clone()
    }
}

/// What of each sync folder travels, as ignore patterns: the files Fades
/// writes there for the devices `dirs` (this one and those listed, by
/// directory name), and nothing that ended up beside them (a desktop's or a
/// tool's files, parts of a file being written), nor what a device no longer
/// listed left there.
struct Travels {
    catalog: Vec<String>,
    library: Vec<String>,
    settings: Vec<String>,
}

impl Travels {
    fn new(dirs: &BTreeSet<String>) -> Self {
        // A hidden file first, then what each device wrote, then the rest.
        let hidden = || std::iter::once(".*".to_owned());
        let rest = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let each = |make: &dyn Fn(&String) -> Vec<String>| -> Vec<String> {
            dirs.iter().flat_map(make).collect()
        };
        Self {
            catalog: hidden()
                .chain(each(&|d| vec![format!("!/{d}.json")]))
                .chain(rest(&["*"]))
                .collect(),
            library: hidden()
                .chain(each(&|d| {
                    vec![
                        format!("!/records/{d}/*.jsonl"),
                        format!("!/records/{d}/*.json"),
                        format!("/records/{d}/*"),
                        format!("!/records/{d}"),
                    ]
                }))
                .chain(rest(&["/records/*", "!/records/", "*"]))
                .collect(),
            settings: hidden()
                .chain(each(&|d| {
                    vec![
                        format!("!/settings/{d}/*/*.json"),
                        format!("/settings/{d}/*/*"),
                        format!("!/settings/{d}/*/"),
                        format!("/settings/{d}/*"),
                        format!("!/settings/{d}"),
                    ]
                }))
                .chain(rest(&["/settings/*", "!/settings/", "*"]))
                .collect(),
        }
    }
}

/// The folder `id` at `path`, letting through only `files`.
fn only(id: &str, path: PathBuf, files: Vec<String>) -> FolderConfig {
    let mut cfg = FolderConfig::new(id, path);
    cfg.ignore = files;
    cfg
}

/// The folders to share now.
pub(crate) fn configs(
    settings: &SyncSettings,
    dir: &Path,
    own: DeviceId,
    plan: &AudioPlan,
) -> Vec<FolderConfig> {
    let connecting = ids(settings, SyncDevice::connects);
    let chosen = ids(settings, |d| settings.takes_part(d));
    let listed = settings.devices.iter().map(|d| d.id.clone());
    let dirs = std::iter::once(own.to_string())
        .chain(listed)
        .map(|id| fades_syncdata::shard::device_dir(&id))
        .collect();
    let travels = Travels::new(&dirs);
    let mut out = Vec::new();
    let mut add = |mut cfg: FolderConfig, label: &str, devices: &[DeviceId]| {
        // No device: not shared (an empty list would mean every device).
        if devices.is_empty() {
            return;
        }
        label.clone_into(&mut cfg.label);
        cfg.devices = devices.to_vec();
        out.push(cfg);
    };
    add(
        only(FOLDER_CATALOG, dir.join(FOLDER_CATALOG), travels.catalog),
        "Fades catalog",
        &connecting,
    );
    add(
        only(FOLDER_LIBRARY, super::library_root(dir), travels.library),
        "Fades library",
        &chosen,
    );
    // Each device says which kinds it gives which device: the folder goes
    // with every device that takes part, whatever this one writes.
    add(
        only(FOLDER_SETTINGS, super::settings_root(dir), travels.settings),
        "Fades settings",
        &chosen,
    );
    if !plan.send.is_empty() {
        add(
            FolderConfig::mapped(
                audio::send_folder(own),
                dir.join("audio-out"),
                plan.send.clone(),
            ),
            "Fades audio (offered)",
            &chosen,
        );
    }
    for r in plan
        .receive
        .iter()
        .filter(|r| r.share || chosen.contains(&r.peer))
    {
        let mut cfg = FolderConfig::new(&r.folder, &r.path).with_kind(FolderType::ReceiveOnly);
        cfg.keep_deleted = true;
        cfg.ignore.clone_from(&r.rules);
        add(cfg, "Fades audio (received)", &[r.peer]);
    }
    out.extend(super::guest_folders::configs(settings, dir, own, plan));
    out.extend(super::back_folders::configs(settings, dir, own, plan));
    out
}

/// The free space said on both cards is cut to this: it changes all the
/// time, and each change said would travel.
const FREE_STEP: u64 = 100_000_000;

/// Works out the audio folders: what this device offers, and from each
/// chosen device what it takes, let in once the space is checked. `apart`:
/// tracks not to fetch now, or to fetch again (see `removals`).
pub(crate) fn plan(
    lib: &mut fades_library::Library,
    settings: &SyncSettings,
    (takes, apart): (&fades_syncdata::Takes, &Apart),
    dir: &Path,
    own: DeviceId,
    audio_dir: Option<&Path>,
    engine: &SyncEngine,
) -> Result<AudioPlan, String> {
    let root = super::library_root(dir);
    let chosen = ids(settings, |d| settings.takes_part(d));
    let send = audio::send_map(lib, &root, own, &chosen)?;
    let guest_send = audio::guest_send_maps(lib, settings)?;
    let back_send = super::back_folders::send_maps(lib, settings, dir)?;
    let (back_receive, back_closed) =
        super::back_folders::receive_plan(lib, settings, own, audio_dir, engine)?;
    let Some(audio_dir) = audio_dir else {
        return Ok(AudioPlan {
            send,
            receive: Vec::new(),
            guest_send,
            back_send,
            back_receive,
            back_closed,
        });
    };
    // What each device gives this one, as its catalog file says; for an
    // earlier version, what was chosen here.
    let takes = fades_syncdata::scope_file::agreed(&root, &own.to_string(), takes);
    let mut receive = Vec::new();
    // What the folders opened so far will bring: all of them land on one
    // disk, so the space is checked for them together.
    let mut coming: u64 = 0;
    for d in settings.devices.iter().filter(|d| settings.takes_part(d)) {
        let (Ok(peer), Some(local)) = (DeviceId::parse(&d.id), takes.get(&d.id)) else {
            continue;
        };
        let mut want = audio::wanted(lib, &root, peer, local)?;
        want.retain(|uid| !apart.aside.contains(uid));
        let (folder, path) = audio::receive_folder(peer, audio_dir);
        let here = audio::present(&path);
        if want.is_empty() && here.is_empty() {
            continue;
        }
        fetch_again(engine, &folder, |uid| {
            apart.back.contains(uid) && want.contains(uid) && !here.contains(uid)
        });
        let all: BTreeSet<&String> = want.iter().chain(here.iter()).collect();
        let open_rules = audio::rules(all);
        let closed = audio::rules(&here);
        let name = shown(d);
        // Its list of files must be here first: before it, nothing is known
        // of their size. (The peer is known from its cluster config before
        // its index comes; the owner offers the folder only with files in
        // it, so its index has a sequence above 0.)
        let known = engine
            .peer_progress(&folder, peer)
            .is_some_and(|(_, sequence)| sequence > 0);
        let need = engine.needed(&folder, Some(&open_rules)).filter(|_| known);
        let mut short = None;
        let (rules, open, problem) = match need {
            None => (closed, false, None),
            Some(need) => {
                let disk = crate::wifi_sync::audio::existing_ancestor(&path);
                let free = crate::wifi_sync::space::free_bytes(disk);
                match audio::fits(coming.saturating_add(need.bytes), free, &name) {
                    Ok(()) => {
                        coming = coming.saturating_add(need.bytes);
                        (open_rules, true, None)
                    }
                    Err(why) => {
                        short = Some(Short {
                            need: need.bytes,
                            free: free.unwrap_or_default() / FREE_STEP * FREE_STEP,
                        });
                        (closed, false, Some(why))
                    }
                }
            }
        };
        receive.push(Receive {
            short,
            peer,
            name,
            folder,
            path,
            rules,
            open,
            problem,
            share: false,
        });
    }
    receive.extend(super::guest_folders::receive_plan(
        lib, settings, own, audio_dir, engine,
    )?);
    Ok(AudioPlan {
        send,
        receive,
        guest_send,
        back_send,
        back_receive,
        back_closed,
    })
}

/// Lets the files of the tracks `again` come through `folder` once more:
/// they arrived before and were moved to their place, so the engine takes
/// them as here.
fn fetch_again(engine: &SyncEngine, folder: &str, again: impl Fn(&str) -> bool) {
    let held = engine.local_files(folder);
    let names: Vec<String> = held
        .into_iter()
        .filter(|name| name.split('/').next().is_some_and(&again))
        .collect();
    if !names.is_empty() {
        engine.forget(folder, &names);
    }
}

/// What the audio coming from one device is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AudioProgress {
    /// The device it comes from (its ID as text).
    pub device: String,
    /// In plain words: "Receiving audio 12 of 340", "Waiting for the list
    /// of audio files…", not enough space.
    pub line: String,
    /// Files here and files in all, while files are coming (else 0, 0).
    pub have: usize,
    pub total: usize,
}

/// The key a file of a receive folder has in the transfer list.
pub(crate) fn transfer_key(folder: &str, name: &str) -> String {
    format!("{folder}/{name}")
}

/// What the audio folders are doing, one entry per device; `list` is given
/// the files still to come of every folder that has some, and the counts.
pub(crate) fn progress(
    plan: &AudioPlan,
    engine: &SyncEngine,
    list: &mut TransferList,
) -> Vec<AudioProgress> {
    let mut out = Vec::new();
    let mut waiting: Vec<(String, String)> = Vec::new();
    let (mut have_all, mut total_all) = (0, 0);
    for r in &plan.receive {
        let entry = |line: String, (have, total)| AudioProgress {
            device: r.peer.to_string(),
            line,
            have,
            total,
        };
        if let Some(p) = &r.problem {
            out.push(entry(p.clone(), (0, 0)));
            continue;
        }
        if !r.open {
            let line = tr("Waiting for the list of audio files…").to_owned();
            out.push(entry(line, (0, 0)));
            continue;
        }
        let have = engine.local_files(&r.folder).len();
        let needed = engine.needed_files(&r.folder).unwrap_or_default();
        let need = needed.len();
        if need > 0 {
            out.push(entry(audio_line(have, have + need), (have, have + need)));
            have_all += have;
            total_all += have + need;
            waiting.extend(
                needed
                    .into_iter()
                    .map(|(name, _)| (transfer_key(&r.folder, &name), display_name(&name))),
            );
        }
    }
    list.set_counts(have_all, total_all);
    let still: BTreeSet<&str> = waiting.iter().map(|(key, _)| key.as_str()).collect();
    list.retain_failed(|key| still.contains(key));
    let count = waiting.len();
    list.set_waiting(waiting, count);
    out
}

/// "Receiving audio 12 of 340".
pub(crate) fn audio_line(have: usize, total: usize) -> String {
    format!("{} {have} {} {total}", tr("Receiving audio"), tr("of"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_host::settings::Music;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn with(devices: Vec<SyncDevice>) -> SyncSettings {
        SyncSettings {
            devices,
            ..SyncSettings::default()
        }
    }

    fn device(n: u8) -> SyncDevice {
        SyncDevice {
            id: id(n).to_string(),
            ..SyncDevice::default()
        }
    }

    fn by_id(cfgs: &[FolderConfig]) -> BTreeMap<&str, &FolderConfig> {
        cfgs.iter().map(|c| (c.id.as_str(), c)).collect()
    }

    #[test]
    fn only_the_files_fades_writes_for_listed_devices_travel() {
        use fades_bep::ignore::Ignore;
        let t = Travels::new(&["MAC".to_owned(), "PAD".to_owned()].into());
        let (catalog, library, settings) = (
            Ignore::parse(&t.catalog),
            Ignore::parse(&t.library),
            Ignore::parse(&t.settings),
        );
        for (rules, name) in [
            (&catalog, "MAC.json"),
            (&library, "records/MAC/track-0001.jsonl"),
            (&library, "records/PAD/catalog.json"),
            (&library, "records/PAD/places.json"),
            (&settings, "settings/PAD/prefs/6d6978.json"),
        ] {
            assert!(!rules.is_ignored(name, false), "{name}");
            let mut at = name;
            while let Some((dir, _)) = at.rsplit_once('/') {
                assert!(!rules.is_ignored(dir, true), "{dir}");
                at = dir;
            }
        }
        for rules in [&catalog, &library, &settings] {
            for stray in [
                ".DS_Store",
                "note.txt",
                ".ruff_cache/0.1/x.json",
                "records/.DS_Store",
                "records/MAC/.DS_Store",
                "records/MAC/track-0001.jsonl.part",
                "records/MAC/old/x.json",
                "settings/MAC/x.json",
                "settings/MAC/prefs/.cache/x.json",
                "settings/MAC/prefs/6d.json.part",
                // Of a device no longer listed.
                "GONE.json",
                "records/GONE/track-0001.jsonl",
                "settings/GONE/prefs/6d6978.json",
            ] {
                assert!(rules.is_ignored(stray, false), "{stray}");
            }
            assert!(rules.is_ignored(".ruff_cache", true));
        }
        assert!(library.is_ignored("records/GONE", true));
    }

    #[test]
    fn before_a_choice_only_the_catalog_is_shared() {
        let dir = Path::new("/sync");
        let s = with(vec![device(2)]);
        let cfgs = configs(&s, dir, id(1), &AudioPlan::default());
        assert_eq!(cfgs.len(), 1);
        assert_eq!(cfgs[0].id, FOLDER_CATALOG);
        assert_eq!(cfgs[0].devices, [id(2)]);
        let none = configs(&SyncSettings::default(), dir, id(1), &AudioPlan::default());
        assert!(
            none.is_empty(),
            "no device: nothing shared, never with everyone"
        );
    }

    #[test]
    fn records_settings_and_audio_go_to_devices_that_take_part_only() {
        let dir = Path::new("/sync");
        let paused = SyncDevice {
            paused: true,
            ..device(3)
        };
        let s = with(vec![device(2), paused]).with_music(Music::All);
        let plan = AudioPlan {
            send: [("u1/a.mp3".to_owned(), PathBuf::from("/m/a.mp3"))].into(),
            receive: vec![Receive {
                peer: id(2),
                name: "Mac".to_owned(),
                folder: "fades-audio-x".to_owned(),
                path: PathBuf::from("/audio/x"),
                rules: audio::rules(&["u2".to_owned()]),
                open: true,
                problem: None,
                short: None,
                share: false,
            }],
            ..AudioPlan::default()
        };
        let cfgs = configs(&s, dir, id(1), &plan);
        let m = by_id(&cfgs);
        assert_eq!(m[FOLDER_CATALOG].devices, [id(2)], "never a paused one");
        assert_eq!(m[FOLDER_LIBRARY].devices, [id(2)]);
        assert_eq!(m[FOLDER_SETTINGS].devices, [id(2)]);
        let sent = m[audio::send_folder(id(1)).as_str()];
        assert!(sent.mapped.is_some() && sent.kind == FolderType::SendOnly);
        let got = m["fades-audio-x"];
        assert!(got.kind == FolderType::ReceiveOnly && got.keep_deleted);
        assert_eq!(got.devices, [id(2)]);
        assert_eq!(
            plan.arrived("fades-audio-x", "u2/b.mp3"),
            Some(PathBuf::from("/audio/x/u2/b.mp3"))
        );
        let all_paused = with(vec![SyncDevice {
            paused: true,
            ..device(2)
        }])
        .with_music(Music::All);
        assert_eq!(configs(&all_paused, dir, id(1), &plan), []);
        // The same devices before the choice: the catalog only.
        let unchosen = with(vec![device(2)]);
        let cfgs = configs(&unchosen, dir, id(1), &plan);
        assert_eq!(cfgs.len(), 1, "catalog only");
    }
}

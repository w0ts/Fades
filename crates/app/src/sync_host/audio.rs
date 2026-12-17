//! Audio files between devices, the rules the host only applies.
//!
//! - Sending: this device offers the audio of the tracks the other devices
//!   take (each publishes what it takes in its catalog file) through one
//!   mapped, send-only folder, `fades-audio-<own short ID>`: each file is
//!   `<track identity>/<file name>`, read in place from where the library
//!   has it. Nothing is copied, moved or ever written on this side.
//! - Receiving: from each chosen device, a receive-only folder that keeps
//!   what arrived (a deletion over there never removes it here), in
//!   `<audio folder>/<its short ID>/`, limited by ignore patterns to the
//!   tracks this device takes from it and waits for: listed here (a
//!   stand-in row) with no audio yet. A track deleted here is not waited
//!   for, so its audio is never fetched again.
//! - Before letting a folder pull, the host asks the engine what the
//!   patterns would bring and checks the free space (see [`fits`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fades_bep::DeviceId;
use fades_syncdata::scope_file::{self, Take, Taken};
use fades_syncdata::{Local, audio_folder, given, scope_db, shard};

/// Space kept free on the disk the audio arrives on.
pub(crate) const SPARE_BYTES: u64 = 512 * 1024 * 1024;

/// The folder this device offers its audio through.
pub(crate) fn send_folder(own: DeviceId) -> String {
    audio_folder(&own.short_text())
}

/// The folder audio of `peer` arrives through (the same ID as its send
/// folder) and where it lands.
pub(crate) fn receive_folder(peer: DeviceId, audio_dir: &Path) -> (String, PathBuf) {
    let short = peer.short_text();
    (audio_folder(&short), audio_dir.join(short))
}

/// The tracks whose audio the chosen devices `peers` take from this one,
/// as their catalog files in the library folder `records_root` say
/// (`None`: every track; a device whose file has not arrived takes none),
/// and no more than this device gives each, as its own catalog file says:
/// an earlier version asks for what it chose, which may be more.
fn taken_from_me(
    records_root: &Path,
    own: DeviceId,
    peers: &[DeviceId],
) -> Option<BTreeSet<String>> {
    let own_dir = shard::device_dir(&own.to_string());
    let mine = scope_file::read(records_root, &own_dir).ok().flatten();
    let mut out = BTreeSet::new();
    for peer in peers {
        let dir = shard::device_dir(&peer.to_string());
        let Ok(Some(p)) = scope_file::read(records_root, &dir) else {
            continue;
        };
        let given = mine.as_ref().and_then(|m| m.given_tracks(&dir));
        match given::offered(&p.take_of(&own_dir), given.as_ref()) {
            Take::Whole => return None,
            Take::Tracks(t) => out.extend(t),
        }
    }
    Some(out)
}

/// The name a track's file is offered under.
fn offered_name(uid: &str, path: &Path) -> String {
    let file = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let name = format!("{uid}/{file}");
    if fades_bep::names::check(&name).is_ok() {
        return name;
    }
    let ext = path
        .extension()
        .map_or_else(String::new, |e| e.to_string_lossy().into_owned());
    format!("{uid}/track.{ext}")
}

/// The send folder's files: name → where the file is on this device.
pub(crate) fn send_map(
    lib: &mut fades_library::Library,
    records_root: &Path,
    own: DeviceId,
    peers: &[DeviceId],
) -> Result<BTreeMap<String, PathBuf>, String> {
    if peers.is_empty() {
        return Ok(BTreeMap::new());
    }
    let wanted = taken_from_me(records_root, own, peers);
    if wanted.as_ref().is_some_and(BTreeSet::is_empty) {
        return Ok(BTreeMap::new());
    }
    let files = scope_db::audio_files(lib.sync_connection()).map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (uid, path, _) in files {
        if wanted.as_ref().is_some_and(|w| !w.contains(&uid)) || !seen.insert(uid.clone()) {
            continue;
        }
        let path = PathBuf::from(path);
        out.insert(offered_name(&uid, &path), path);
    }
    Ok(out)
}

/// The audio offered to each guest that is offered something: the files of
/// the tracks in the playlists ticked for it, and no other (name → where
/// the file is on this device).
pub(crate) fn guest_send_maps(
    lib: &mut fades_library::Library,
    settings: &super::settings::SyncSettings,
) -> Result<BTreeMap<DeviceId, BTreeMap<String, PathBuf>>, String> {
    let sharing = settings.sharing();
    if sharing.is_empty() {
        return Ok(BTreeMap::new());
    }
    let catalog = scope_db::catalog(lib).map_err(|e| e.to_string())?;
    let files = scope_db::audio_files(lib.sync_connection()).map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    // One with nothing ticked any more is told by the cut alone.
    for (id, guest) in sharing.into_iter().filter(|(_, g)| !g.shares.is_empty()) {
        let mut shared =
            fades_syncdata::share_export::resolve(&catalog, &super::guest_folders::lists_of(guest));
        // What it brought, or added without seeing it, is not sent to it.
        let kept = fades_syncdata::kept_from(lib.sync_connection(), &id.to_string())
            .map_err(|e| e.to_string())?;
        shared.tracks.retain(|uid| !kept.contains(uid));
        out.insert(id, guest_files(&files, &shared.tracks));
    }
    Ok(out)
}

/// The files of the tracks `uids`, one per track, as they are offered.
pub(crate) fn guest_files(
    files: &[(String, String, u64)],
    uids: &BTreeSet<String>,
) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (uid, path, _) in files {
        if !uids.contains(uid) || !seen.insert(uid.clone()) {
            continue;
        }
        let path = PathBuf::from(path);
        out.insert(offered_name(uid, &path), path);
    }
    out
}

/// The tracks whose audio this device wants from `peer` now: what it takes
/// of it (resolved against its catalog file) that waits here for its audio
/// (a stand-in row), less those whose audio is here already. Empty while
/// its catalog or the tracks' records have not arrived, or with no audio.
pub(crate) fn wanted(
    lib: &mut fades_library::Library,
    records_root: &Path,
    peer: DeviceId,
    local: &Local,
) -> Result<BTreeSet<String>, String> {
    if local.held || local.no_audio {
        return Ok(BTreeSet::new());
    }
    let dir = shard::device_dir(&peer.to_string());
    let taken = match scope_file::resolve(records_root, &dir, &local.scope) {
        Taken::Whole => scope_file::read(records_root, &dir)
            .ok()
            .flatten()
            .map_or_else(BTreeSet::new, |p| p.catalog.tracks),
        Taken::Parts(r) => r.tracks,
        Taken::Waiting(_) => BTreeSet::new(),
    };
    let here: BTreeSet<String> = scope_db::audio_files(lib.sync_connection())
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(uid, _, _)| uid)
        .collect();
    let waiting: BTreeSet<String> = fades_syncdata::stand_ins(lib)
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    Ok(taken
        .into_iter()
        .filter(|uid| waiting.contains(uid) && !here.contains(uid))
        .collect())
}

/// The track folders of a receive folder that hold a file (they keep
/// syncing). A folder whose file was filed away is left empty: it is not
/// counted, so the file is not fetched again.
pub(crate) fn present(dir: &Path) -> BTreeSet<String> {
    let holds_a_file = |path: &Path| {
        std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .next()
            .is_some()
    };
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir() && holds_a_file(&e.path()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with(".st") && !n.starts_with(".syncthing."))
        .collect()
}

/// Ignore patterns that let through the track folders `allowed` and
/// nothing else.
pub(crate) fn rules<'a>(allowed: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = allowed.into_iter().map(|u| format!("!/{u}")).collect();
    out.sort();
    out.dedup();
    out.push("*".to_owned());
    out
}

/// Whether `bytes` more fit on the disk of `dir`, or a plain reason they do
/// not (`free`: what is free there, when known).
pub(crate) fn fits(bytes: u64, free: Option<u64>, name: &str) -> Result<(), String> {
    let Some(free) = free else {
        return Ok(());
    };
    if bytes.saturating_add(SPARE_BYTES) <= free {
        return Ok(());
    }
    Err(format!(
        "{} {name} ({}) {} ({} {}). {}",
        crate::i18n::tr("Not enough space for the audio files from"),
        crate::wifi_sync::audio::size_text(bytes),
        crate::i18n::tr("on this device"),
        crate::wifi_sync::audio::size_text(free),
        crate::i18n::tr("free"),
        crate::i18n::tr(
            "Free some space or pick fewer playlists: nothing is received until it fits."
        ),
    ))
}

#[cfg(test)]
mod tests {
    use fades_syncdata::scope_file::Published;
    use fades_syncdata::{Catalog, Parts, Scope};

    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn library(rows: &[(&str, &str)]) -> fades_library::Library {
        let mut lib = fades_library::Library::open_in_memory().expect("lib");
        for (path, uid) in rows {
            lib.sync_connection()
                .execute(
                    "INSERT INTO tracks (path, title, uid) VALUES (?1, 'T', ?2)",
                    [path, uid],
                )
                .expect("track");
        }
        lib
    }

    fn publish(root: &Path, device: DeviceId, catalog: Catalog, takes: &[(DeviceId, Take)]) {
        let p = Published {
            catalog,
            takes: takes
                .iter()
                .map(|(d, t)| (shard::device_dir(&d.to_string()), t.clone()))
                .collect(),
            gives: None,
        };
        scope_file::write(root, &device.to_string(), &p).expect("write");
    }

    #[test]
    fn an_earlier_version_is_offered_only_what_it_is_given() {
        let dir = tempfile::tempdir().expect("dir");
        let mut lib = library(&[("/music/a.mp3", "ua"), ("/music/b.mp3", "ub")]);
        let (me, old, other) = (id(1), id(2), id(4));
        // The earlier version still asks for everything.
        publish(dir.path(), old, Catalog::default(), &[(me, Take::Whole)]);
        publish(dir.path(), other, Catalog::default(), &[(me, Take::Whole)]);
        let tracks = Catalog {
            tracks: ["ua", "ub"].iter().map(|s| (*s).to_owned()).collect(),
            collections: [("Tracks".to_owned(), ["ua".to_owned()].into())].into(),
            collection_info: vec![fades_syncdata::CollectionInfo {
                id: "t".to_owned(),
                name: "Tracks".to_owned(),
                ..fades_syncdata::CollectionInfo::default()
            }],
            ..Catalog::default()
        };
        let some = Scope::Parts(Parts {
            collection_ids: ["t".to_owned()].into(),
            ..Parts::default()
        });
        let given = |scope| fades_syncdata::given::Given {
            scope,
            kinds: fades_syncdata::Switches::NONE,
        };
        let mine = Published {
            catalog: tracks,
            takes: BTreeMap::new(),
            gives: Some([(shard::device_dir(&old.to_string()), given(some))].into()),
        };
        scope_file::write(dir.path(), &me.to_string(), &mine).expect("write");
        let map = send_map(&mut lib, dir.path(), me, &[old]).expect("map");
        assert_eq!(
            map.keys().collect::<Vec<_>>(),
            ["ua/a.mp3"],
            "the ticked collection"
        );
        let map = send_map(&mut lib, dir.path(), me, &[other]).expect("map");
        assert!(map.is_empty(), "a device given nothing is offered nothing");
        let whole = Published {
            gives: Some([(shard::device_dir(&old.to_string()), given(Scope::Whole))].into()),
            ..mine
        };
        scope_file::write(dir.path(), &me.to_string(), &whole).expect("write");
        let map = send_map(&mut lib, dir.path(), me, &[old]).expect("map");
        assert_eq!(map.len(), 2, "everything");
    }

    #[test]
    fn only_what_the_others_take_is_offered_in_place() {
        let dir = tempfile::tempdir().expect("dir");
        let mut lib = library(&[
            ("/music/a.mp3", "ua"),
            ("/music/b.flac", "ub"),
            ("fades-sync:uc", "uc"),
        ]);
        let (me, ipad) = (id(1), id(2));
        assert!(
            send_map(&mut lib, dir.path(), me, &[])
                .expect("map")
                .is_empty(),
            "nobody chosen"
        );
        assert!(
            send_map(&mut lib, dir.path(), me, &[ipad])
                .expect("map")
                .is_empty(),
            "its catalog file is not here yet"
        );
        publish(
            dir.path(),
            ipad,
            Catalog::default(),
            &[(me, Take::Tracks(["ub".to_owned()].into()))],
        );
        let map = send_map(&mut lib, dir.path(), me, &[ipad]).expect("map");
        assert_eq!(
            map,
            BTreeMap::from([("ub/b.flac".to_owned(), PathBuf::from("/music/b.flac"))])
        );
        publish(dir.path(), ipad, Catalog::default(), &[(me, Take::Whole)]);
        let map = send_map(&mut lib, dir.path(), me, &[ipad]).expect("map");
        assert_eq!(map.len(), 2, "every track with a file, never a stand-in");
    }

    #[test]
    fn what_is_wanted_is_what_is_taken_and_waits_here_for_its_audio() {
        let dir = tempfile::tempdir().expect("dir");
        let mut lib = library(&[("/music/a.mp3", "ua"), ("fades-sync:ub", "ub")]);
        let mac = id(3);
        let cat = Catalog {
            tracks: ["ua", "ub", "uc"].iter().map(|s| (*s).to_owned()).collect(),
            collections: [("Gig".to_owned(), ["ub".to_owned()].into())].into(),
            ..Catalog::default()
        };
        publish(dir.path(), mac, cat, &[]);
        let whole = Local::default();
        let got = wanted(&mut lib, dir.path(), mac, &whole).expect("wanted");
        assert_eq!(
            got,
            ["ub".to_owned()].into(),
            "uc is not listed here: not yet come, or deleted here"
        );
        let some = Local {
            scope: Scope::Parts(Parts {
                collections: ["Gig".to_owned()].into(),
                ..Parts::default()
            }),
            ..Local::default()
        };
        assert_eq!(
            wanted(&mut lib, dir.path(), mac, &some).expect("w"),
            ["ub".to_owned()].into()
        );
        let silent = Local {
            no_audio: true,
            ..Local::default()
        };
        assert!(
            wanted(&mut lib, dir.path(), mac, &silent)
                .expect("w")
                .is_empty()
        );
        let held = Local {
            held: true,
            ..Local::default()
        };
        assert!(
            wanted(&mut lib, dir.path(), mac, &held)
                .expect("w")
                .is_empty()
        );
    }

    #[test]
    fn only_track_folders_that_hold_a_file_are_present() {
        let dir = tempfile::tempdir().expect("dir");
        for (folder, file) in [("ua", Some("a.mp3")), ("ub", None), (".stfolder", None)] {
            let path = dir.path().join(folder);
            std::fs::create_dir_all(&path).expect("dir");
            if let Some(file) = file {
                std::fs::write(path.join(file), b"audio").expect("file");
            }
        }
        assert_eq!(
            present(dir.path()),
            ["ua".to_owned()].into(),
            "ub's file was filed away: its folder is not present"
        );
    }

    #[test]
    fn the_rules_let_through_the_wanted_tracks_folders_only() {
        let lines = rules(&["ua".to_owned(), "ub".to_owned()]);
        let ignore = fades_bep::ignore::Ignore::parse(&lines);
        assert!(!ignore.is_ignored("ua", true));
        assert!(!ignore.is_ignored("ua/a.mp3", false));
        assert!(ignore.is_ignored("uc/c.mp3", false));
        assert!(ignore.is_ignored("stray.mp3", false));
        let none = fades_bep::ignore::Ignore::parse(&rules(&[]));
        assert!(none.is_ignored("ua/a.mp3", false));
    }

    #[test]
    fn space_is_checked_with_a_margin_and_names_are_offered_safely() {
        assert!(fits(10, None, "Mac").is_ok(), "unknown: not stopped");
        assert!(fits(10, Some(SPARE_BYTES + 10), "Mac").is_ok());
        let no = fits(10, Some(SPARE_BYTES), "Mac").expect_err("short");
        assert!(no.contains("Mac") && no.contains("Not enough space"));
        let offered = offered_name("ua", Path::new("/m/a\u{0}b.mp3"));
        assert!(offered.starts_with("ua/"));
    }

    #[test]
    fn guest_audio_map_has_only_shared_tracks() {
        use crate::sync_host::settings::SyncSettings;
        let mut lib = library(&[("/m/a.mp3", "u1"), ("/m/b.mp3", "u2"), ("/m/c.mp3", "u3")]);
        let list = lib
            .create_node(None, fades_library::NodeKind::Playlist, "Shared", None)
            .expect("list");
        let track = lib.track_by_uid("u1").expect("q").expect("row");
        lib.add_to_playlist(list, &[track]).expect("add");
        let key = scope_db::catalog(&mut lib)
            .expect("catalog")
            .lists
            .into_keys()
            .next()
            .expect("key");
        let guest = id(3);
        let settings = SyncSettings::default()
            .with_guest_accepted(guest, "Sam", id(1))
            .expect("guest")
            .with_share(&guest.to_string(), &key);
        let maps = guest_send_maps(&mut lib, &settings).expect("maps");
        assert_eq!(
            maps[&guest].keys().cloned().collect::<Vec<_>>(),
            ["u1/a.mp3"],
            "the shared track's file, no other"
        );
        // Nothing ticked: nothing offered, not even an empty map.
        let none = settings.without_share(&guest.to_string(), &key);
        assert!(guest_send_maps(&mut lib, &none).expect("maps").is_empty());
    }
}

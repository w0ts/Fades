//! The NML side of the key, plus
//! the whole collection: under `Traktor/` on the key, one `.nml` per playlist of the export
//! in its playlist's folders (`Traktor/Gigs/Set.nml`), each a small collection of its tracks
//! and a tree holding that one playlist, and beside them `collection.nml`, every track on
//! the key with the key's whole playlist tree.
//!
//! Everything is written from the key's final state (its `export.pdb`), so tracks and
//! playlists carried over from an earlier export are in the collection too. The audio is the
//! copy already on the key; nothing is copied twice.
//!
//! `LOCATION` names the volume the file is on: on macOS and Linux the name of the mount
//! point holding the key, spelled as the system lists it, with `DIR` from that volume's
//! root; on Windows the drive letter. Every `PRIMARYKEY` is the `LOCATION`'s volume, folder
//! and file joined, so the two always agree.
//!
//! Times are the collection's: the library's timeline with, for an MP3, the stretch our
//! decoder trims from the start (the header frame and encoder delay) added back, the way the
//! library takes it off when it reads a collection.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use fades_formats::mpeg;
use fades_formats::nml::Location;
use fades_formats::xml::{Element, write_element};
use sha2::{Digest, Sha256};

use crate::cue_types::{CUE_GRID, collection_kind, collection_name};
use crate::key_read::{AnalysisSource, KeyAnalysis, KeyCue, KeyLibrary, KeyTrack};
use crate::m3u::{PlaylistKey, filename_for, folder_for, remove_flat_leftovers};
use crate::{Result, io_error, write_atomic_if_changed};

/// Where the NML files go on the key.
pub const NML_DIRNAME: &str = "Traktor";
pub const EXTENSION: &str = ".nml";
/// The whole collection, beside the playlists. A playlist of that name is written as
/// `collection (2).nml`.
pub const COLLECTION_NAME: &str = "collection.nml";
pub const VERSION: &str = "20";
/// In every file written here, after the declaration: the comment earlier
/// keys carry, so a stale copy on those is tidied too.
pub const MARKER: &str = "<!-- Written by Track Kommander -->";
const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>";
/// The volume name used when the key's mount point has none.
const NAMELESS_VOLUME: &str = "Macintosh HD";

/// The volume a key is on, as `LOCATION` names it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyVolume {
    /// The mount point's name, or the drive letter (`E:`) on Windows.
    pub name: String,
    /// The folders from the volume's root down to the export's destination; empty when
    /// the destination is the key's root.
    pub dest_folders: Vec<String>,
}

impl KeyVolume {
    /// The volume holding `dest`, as this system sees it.
    pub fn of(dest: &Path) -> Self {
        if cfg!(windows) {
            let anchor = match dest.components().next() {
                Some(Component::Prefix(p)) => p.as_os_str().to_string_lossy().into_owned(),
                _ => String::new(),
            };
            drive_volume(&anchor, normal_parts(dest))
        } else {
            mount_volume(dest, &is_mount_point, &|p| list_dir(p))
        }
    }
}

fn normal_parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// The volume of a Windows path: its drive (`anchor`, as the path starts, `E:` or
/// `\\?\E:`) and the folders below the drive's root.
pub fn drive_volume(anchor: &str, dest_folders: Vec<String>) -> KeyVolume {
    let drive = anchor
        .trim_start_matches(r"\\?\")
        .trim_end_matches(['\\', '/']);
    KeyVolume {
        name: drive.to_uppercase(),
        dest_folders,
    }
}

/// The mount point holding `dest`, named as its parent folder lists it: a key named `KEY`
/// can be opened as `/Volumes/Key`, and a collection matches the name as listed.
pub fn mount_volume(
    dest: &Path,
    is_mount: &dyn Fn(&Path) -> bool,
    list: &dyn Fn(&Path) -> Option<Vec<String>>,
) -> KeyVolume {
    let mut mount = dest;
    while !is_mount(mount) {
        match mount.parent() {
            Some(parent) => mount = parent,
            None => break,
        }
    }
    let name = listed_name(mount, list);
    KeyVolume {
        name: if name.is_empty() {
            NAMELESS_VOLUME.to_owned()
        } else {
            name
        },
        dest_folders: dest
            .strip_prefix(mount)
            .map_or_else(|_| Vec::new(), normal_parts),
    }
}

fn listed_name(path: &Path, list: &dyn Fn(&Path) -> Option<Vec<String>>) -> String {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let Some(listed) = path.parent().and_then(list) else {
        return name;
    };
    if listed.contains(&name) {
        return name;
    }
    let folded: Vec<&String> = listed
        .iter()
        .filter(|n| n.to_lowercase() == name.to_lowercase())
        .collect();
    match folded.as_slice() {
        [only] => (*only).clone(),
        _ => name,
    }
}

fn list_dir(path: &Path) -> Option<Vec<String>> {
    let entries = std::fs::read_dir(path).ok()?;
    Some(
        entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
    )
}

/// Is `path` where a volume is mounted (its device differs from its parent's)?
#[cfg(unix)]
fn is_mount_point(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = path.parent() else {
        return true;
    };
    match (std::fs::metadata(path), std::fs::metadata(parent)) {
        (Ok(here), Ok(above)) => here.dev() != above.dev() || here.ino() == above.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_mount_point(path: &Path) -> bool {
    path.parent().is_none()
}

/// A name in `LOCATION`: a literal `:` is written `//`.
fn encoded(part: &str) -> String {
    part.replace(':', "//")
}

/// The `LOCATION` of the file the player sees as `device_path`.
pub fn location_of(volume: &KeyVolume, device_path: &str) -> Location {
    let mut parts: Vec<&str> = volume.dest_folders.iter().map(String::as_str).collect();
    parts.extend(device_path.split('/').filter(|p| !p.is_empty()));
    let file = parts.pop().unwrap_or_default();
    let dir = parts.iter().fold(String::from("/:"), |mut dir, p| {
        dir.push_str(&encoded(p));
        dir.push_str("/:");
        dir
    });
    Location {
        dir,
        file: encoded(file),
        volume: volume.name.clone(),
        volume_id: Some(volume.name.clone()),
    }
}

/// How much later than ours the collection's positions are in the file at `path`: an
/// MP3's header frame and encoder delay, which our decoder trims. 0 for anything else.
pub fn untrimmed_lead_ms(path: &Path) -> f64 {
    let is_mp3 = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    if !is_mp3 {
        return 0.0;
    }
    read_prefix(path)
        .and_then(|bytes| mpeg::stream_start(&bytes))
        .map_or(0.0, |s| s.untrimmed_lead_s() * 1000.0)
}

/// The first bytes of the audio, past any `ID3v2` tag so cover art is not read.
fn read_prefix(path: &Path) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = Vec::new();
    file.by_ref()
        .take(mpeg::ID3_HEADER_LEN as u64)
        .read_to_end(&mut head)
        .ok()?;
    file.seek(SeekFrom::Start(mpeg::id3v2_len(&head) as u64))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(mpeg::SCAN_LEN as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn num(value: f64) -> String {
    format!("{value:.6}")
}

/// `YYYY-MM-DD` as a collection writes a date, `YYYY/M/D`.
pub fn collection_date(iso: &str) -> Option<String> {
    let mut parts = iso.trim().splitn(3, '-').map(str::parse::<u32>);
    let (Some(Ok(y)), Some(Ok(m)), Some(Ok(d))) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    Some(format!("{y}/{m}/{d}"))
}

fn info(t: &KeyTrack) -> Element {
    let mut attrs: Vec<(&str, String)> = Vec::new();
    if t.bitrate_kbps > 0 {
        attrs.push(("BITRATE", (u64::from(t.bitrate_kbps) * 1000).to_string()));
    }
    for (attr, value) in [
        ("GENRE", &t.genre),
        ("LABEL", &t.label),
        ("COMMENT", &t.comment),
    ] {
        if !value.is_empty() {
            attrs.push((attr, value.clone()));
        }
    }
    if t.duration_s > 0 {
        attrs.push(("PLAYTIME", t.duration_s.to_string()));
        attrs.push(("PLAYTIME_FLOAT", num(f64::from(t.duration_s))));
    }
    if t.stars > 0 {
        attrs.push(("RANKING", t.rating().to_string()));
    }
    if let Some(date) = collection_date(&t.date_added) {
        attrs.push(("IMPORT_DATE", date));
    }
    Element::new("INFO", &attrs)
}

/// One `CUE_V2`: `hotcue` -1 for none.
fn cue_v2(cue: &KeyCue, kind: i32, start_ms: f64, hotcue: i32) -> Element {
    let name = collection_name(cue.kind, &cue.name);
    let name = if name.is_empty() {
        crate::track::UNNAMED_CUE.to_owned()
    } else {
        name
    };
    let mut attrs = vec![
        ("NAME", name),
        ("DISPL_ORDER", "0".to_owned()),
        ("TYPE", kind.to_string()),
        ("START", num(start_ms)),
        ("LEN", num(cue.len_ms.max(0.0))),
        ("REPEATS", "-1".to_owned()),
        ("HOTCUE", hotcue.to_string()),
    ];
    if let Some((r, g, b)) = cue.rgb {
        attrs.push(("COLOR", format!("#{r:02X}{g:02X}{b:02X}")));
    }
    Element::new("CUE_V2", &attrs)
}

/// The grid marker and the cues of `analysis`, positions moved later by `lead_ms`: the
/// marker first, then hot cues by slot, then memory cues by time.
fn cue_elements(analysis: &KeyAnalysis, bpm: Option<f64>, lead_ms: f64) -> Vec<Element> {
    let mut out = Vec::new();
    if let (Some(first), Some(bpm)) = (analysis.first_beat_ms, bpm.filter(|b| *b > 0.0)) {
        let mut grid = cue_v2(&KeyCue::default(), CUE_GRID, first + lead_ms, -1);
        grid.children
            .push(Element::new("GRID", &[("BPM", num(bpm))]));
        out.push(grid);
    }
    let mut cues: Vec<&KeyCue> = analysis.cues.iter().collect();
    cues.sort_by(|a, b| {
        (a.hotcue.is_none(), a.hotcue)
            .cmp(&(b.hotcue.is_none(), b.hotcue))
            .then(a.start_ms.total_cmp(&b.start_ms))
    });
    for c in cues {
        let kind = collection_kind(c.kind, c.len_ms);
        let slot = c.hotcue.map_or(-1, i32::from);
        out.push(cue_v2(c, kind, c.start_ms + lead_ms, slot));
    }
    out
}

/// A track's `ENTRY`, laid out as a collection writes one: `LOCATION`, `ALBUM`, `INFO`,
/// `TEMPO`, `MUSICAL_KEY`, then the grid marker and the cues. `lead_ms` moves every position
/// from the library's timeline to the collection's.
pub fn entry(
    t: &KeyTrack,
    analysis: Option<&KeyAnalysis>,
    lead_ms: f64,
    location: &Location,
) -> Element {
    let mut attrs = Vec::new();
    let title = if t.title.is_empty() {
        Path::new(&location.file)
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    } else {
        t.title.clone()
    };
    if !title.is_empty() {
        attrs.push(("TITLE", title));
    }
    if !t.artist.is_empty() {
        attrs.push(("ARTIST", t.artist.clone()));
    }
    let mut out = Element::new("ENTRY", &attrs);
    out.children.push(Element::new(
        "LOCATION",
        &[
            ("DIR", location.dir.clone()),
            ("FILE", location.file.clone()),
            ("VOLUME", location.volume.clone()),
            (
                "VOLUMEID",
                location
                    .volume_id
                    .clone()
                    .unwrap_or_else(|| location.volume.clone()),
            ),
        ],
    ));
    if !t.album.is_empty() {
        out.children
            .push(Element::new("ALBUM", &[("TITLE", t.album.clone())]));
    }
    out.children.push(info(t));
    let bpm = analysis.and_then(|a| a.bpm).or(t.bpm).filter(|b| *b > 0.0);
    if let Some(bpm) = bpm {
        out.children.push(Element::new(
            "TEMPO",
            &[("BPM", num(bpm)), ("BPM_QUALITY", num(100.0))],
        ));
    }
    if let Some(key) = t.key {
        out.children.push(Element::new(
            "MUSICAL_KEY",
            &[("VALUE", key.value().to_string())],
        ));
    }
    if let Some(a) = analysis {
        out.children.extend(cue_elements(a, bpm, lead_ms));
    }
    out
}

/// A stable id for a playlist: its volume, place and how many before it share that place.
fn uuid_for(volume: &str, key: &PlaylistKey, occurrence: usize) -> String {
    let mut text = String::from(volume);
    for part in key.folders.iter().chain(std::iter::once(&key.name)) {
        text.push('\u{1f}');
        text.push_str(part);
    }
    let _ = write!(text, "\u{1f}{occurrence}");
    Sha256::digest(text.as_bytes())[..16]
        .iter()
        .fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

fn playlist_node(name: &str, keys: &[String], uuid: String) -> Element {
    let mut list = Element::new(
        "PLAYLIST",
        &[
            ("ENTRIES", keys.len().to_string()),
            ("TYPE", "LIST".to_owned()),
            ("UUID", uuid),
        ],
    );
    for key in keys {
        let mut item = Element::new("ENTRY", &[]);
        item.children.push(Element::new(
            "PRIMARYKEY",
            &[("TYPE", "TRACK".to_owned()), ("KEY", key.clone())],
        ));
        list.children.push(item);
    }
    let mut node = Element::new(
        "NODE",
        &[("TYPE", "PLAYLIST".to_owned()), ("NAME", name.to_owned())],
    );
    node.children.push(list);
    node
}

fn folder_node(name: &str, children: Vec<Element>) -> Element {
    let mut node = Element::new(
        "NODE",
        &[("TYPE", "FOLDER".to_owned()), ("NAME", name.to_owned())],
    );
    let mut sub = Element::new("SUBNODES", &[("COUNT", children.len().to_string())]);
    sub.children = children;
    node.children.push(sub);
    node
}

/// One playlist in a tree: its place, the primary keys of its tracks in order, its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeList {
    pub key: PlaylistKey,
    pub keys: Vec<String>,
    pub uuid: String,
}

enum Item<'a> {
    Folder(&'a str, Vec<Item<'a>>),
    List(&'a TreeList),
}

fn insert<'a>(items: &mut Vec<Item<'a>>, folders: &'a [String], list: &'a TreeList) {
    let Some((first, rest)) = folders.split_first() else {
        items.push(Item::List(list));
        return;
    };
    let at = items
        .iter()
        .position(|i| matches!(i, Item::Folder(n, _) if *n == first.as_str()))
        .unwrap_or_else(|| {
            items.push(Item::Folder(first, Vec::new()));
            items.len() - 1
        });
    if let Item::Folder(_, inner) = &mut items[at] {
        insert(inner, rest, list);
    }
}

fn nodes(items: &[Item]) -> Vec<Element> {
    items
        .iter()
        .map(|i| match i {
            Item::Folder(name, inner) => folder_node(name, nodes(inner)),
            Item::List(l) => playlist_node(&l.key.name, &l.keys, l.uuid.clone()),
        })
        .collect()
}

/// The `$ROOT` folder holding `lists` in their folders, in the order given.
pub fn tree(lists: &[TreeList]) -> Element {
    let mut items = Vec::new();
    for l in lists {
        insert(&mut items, &l.key.folders, l);
    }
    folder_node("$ROOT", nodes(&items))
}

/// A whole file: the `ENTRY` of each track and the playlist tree.
pub fn document(entries: &[Element], root: Element) -> String {
    let mut nml = Element::new("NML", &[("VERSION", VERSION.to_owned())]);
    nml.children.push(Element::new(
        "HEAD",
        &[
            ("COMPANY", "www.native-instruments.com".to_owned()),
            ("PROGRAM", "Traktor".to_owned()),
        ],
    ));
    nml.children.push(Element::new("MUSICFOLDERS", &[]));
    let mut collection = Element::new("COLLECTION", &[("ENTRIES", entries.len().to_string())]);
    collection.children = entries.to_vec();
    nml.children.push(collection);
    nml.children
        .push(Element::new("SETS", &[("ENTRIES", "0".to_owned())]));
    let mut playlists = Element::new("PLAYLISTS", &[]);
    playlists.children.push(root);
    nml.children.push(playlists);
    nml.children.push(Element::new("INDEXING", &[]));
    let mut out = format!("{DECLARATION}\n{MARKER}\n");
    write_element(&nml, &mut out);
    out
}

/// What [`write_from_key`] wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Written {
    pub collection: PathBuf,
    pub playlists: Vec<PathBuf>,
}

/// Each track's `ENTRY` and primary key, in the library's order.
fn entries_of(
    dest: &Path,
    lib: &KeyLibrary,
    volume: &KeyVolume,
    analysis: &dyn AnalysisSource,
) -> (Vec<Element>, Vec<String>) {
    lib.tracks
        .iter()
        .map(|t| {
            let location = location_of(volume, &t.device_path);
            let lead = untrimmed_lead_ms(&dest.join(t.device_path.trim_start_matches('/')));
            let found = analysis.analysis(t);
            (
                entry(t, found.as_ref(), lead, &location),
                location.primary_key(),
            )
        })
        .unzip()
}

/// Writes `Traktor/collection.nml` (every track on the key, the whole tree) and a file for
/// each playlist of the key that this export names (`named`) and that has tracks, from the
/// key's `export.pdb` at `pdb`. Files of playlists this export does not name are left alone.
pub fn write_from_key(
    dest: &Path,
    pdb: &Path,
    named: &[PlaylistKey],
    volume: &KeyVolume,
    analysis: &dyn AnalysisSource,
) -> Result<Written> {
    let lib = KeyLibrary::read(pdb)?;
    let (entries, keys) = entries_of(dest, &lib, volume, analysis);
    let out_dir = dest.join(NML_DIRNAME);
    std::fs::create_dir_all(&out_dir).map_err(io_error(&out_dir))?;
    let mut seen: HashMap<&PlaylistKey, usize> = HashMap::new();
    let lists: Vec<TreeList> = lib
        .playlists
        .iter()
        .map(|p| {
            let n = seen.entry(&p.key).or_default();
            *n += 1;
            TreeList {
                key: p.key.clone(),
                keys: p.tracks.iter().map(|&i| keys[i].clone()).collect(),
                uuid: uuid_for(&volume.name, &p.key, *n),
            }
        })
        .collect();
    let collection = out_dir.join(COLLECTION_NAME);
    write_atomic_if_changed(&collection, document(&entries, tree(&lists)).as_bytes())?;
    let mut taken: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    taken
        .entry(out_dir.clone())
        .or_default()
        .insert(COLLECTION_NAME.to_lowercase());
    let mut playlists = Vec::new();
    for (p, list) in lib.playlists.iter().zip(&lists) {
        if p.tracks.is_empty() || !named.contains(&p.key) {
            continue;
        }
        let mut members: Vec<usize> = Vec::new();
        for &i in &p.tracks {
            if !members.contains(&i) {
                members.push(i);
            }
        }
        let own: Vec<Element> = members.iter().map(|&i| entries[i].clone()).collect();
        let single = TreeList {
            key: PlaylistKey {
                folders: Vec::new(),
                name: p.key.name.clone(),
            },
            ..list.clone()
        };
        let folder = folder_for(&out_dir, &p.key);
        let name = filename_for(
            &p.key.name,
            taken.entry(folder.clone()).or_default(),
            EXTENSION,
        );
        std::fs::create_dir_all(&folder).map_err(io_error(&folder))?;
        let target = folder.join(name);
        write_atomic_if_changed(&target, document(&own, tree(&[single])).as_bytes())?;
        playlists.push(target);
    }
    let mut written = playlists.clone();
    written.push(collection.clone());
    remove_flat_leftovers(&out_dir, &written, MARKER);
    Ok(Written {
        collection,
        playlists,
    })
}

#[cfg(test)]
#[path = "nml_out_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "nml_agreement_tests.rs"]
mod agreement;

//! The one list of folders offered wherever music needs a folder (adding a
//! collection another device shares, a collection's "Received music goes
//! to…"): likeliest first, each a full path, the first one the default.
//!
//! - iPhone and iPad: the app's own folder in the Files app ("In Fades"),
//!   then a folder in each collection's first folder, then the folders
//!   picked before, then "Somewhere else…".
//! - Elsewhere: the Fades folder of the music folder, the music folder
//!   itself, a folder in each collection's first folder, the music folder
//!   of each connected external drive (with its free space), then "Other
//!   folder…".
//!
//! Each place gets a folder named after the collection, made safe for
//! every system.

use std::path::{Path, PathBuf};

/// Whether this is an iPhone or iPad: the places offered differ there (a
/// question of where files may go, not of sizes).
#[cfg(target_os = "ios")]
pub(crate) const IOS: bool = true;
#[cfg(not(target_os = "ios"))]
pub(crate) const IOS: bool = false;

/// The words of the choice that opens the system's folder picker.
pub(crate) fn elsewhere_label() -> &'static str {
    if IOS {
        "Somewhere else…"
    } else {
        "Other folder…"
    }
}

/// What a choice is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The default folder.
    Default,
    /// The music folder itself.
    Music,
    /// Inside a collection's first folder (its name).
    Collection(String),
    /// On a connected external drive, with its free space when known.
    Drive(Option<u64>),
    /// Inside a folder picked before.
    Picked,
    /// Pick a folder with the system's picker.
    Elsewhere,
}

/// One folder offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub kind: Kind,
    /// The folder (empty for `Elsewhere`).
    pub path: PathBuf,
}

/// What the list is made from (read from the system by [`places_here`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Places {
    pub ios: bool,
    /// The default folder (`received::destination::default_root`).
    pub default_root: PathBuf,
    /// The music folder (none on iOS).
    pub music: Option<PathBuf>,
    /// Each collection's name and first folder.
    pub collections: Vec<(String, PathBuf)>,
    /// Each connected external drive's root and free space.
    pub drives: Vec<(PathBuf, Option<u64>)>,
    /// The folders picked before (iOS keeps access to them).
    pub picked: Vec<PathBuf>,
}

/// `name` as a folder name.
fn folder_name(name: &str) -> String {
    fades_library::received::rules::clean_part(name)
        .unwrap_or_else(|| crate::collections::FIRST.to_owned())
}

/// The folder for a collection called `name` inside a folder picked with
/// the system's picker.
pub(crate) fn named_in(picked: &Path, name: &str) -> PathBuf {
    picked.join(folder_name(name))
}

/// The folders offered for a collection called `name`, likeliest first;
/// the first is the default. Each path once.
pub(crate) fn choices(name: &str, places: &Places) -> Vec<Choice> {
    let part = folder_name(name);
    let mut out: Vec<Choice> = Vec::new();
    let mut add = |kind: Kind, path: PathBuf| {
        if !out.iter().any(|c| c.path == path) {
            out.push(Choice { kind, path });
        }
    };
    add(Kind::Default, places.default_root.join(&part));
    if !places.ios
        && let Some(music) = &places.music
    {
        add(Kind::Music, music.join(&part));
    }
    for (collection, folder) in &places.collections {
        add(Kind::Collection(collection.clone()), folder.join(&part));
    }
    if places.ios {
        for folder in &places.picked {
            add(Kind::Picked, folder.join(&part));
        }
    } else {
        for (root, free) in &places.drives {
            add(Kind::Drive(*free), root.join("Music").join(&part));
        }
    }
    out.push(Choice {
        kind: Kind::Elsewhere,
        path: PathBuf::new(),
    });
    out
}

/// The roots of the connected external drives: on a Mac the volumes but
/// the start-up one, on Linux the mounts under `/media/<user>` and
/// `/run/media/<user>`, on Windows the drive letters but the system's.
pub(crate) fn drives() -> Vec<PathBuf> {
    let listed = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect()
    };
    if cfg!(target_os = "macos") {
        let boot = Path::new("/").canonicalize().ok();
        listed(Path::new("/Volumes"))
            .into_iter()
            .filter(|p| p.canonicalize().ok() != boot)
            .collect()
    } else if cfg!(target_os = "windows") {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        ('D'..='Z')
            .map(|l| format!("{l}:"))
            .filter(|d| !d.eq_ignore_ascii_case(&system))
            .map(|d| PathBuf::from(format!("{d}\\")))
            .filter(|p| p.is_dir())
            .collect()
    } else if IOS {
        Vec::new()
    } else {
        let user = std::env::var("USER").unwrap_or_default();
        if user.is_empty() {
            return Vec::new();
        }
        let mut out = listed(&Path::new("/media").join(&user));
        out.extend(listed(&Path::new("/run/media").join(&user)));
        out
    }
}

/// The places on this device now, for the collections `collections`.
pub(crate) fn places_here(collections: &crate::collections::Collections) -> Places {
    let ios = IOS;
    Places {
        ios,
        default_root: crate::received::destination::default_root(),
        music: (!ios).then(crate::dirs::user_music),
        collections: collections
            .list()
            .iter()
            .filter_map(|c| Some((c.name.clone(), c.folders.first()?.clone())))
            .collect(),
        drives: drives()
            .into_iter()
            .map(|d| {
                let free = crate::wifi_sync::space::free_bytes(&d);
                (d, free)
            })
            .collect(),
        picked: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(ios: bool) -> Places {
        Places {
            ios,
            default_root: PathBuf::from("/home/Music/Fades"),
            music: Some(PathBuf::from("/home/Music")),
            collections: vec![
                ("Tracks".to_owned(), PathBuf::from("/home/Music/Tracks")),
                ("Same".to_owned(), PathBuf::from("/home/Music/Fades")),
            ],
            drives: vec![(PathBuf::from("/Volumes/USB"), Some(9))],
            picked: vec![PathBuf::from("/picked")],
        }
    }

    #[test]
    fn a_desktop_offers_the_default_first_then_music_collections_drives_and_other() {
        let got = choices("Vari/BPM", &places(false));
        let kinds: Vec<&Kind> = got.iter().map(|c| &c.kind).collect();
        assert_eq!(
            kinds,
            [
                &Kind::Default,
                &Kind::Music,
                &Kind::Collection("Tracks".to_owned()),
                &Kind::Drive(Some(9)),
                &Kind::Elsewhere
            ],
            "a place listed already is not listed twice"
        );
        assert_eq!(got[0].path.parent(), Some(Path::new("/home/Music/Fades")));
        assert_eq!(got[0].path.components().count(), 5, "one safe folder name");
        assert!(got[3].path.starts_with("/Volumes/USB/Music"));
    }

    #[test]
    fn an_iphone_offers_in_fades_first_then_collections_picked_and_elsewhere() {
        let got = choices("Tracks", &places(true));
        let kinds: Vec<&Kind> = got.iter().map(|c| &c.kind).collect();
        assert_eq!(
            kinds,
            [
                &Kind::Default,
                &Kind::Collection("Tracks".to_owned()),
                &Kind::Picked,
                &Kind::Elsewhere
            ]
        );
        assert_eq!(got[2].path, PathBuf::from("/picked/Tracks"));
    }
}

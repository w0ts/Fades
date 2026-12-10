//! The rules of bringing audio over (Wi-Fi sync, stage 2) that need no
//! network and no screen: what a set of kept playlists comes to (tracks,
//! size, what is here already), when the user is asked first, whether the
//! device has room, and how the copies are named and told about. Each is
//! tested next to it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use fades_library::remote::RemoteListing;

use crate::i18n::tr;

/// Room that has to be left over besides the audio itself (200 MB), for the
/// library, the system and the estimate being a little off.
pub(crate) const SPACE_MARGIN: u64 = 200_000_000;

/// A track still to bring over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub uid: String,
    pub artist: String,
    pub title: String,
    /// The audio file's size in bytes as the computer listed it; 0 when it did not.
    pub size: u64,
}

impl Item {
    /// How the track reads on a screen.
    pub fn label(&self) -> String {
        match (self.artist.is_empty(), self.title.is_empty()) {
            (false, false) => format!("{} - {}", self.artist, self.title),
            (true, false) => self.title.clone(),
            (false, true) => self.artist.clone(),
            (true, true) => tr("a track").to_owned(),
        }
    }
}

/// What bringing the audio of some playlists over comes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Tracks whose audio is not on this device, each once, in the order of the lists.
    pub items: Vec<Item>,
    /// Tracks of the lists whose audio is here already (found by identity).
    pub here: usize,
    /// Items whose size is not known: the sum below is short by their size.
    pub unknown: usize,
    /// The sum of the items' sizes.
    pub bytes: u64,
}

/// The plan of one or more playlists, one track once however many lists
/// hold it. A listing with a local track is here already.
pub(crate) fn plan_of<'a>(lists: impl IntoIterator<Item = &'a [RemoteListing]>) -> Plan {
    let mut seen = HashSet::new();
    let mut plan = Plan::default();
    for listing in lists.into_iter().flatten() {
        if !seen.insert(listing.track.uid.as_str()) {
            continue;
        }
        if listing.local_id.is_some() {
            plan.here += 1;
            continue;
        }
        let size = listing
            .track
            .filesize_kib
            .and_then(|kib| u64::try_from(kib).ok())
            .map_or(0, |kib| kib.saturating_mul(1024));
        if size == 0 {
            plan.unknown += 1;
        }
        plan.bytes = plan.bytes.saturating_add(size);
        plan.items.push(Item {
            uid: listing.track.uid.clone(),
            artist: listing.track.artist.clone(),
            title: listing.track.title.clone(),
            size,
        });
    }
    plan
}

/// What the free space says about copying `bytes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    Enough,
    /// The device cannot tell (a platform without the call): the copy goes
    /// on and a full disk stops it cleanly.
    Unknown,
    Short {
        free: u64,
        needed: u64,
    },
}

pub(crate) fn check_space(free: Option<u64>, bytes: u64) -> Space {
    let needed = bytes.saturating_add(SPACE_MARGIN);
    match free {
        None => Space::Unknown,
        Some(free) if free >= needed => Space::Enough,
        Some(free) => Space::Short { free, needed },
    }
}

/// The user's words for [`Space::Short`].
pub(crate) fn short_text(free: u64, needed: u64) -> String {
    format!(
        "{} {} {} {}.",
        tr("Not enough space on this device: it has"),
        size_text(free),
        tr("free and the copy needs about"),
        size_text(needed)
    )
}

/// `1_234_000` as "1.2 MB" (decimal units, as the system shows them).
pub(crate) fn size_text(bytes: u64) -> String {
    const UNITS: [(&str, u64); 3] = [("GB", 1_000_000_000), ("MB", 1_000_000), ("KB", 1_000)];
    for (unit, size) in UNITS {
        if bytes >= size {
            let tenths = bytes * 10 / size;
            return if tenths >= 100 {
                format!("{} {unit}", tenths / 10)
            } else {
                format!("{}.{} {unit}", tenths / 10, tenths % 10)
            };
        }
    }
    format!("{bytes} B")
}

/// A piece of a file or folder name: no path separators, no characters a
/// file system refuses, no control characters, no runs of spaces, no dots
/// or spaces at the ends, at most 80 characters.
pub(crate) fn clean_name(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let bad =
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
        let c = if bad { ' ' } else { c };
        if c == ' ' && out.ends_with(' ') {
            continue;
        }
        out.push(c);
    }
    let trimmed: String = out.trim_matches([' ', '.']).chars().take(80).collect();
    trimmed.trim_end().to_owned()
}

/// The folder the audio received from a person goes into, inside the
/// imports folder: "Received from <name>".
pub(crate) fn giver_folder(name: &str) -> String {
    let name = clean_name(name);
    if name.is_empty() {
        "Received from someone".to_owned()
    } else {
        format!("Received from {name}")
    }
}

/// The name of a copied file: "Artist - Title.ext". `ext` is the file's own
/// (already safe: letters and digits); the name never holds a separator.
pub(crate) fn file_name(artist: &str, title: &str, ext: &str) -> String {
    let (artist, title) = (clean_name(artist), clean_name(title));
    let stem = match (artist.is_empty(), title.is_empty()) {
        (false, false) => format!("{artist} - {title}"),
        (true, false) => title,
        (false, true) => artist,
        (true, true) => "Track".to_owned(),
    };
    if ext.is_empty() {
        stem
    } else {
        format!("{stem}.{ext}")
    }
}

/// `dir/name`, or `dir/stem 2.ext`, `dir/stem 3.ext`... the first that is not `taken`.
pub(crate) fn free_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (2..=u32::MAX)
        .map(|n| dir.join(format!("{stem} {n}{ext}")))
        .find(|p| !taken(p))
        .unwrap_or(first)
}

/// The closest folder of `path` that exists, for asking how much room there
/// is where the copies will go.
pub(crate) fn existing_ancestor(path: &Path) -> &Path {
    path.ancestors()
        .find(|p| p.exists())
        .unwrap_or_else(|| Path::new("."))
}

#[cfg(test)]
mod tests {
    use fades_library::remote::RemoteTrack;

    use super::*;

    fn listing(uid: &str, kib: Option<i64>, here: bool) -> RemoteListing {
        RemoteListing {
            row: 1,
            track: RemoteTrack {
                uid: uid.to_owned(),
                artist: "Artist".into(),
                title: format!("Title {uid}"),
                filesize_kib: kib,
                ..RemoteTrack::default()
            },
            local_id: here.then_some(7),
        }
    }

    #[test]
    fn a_plan_counts_what_is_missing_once_and_what_is_here() {
        let one = [
            listing("a", Some(7000), false),
            listing("b", Some(1000), true),
            listing("c", None, false),
        ];
        let two = [
            listing("a", Some(7000), false),
            listing("d", Some(3000), false),
        ];
        let alone = plan_of([one.as_slice()]);
        assert_eq!((alone.items.len(), alone.here, alone.unknown), (2, 1, 1));
        assert_eq!(alone.bytes, 7000 * 1024);
        // A track in both lists counts once.
        let both = plan_of([one.as_slice(), two.as_slice()]);
        let uids: Vec<&str> = both.items.iter().map(|i| i.uid.as_str()).collect();
        assert_eq!(uids, ["a", "c", "d"]);
        assert_eq!(both.bytes, (7000 + 3000) * 1024);
        assert_eq!(plan_of([]), Plan::default());
    }

    #[test]
    fn room_is_checked_with_a_margin_and_unknown_room_goes_on() {
        assert_eq!(check_space(None, 1_000_000_000), Space::Unknown);
        assert_eq!(
            check_space(Some(10_000_000_000), 1_000_000_000),
            Space::Enough
        );
        assert_eq!(
            check_space(Some(1_000_000_000), 1_000_000_000),
            Space::Short {
                free: 1_000_000_000,
                needed: 1_000_000_000 + SPACE_MARGIN
            }
        );
        assert_eq!(check_space(Some(SPACE_MARGIN), 0), Space::Enough);
        assert!(short_text(1_000_000_000, 2_000_000_000).contains("1.0 GB"));
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(1_500), "1.5 KB");
        assert_eq!(size_text(7_340_032), "7.3 MB");
        assert_eq!(size_text(500_000_000), "500 MB");
        assert_eq!(size_text(1_234_000_000), "1.2 GB");
    }

    #[test]
    fn names_never_hold_a_separator_or_a_walk_out_of_the_folder() {
        assert_eq!(file_name("Artist", "Title", "flac"), "Artist - Title.flac");
        assert_eq!(file_name("", "Title", "mp3"), "Title.mp3");
        assert_eq!(file_name("", "", ""), "Track");
        let hostile = file_name("../../etc", "a/b\\c:d*e?f\"g<h>i|j\u{7}", "mp3");
        assert!(!hostile.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']));
        assert!(!hostile.contains(".."), "{hostile}");
        assert_eq!(clean_name("  ..hidden.. "), "hidden");
        assert_eq!(clean_name("a   b"), "a b");
        assert!(clean_name(&"x".repeat(500)).chars().count() <= 80);
        assert_eq!(giver_folder("Sam"), "Received from Sam");
        assert_eq!(giver_folder("../../x/y"), "Received from x y");
        assert_eq!(giver_folder(" . "), "Received from someone");
    }

    #[test]
    fn a_taken_name_gets_a_number_before_its_extension() {
        let dir = Path::new("/imports/From Mac");
        let taken: HashSet<PathBuf> = [
            dir.join("A - B.mp3"),
            dir.join("A - B 2.mp3"),
            dir.join("Plain"),
        ]
        .into();
        let taken = |p: &Path| taken.contains(p);
        assert_eq!(free_path(dir, "C.mp3", taken), dir.join("C.mp3"));
        assert_eq!(free_path(dir, "A - B.mp3", taken), dir.join("A - B 3.mp3"));
        assert_eq!(free_path(dir, "Plain", taken), dir.join("Plain 2"));
    }

    #[test]
    fn the_room_is_asked_where_the_files_will_go_or_the_nearest_folder_that_exists() {
        let here = std::env::temp_dir();
        assert_eq!(existing_ancestor(&here.join("not/yet/made")), here);
        assert_eq!(existing_ancestor(&here), here);
    }

    #[test]
    fn an_item_reads_with_what_the_computer_gave() {
        let item = |artist: &str, title: &str| Item {
            uid: "u".into(),
            artist: artist.into(),
            title: title.into(),
            size: 0,
        };
        assert_eq!(item("A", "T").label(), "A - T");
        assert_eq!(item("", "T").label(), "T");
        assert_eq!(item("", "").label(), "a track");
    }
}

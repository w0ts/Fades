//! The pure rules of received music: the place a sender gives a file, how
//! the receiver cleans it, the folder each sender gets, and where a file
//! goes when its name is taken. Nothing here reads or writes the disk;
//! whatever asks the file system is handed in.

use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization as _;

/// The most folder levels a place keeps, the file included.
pub const MAX_DEPTH: usize = 16;
/// About the most bytes a place takes in all (paths on Windows are short).
pub const MAX_PLACE_BYTES: usize = 200;
/// The most characters one part of a name keeps.
const PART_CHARS: usize = 80;
/// The folder name of a sender that gives no usable name.
const NAMELESS: &str = "Someone";
/// The file name of a track whose name cleans to nothing.
pub const NAMELESS_FILE: &str = "Track";

/// A piece of a file or folder name: no path separators, no characters a
/// file system refuses, no control characters, no runs of spaces, no dots
/// or spaces at the ends, at most 80 characters.
pub fn clean_name(text: &str) -> String {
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
    let trimmed: String = out
        .trim_matches([' ', '.'])
        .chars()
        .take(PART_CHARS)
        .collect();
    trimmed.trim_end().to_owned()
}

/// Whether `name` (or the part before its first dot) is a device name
/// Windows keeps for itself.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let upper = stem.to_ascii_uppercase();
    let numbered = |prefix: &str| {
        upper
            .strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
    };
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

/// One part of a place, made safe on every system: [`clean_name`] in NFC,
/// no leading dots (a hidden file, the sync engine's own names), and a
/// reserved device name gets `_` after its first word. `None` when nothing
/// is left.
pub fn clean_part(text: &str) -> Option<String> {
    let nfc: String = text.nfc().collect();
    let cleaned = clean_name(&nfc);
    let shown = cleaned.trim_start_matches(['.', ' ']).to_owned();
    if shown.is_empty() {
        return None;
    }
    if !reserved(&shown) {
        return Some(shown);
    }
    Some(match shown.split_once('.') {
        Some((stem, rest)) => format!("{stem}_.{rest}"),
        None => format!("{shown}_"),
    })
}

/// The place of the file at `path` on the sender, as sent to others: the
/// path relative to the outermost of `music_folders` that holds it, joined
/// with `/`. A file inside one of the sender's own destination folders
/// for receiving (`received`) keeps its place there (`Bob/Techno/a.mp3`
/// passes on as such). Any other
/// file: its name alone. The sender never moves or renames anything.
pub fn place_of(path: &str, music_folders: &[PathBuf], received: &[PathBuf]) -> String {
    let file = crate::drives::file_of(path);
    let relative = |root: &Path| file.strip_prefix(root).ok().map(Path::to_path_buf);
    let deepest = |roots: &[PathBuf]| {
        roots
            .iter()
            .filter(|f| !f.as_os_str().is_empty())
            .filter_map(|f| relative(f).map(|r| (f.components().count(), r)))
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, r)| r)
    };
    let inside = deepest(received).or_else(|| {
        music_folders
            .iter()
            .filter(|f| !f.as_os_str().is_empty())
            .filter_map(|f| relative(f).map(|r| (f.components().count(), r)))
            .min_by_key(|(depth, _)| *depth)
            .map(|(_, r)| r)
    });
    match inside.filter(|r| r.components().next().is_some()) {
        Some(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        None => file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
    }
}

/// `text` cut to at most `bytes` bytes, on a character boundary.
pub fn cut_bytes(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The file name part of a place: its stem cleaned (or "Track"), the
/// extension the file arrived with, and short enough to leave the place
/// under [`MAX_PLACE_BYTES`].
fn file_part(name: &str, ext: &str) -> String {
    file_name(name, ext, MAX_PLACE_BYTES)
}

/// The file name made of `name` (its own extension dropped) and `ext`: the
/// stem cleaned (or "Track"), in at most `room` bytes.
pub fn file_name(name: &str, ext: &str, room: usize) -> String {
    let ext = clean_name(ext);
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    let stem = clean_part(stem).unwrap_or_else(|| NAMELESS_FILE.to_owned());
    let tail = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    let stem = cut_bytes(&stem, room.saturating_sub(tail.len()));
    format!("{}{tail}", stem.trim_end_matches([' ', '.']))
}

/// The place a sender sent, cleaned here whatever it holds: split on `/`
/// only (a backslash is a character, cleaned away); empty, `.` and `..`
/// parts dropped; each part made safe ([`clean_part`]); at most
/// [`MAX_DEPTH`] levels and about [`MAX_PLACE_BYTES`] bytes (the deepest
/// folders go first); the file keeps the extension `ext` it arrived with.
/// `None` for an absolute place, a drive letter or nothing usable: the
/// caller uses [`fallback_place`].
pub fn safe_place(sent: &str, ext: &str) -> Option<Vec<String>> {
    if sent.starts_with('/') || sent.starts_with('\\') {
        return None;
    }
    let first = sent.split('/').next().unwrap_or_default();
    let drive = first.len() >= 2 && first.as_bytes()[1] == b':';
    if drive {
        return None;
    }
    let raw: Vec<&str> = sent
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    let (name, folders) = raw.split_last()?;
    let file = file_part(name, ext);
    let mut parts: Vec<String> = folders
        .iter()
        .filter_map(|f| clean_part(f))
        .take(MAX_DEPTH - 1)
        .collect();
    let size = |parts: &[String]| parts.iter().map(|p| p.len() + 1).sum::<usize>() + file.len();
    while !parts.is_empty() && size(&parts) > MAX_PLACE_BYTES {
        parts.pop();
    }
    parts.push(file);
    Some(parts)
}

/// The place of a file whose sender gave none: its own name, cleaned, with
/// the extension it arrived with.
pub fn fallback_place(name: &str, ext: &str) -> Vec<String> {
    vec![file_part(name, ext)]
}

/// The folder a sender's files go into, chosen once at its first arrival:
/// its name cleaned, or with the start of its ID when another sender has
/// that folder (`taken`, which compares without case), then a number.
pub fn sender_folder(name: &str, short_id: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = clean_part(name).unwrap_or_else(|| NAMELESS.to_owned());
    if !taken(&base) {
        return base;
    }
    let short = clean_part(short_id).unwrap_or_default();
    let with_id = if short.is_empty() {
        base.clone()
    } else {
        format!("{base} ({short})")
    };
    if !taken(&with_id) {
        return with_id;
    }
    (2..=u32::MAX)
        .map(|n| format!("{with_id} {n}"))
        .find(|f| !taken(f))
        .unwrap_or(with_id)
}

/// `dir/name`, or `dir/stem 2.ext`, `dir/stem 3.ext`... the first that is
/// not `taken`.
pub fn free_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    numbered_names(name, |n| format!(" {n}"))
        .map(|n| dir.join(n))
        .find(|p| !taken(p))
        .unwrap_or_else(|| dir.join(name))
}

/// The file name `name`, then the ones to try while it is taken: `number`
/// (from 2 on) goes between its stem and its extension.
pub fn numbered_names(name: &str, number: impl Fn(u32) -> String) -> impl Iterator<Item = String> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    std::iter::once(name.to_owned())
        .chain((2..=u32::MAX).map(move |n| format!("{stem}{}{ext}", number(n))))
}

/// What two names have in common when a file system that ignores case and
/// the way accents are written (macOS, Windows, iOS) takes them for one.
pub fn name_key(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).collect()
}

/// Where a received file goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Here: the path is free.
    Place(PathBuf),
    /// The file there is this track's already: link to it, drop the copy.
    Already(PathBuf),
}

/// Where the file of a track goes in the sender's folder `dir`, at
/// `place`: there when it is free, nowhere new when the file there is this
/// track's already (`is_this_track`), else under a free name beside it.
/// `exists` asks the file system, so a volume that ignores case is handled.
pub fn target(
    dir: &Path,
    place: &[String],
    exists: impl Fn(&Path) -> bool,
    is_this_track: impl Fn(&Path) -> bool,
) -> Target {
    let path = place.iter().fold(dir.to_path_buf(), |p, part| p.join(part));
    if !exists(&path) {
        return Target::Place(path);
    }
    if is_this_track(&path) {
        return Target::Already(path);
    }
    let parent = path.parent().unwrap_or(dir).to_path_buf();
    let name = place.last().cloned().unwrap_or_default();
    Target::Place(free_path(&parent, &name, exists))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn numbered_names_keep_the_extension() {
        let names = |name| {
            numbered_names(name, |n| format!(" ({n})"))
                .take(3)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("a.b.mp3"), ["a.b.mp3", "a.b (2).mp3", "a.b (3).mp3"]);
        assert_eq!(names("Folder"), ["Folder", "Folder (2)", "Folder (3)"]);
    }

    #[test]
    fn names_compare_without_case_and_accent_form() {
        assert_eq!(name_key("CAFE\u{301}.MP3"), name_key("caf\u{e9}.mp3"));
        assert_ne!(name_key("a.mp3"), name_key("b.mp3"));
    }

    fn folders(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_place_is_the_path_inside_the_outermost_music_folder() {
        let music = folders(&["/m/Music", "/m/Music/Techno", "/other"]);
        assert_eq!(
            place_of("/m/Music/Techno/2024/a.mp3", &music, &[]),
            "Techno/2024/a.mp3",
            "the outermost folder that holds it"
        );
        assert_eq!(place_of("/other/b.flac", &music, &[]), "b.flac");
        assert_eq!(
            place_of("/elsewhere/x/c.mp3", &music, &[]),
            "c.mp3",
            "outside all: the file name alone"
        );
        assert_eq!(
            place_of("/m/Music/Techno/a.mp3#2", &music, &[]),
            "Techno/a.mp3",
            "an import number is not part of the file"
        );
        let received = [PathBuf::from("/m/Music/Received")];
        assert_eq!(
            place_of("/m/Music/Received/Bob/Techno/a.mp3", &music, &received),
            "Bob/Techno/a.mp3",
            "the own received folder passes its places on"
        );
        assert_eq!(place_of("/m/Music/a.mp3", &[], &[]), "a.mp3");
    }

    #[test]
    fn a_sent_place_is_cleaned_whatever_it_holds() {
        let ok = safe_place("Techno/2024/track.mp3", "mp3").expect("place");
        assert_eq!(ok, ["Techno", "2024", "track.mp3"]);
        assert_eq!(
            safe_place("../../etc/./x//passwd.mp3", "mp3").expect("place"),
            ["etc", "x", "passwd.mp3"],
            "no walk out of the folder"
        );
        assert_eq!(safe_place("/etc/passwd", "mp3"), None, "absolute");
        assert_eq!(safe_place("C:/Windows/a.mp3", "mp3"), None, "drive letter");
        assert_eq!(safe_place("\\\\server\\a.mp3", "mp3"), None);
        assert_eq!(safe_place("", "mp3"), None);
        assert_eq!(safe_place("../..", "mp3"), None);
        let slash = safe_place("a\\b\\c.mp3", "mp3").expect("place");
        assert_eq!(slash, ["a b c.mp3"], "a backslash is a character");
        let hidden = safe_place(".stfolder/.hidden.mp3", "mp3").expect("place");
        assert_eq!(hidden, ["stfolder", "hidden.mp3"], "no hidden names");
        let bad = safe_place("ab:c*d?/d\"e<f>|g\u{7}.mp3", "mp3").expect("place");
        assert!(
            bad.iter()
                .all(|p| !p.contains([':', '*', '?', '"', '<', '>', '|']))
        );
    }

    #[test]
    fn reserved_names_are_renamed_and_the_arrived_extension_kept() {
        assert_eq!(
            safe_place("CON/aux.mp3", "mp3").expect("place"),
            ["CON_", "aux_.mp3"]
        );
        assert_eq!(clean_part("com1"), Some("com1_".to_owned()));
        assert_eq!(clean_part("LPT9.txt"), Some("LPT9_.txt".to_owned()));
        assert_eq!(clean_part("COM10"), Some("COM10".to_owned()));
        assert_eq!(clean_part("Console"), Some("Console".to_owned()));
        assert_eq!(
            safe_place("Set/track.exe", "flac").expect("place"),
            ["Set", "track.flac"],
            "the file keeps the extension it arrived with"
        );
        assert_eq!(fallback_place("..", "mp3"), ["Track.mp3"]);
        assert_eq!(fallback_place("a/b.wav", "mp3"), ["a b.mp3"]);
    }

    #[test]
    fn places_are_nfc_and_kept_short_and_shallow() {
        let nfd = "Cafe\u{301}/A\u{308}.mp3";
        let got = safe_place(nfd, "mp3").expect("place");
        assert_eq!(got, ["Caf\u{e9}", "\u{c4}.mp3"]);
        let deep: Vec<String> = (0..40).map(|n| format!("d{n}")).collect();
        let deep = format!("{}/x.mp3", deep.join("/"));
        let got = safe_place(&deep, "mp3").expect("place");
        assert_eq!(got.len(), MAX_DEPTH);
        assert_eq!(got.first().map(String::as_str), Some("d0"));
        assert_eq!(got.last().map(String::as_str), Some("x.mp3"));
        let long = format!(
            "{}/{}/{}.mp3",
            "a".repeat(80),
            "b".repeat(80),
            "c".repeat(80)
        );
        let got = safe_place(&long, "mp3").expect("place");
        let bytes: usize = got.iter().map(|p| p.len() + 1).sum::<usize>() - 1;
        assert!(bytes <= MAX_PLACE_BYTES, "{bytes}");
        assert_eq!(
            got.last().and_then(|f| f.rsplit_once('.')).map(|(_, e)| e),
            Some("mp3")
        );
        let wide = format!("{}.mp3", "\u{1F3B5}".repeat(80));
        let got = safe_place(&wide, "mp3").expect("place");
        assert!(got[0].len() <= MAX_PLACE_BYTES);
        assert_eq!(got[0].rsplit_once('.').map(|(_, e)| e), Some("mp3"));
    }

    #[test]
    fn each_sender_gets_a_folder_of_its_own() {
        let taken: HashSet<String> = ["salim".to_owned(), "salim (abcdefg)".to_owned()].into();
        let is_taken = |f: &str| taken.contains(&f.to_lowercase());
        assert_eq!(sender_folder("Bob", "XYZ", is_taken), "Bob");
        assert_eq!(
            sender_folder("Salim", "QRSTUVW", is_taken),
            "Salim (QRSTUVW)"
        );
        assert_eq!(
            sender_folder("SALIM", "ABCDEFG", is_taken),
            "SALIM (ABCDEFG) 2",
            "case does not tell two senders apart"
        );
        assert_eq!(sender_folder("../..", "X", |_| false), "Someone");
        assert_eq!(sender_folder(".hidden", "X", |_| false), "hidden");
    }

    #[test]
    fn a_taken_name_gets_a_number_unless_it_is_this_tracks_file() {
        let dir = Path::new("/r/Salim");
        let on_disk: HashSet<PathBuf> = [
            dir.join("Techno/a.mp3"),
            dir.join("Techno/a 2.mp3"),
            dir.join("Techno/mine.mp3"),
        ]
        .into();
        let exists = |p: &Path| on_disk.contains(p);
        let place = |s: &str| safe_place(s, "mp3").expect("place");
        assert_eq!(
            target(dir, &place("Techno/new.mp3"), exists, |_| false),
            Target::Place(dir.join("Techno/new.mp3"))
        );
        assert_eq!(
            target(dir, &place("Techno/a.mp3"), exists, |_| false),
            Target::Place(dir.join("Techno/a 3.mp3"))
        );
        let mine = dir.join("Techno/mine.mp3");
        assert_eq!(
            target(dir, &place("Techno/mine.mp3"), exists, |p| p == mine),
            Target::Already(mine.clone())
        );
        // A volume that ignores case says the other spelling exists.
        // Compared as paths, part by part: on Windows both separators count.
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let folded = |p: &Path| on_disk.iter().any(|d| lower(d) == lower(p));
        assert_eq!(
            target(dir, &place("TECHNO/A.mp3"), folded, |_| false),
            Target::Place(dir.join("TECHNO/A 3.mp3"))
        );
    }

    #[test]
    fn names_never_hold_a_separator() {
        assert_eq!(clean_name("  ..hidden.. "), "hidden");
        assert_eq!(clean_name("a   b"), "a b");
        assert!(clean_name(&"x".repeat(500)).chars().count() <= PART_CHARS);
        let dir = Path::new("/imports/From Mac");
        let taken: HashSet<PathBuf> = [dir.join("A - B.mp3"), dir.join("Plain")].into();
        let taken = |p: &Path| taken.contains(p);
        assert_eq!(free_path(dir, "A - B.mp3", taken), dir.join("A - B 2.mp3"));
        assert_eq!(free_path(dir, "Plain", taken), dir.join("Plain 2"));
    }
}

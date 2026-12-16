//! Where each thing Fades keeps for the person goes: one folder, the root,
//! and inside it a folder per collection, what was received and brought in,
//! the recordings, the sets, the samples and the stems. And the place of a
//! track in there, worked out from its tags. Pure: whatever asks the disk
//! is handed in.

use std::path::{Path, PathBuf};

use fades_library::received::Target;
use fades_library::received::rules::{
    MAX_PLACE_BYTES, NAMELESS_FILE, clean_part, cut_bytes, file_name, name_key,
};

use crate::collections::Collection;
use crate::received::destination::marked;

const RECEIVED: &str = "Received";
const IMPORTED: &str = "Imported";
const RECORDINGS: &str = "Recordings";
const SETS: &str = "Sets";
const SAMPLES: &str = "Samples";
const SAMPLE_SETS: &str = "Sample Sets";
const STEMS: &str = "Stems";
/// Received files until they are whole (hidden, inside the root, so that
/// placing one is a rename).
const STAGING: &str = ".staging";

/// The folders of the root that are never a collection's.
const OWN: [&str; 7] = [
    RECEIVED,
    IMPORTED,
    RECORDINGS,
    SETS,
    SAMPLES,
    SAMPLE_SETS,
    STEMS,
];

fn is_own(name: &str) -> bool {
    OWN.iter().any(|o| name_key(o) == name_key(name))
}

const NO_ARTIST: &str = "Unknown Artist";
const NO_ALBUM: &str = "Singles";
/// The bytes a folder name keeps when a place is too long.
const LEAST_FOLDER: usize = 24;
/// The bytes a track's place keeps below a folder with a very long name.
const LEAST_PLACE: usize = 100;

/// The tags a track's place is made of. An empty text or a zero is a tag
/// the file does not have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TrackTags {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    /// The name of the file, without its extension.
    pub file_stem: String,
}

impl TrackTags {
    /// Those the library has of the track whose file is `file`.
    pub fn of(track: &fades_library::TrackRow, file: &Path) -> Self {
        Self {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            track: track.track_number,
            file_stem: stem(file),
            ..Self::default()
        }
    }

    /// Those the file `file` itself has.
    pub fn read(tags: &fades_library::tags::FileTags, file: &Path) -> Self {
        Self {
            title: tags.title.clone(),
            artist: tags.artist.clone(),
            album: tags.album.clone(),
            track: tags.track_number,
            file_stem: stem(file),
            ..Self::default()
        }
    }
}

fn stem(file: &Path) -> String {
    file.file_stem()
        .map_or_default(|s| s.to_string_lossy().into_owned())
}

/// Who music is received for.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Receiver<'a> {
    Collection(&'a Collection),
    /// Someone whose music no collection was picked for, by the folder
    /// they have.
    Person {
        sender_folder: &'a str,
    },
}

/// `<Artist>/<Album>/<NN Title>.<ext>` of a track.
pub(crate) fn track_place(tags: &TrackTags, ext: &str) -> Vec<String> {
    place_within(tags, ext, MAX_PLACE_BYTES)
}

/// [`track_place`] in at most `room` bytes: the album is cut first, then
/// the artist, then the title.
fn place_within(tags: &TrackTags, ext: &str, room: usize) -> Vec<String> {
    let artist = clean_part(&tags.album_artist)
        .or_else(|| clean_part(&tags.artist))
        .unwrap_or_else(|| NO_ARTIST.to_owned());
    let album = clean_part(&tags.album).unwrap_or_else(|| NO_ALBUM.to_owned());
    let folders = 2 * (LEAST_FOLDER + 1);
    let file = file_name(
        &format!("{}.{ext}", file_title(tags)),
        ext,
        room.saturating_sub(folders),
    );
    let left = room.saturating_sub(file.len() + 2);
    let album = cut_folder(&album, left.saturating_sub(artist.len()));
    let artist = cut_folder(&artist, left.saturating_sub(album.len()));
    vec![artist, album, file]
}

/// A folder name in `room` bytes, or in [`LEAST_FOLDER`].
fn cut_folder(name: &str, room: usize) -> String {
    cut_bytes(name, room.max(LEAST_FOLDER))
        .trim_end_matches([' ', '.'])
        .to_owned()
}

/// `05 Title`, `2-05 Title` on a second disc, the title alone without a
/// number, the file's own name without a title.
fn file_title(tags: &TrackTags) -> String {
    let Some(title) = clean_part(&tags.title) else {
        return clean_part(&tags.file_stem).unwrap_or_else(|| NAMELESS_FILE.to_owned());
    };
    let disc = tags.disc.filter(|d| *d > 1);
    match (tags.track.filter(|t| *t > 0), disc) {
        (Some(track), Some(disc)) => format!("{disc}-{track:02} {title}"),
        (Some(track), None) => format!("{track:02} {title}"),
        (None, _) => title,
    }
}

/// `path`, then the ones beside it to try while it is taken: `Title
/// (2).mp3`, `Title (3).mp3`...
pub(crate) fn numbered(path: &Path) -> impl Iterator<Item = PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_owned(), format!(".{ext}")),
        _ => (name.into_owned(), String::new()),
    };
    std::iter::once(path.to_path_buf())
        .chain((2..=u32::MAX).map(move |n| path.with_file_name(format!("{stem} ({n}){ext}"))))
}

/// Where the file of a track goes when `path` is its place: there when it
/// is not `taken`, else beside it as `Title (2).mp3`, `Title (3).mp3`... A
/// taken name with the `same` content is that file already.
pub(crate) fn settle(
    path: &Path,
    taken: impl Fn(&Path) -> bool,
    same: impl Fn(&Path) -> bool,
) -> Target {
    for candidate in numbered(path) {
        if !taken(&candidate) {
            return Target::Place(candidate);
        }
        if same(&candidate) {
            return Target::Already(candidate);
        }
    }
    Target::Place(path.to_path_buf())
}

/// Whether two files hold the same bytes: their sizes, then their hashes.
pub(crate) fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    use fades_library::storage::file_hash;
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    Ok(file_hash(a)? == file_hash(b)?)
}

/// What a file system that ignores case takes for one path, its parts
/// separated one way (Windows takes `/` and `\` for the same).
pub(crate) fn path_key(path: &Path) -> String {
    let path: PathBuf = path.components().collect();
    name_key(&path.to_string_lossy())
}

/// The folders of one root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn recordings(&self) -> PathBuf {
        self.root.join(RECORDINGS)
    }

    pub fn sets(&self) -> PathBuf {
        self.root.join(SETS)
    }

    pub fn samples(&self) -> PathBuf {
        self.root.join(SAMPLES)
    }

    pub fn sample_sets(&self) -> PathBuf {
        self.root.join(SAMPLE_SETS)
    }

    pub fn stems(&self) -> PathBuf {
        self.root.join(STEMS)
    }

    pub fn imported(&self) -> PathBuf {
        self.root.join(IMPORTED)
    }

    /// The music of people no collection was picked for, a folder each.
    pub fn received(&self) -> PathBuf {
        self.root.join(RECEIVED)
    }

    pub fn staging(&self) -> PathBuf {
        self.root.join(STAGING)
    }

    /// The folder of `c`: the one it was given, else the one its name makes.
    pub fn collection(&self, c: &Collection) -> PathBuf {
        let given = c
            .home
            .as_deref()
            .filter(|h| clean_part(h).as_deref() == Some(h) && !is_own(h));
        self.root
            .join(given.map_or_else(|| self.home(c, &|_| false), str::to_owned))
    }

    /// The folder name `c` gets in the root beside those `taken`: that of a
    /// folder it has there already, else its own name. One called like a
    /// folder of Fades' own (`Sets`) gets `Sets (2)`: their files never mix.
    pub fn home(&self, c: &Collection, taken: &dyn Fn(&str) -> bool) -> String {
        let free = |name: &str| !is_own(name) && !taken(name);
        let has = c.receive.iter().chain(&c.folders).find_map(|f| {
            let name = f.file_name()?.to_str()?;
            let here = f.parent() == Some(self.root.as_path());
            (here && clean_part(name).as_deref() == Some(name) && free(name)).then_some(name)
        });
        if let Some(name) = has {
            return name.to_owned();
        }
        let name = clean_part(&c.name).unwrap_or_else(|| crate::collections::FIRST.to_owned());
        std::iter::once(name.clone())
            .chain((2..=u32::MAX).map(|n| format!("{name} ({n})")))
            .find(|n| free(n))
            .unwrap_or(name)
    }

    /// The folder music received for `to` goes into: the one picked for the
    /// collection, else its own in the root; a person's in `Received`.
    pub fn receives_in(&self, to: Receiver<'_>) -> PathBuf {
        match to {
            Receiver::Collection(c) => marked(c).unwrap_or_else(|| self.collection(c)),
            Receiver::Person { sender_folder } => self.received().join(sender_folder),
        }
    }

    /// The place of a track in `folder`. The place is shorter below a folder
    /// of the root, whose own name counts too.
    pub fn track_in(&self, folder: &Path, tags: &TrackTags, ext: &str) -> PathBuf {
        let above = folder
            .strip_prefix(&self.root)
            .map_or(0, |f| f.to_string_lossy().len() + 1);
        let place = if above == 0 {
            track_place(tags, ext)
        } else {
            place_within(
                tags,
                ext,
                MAX_PLACE_BYTES.saturating_sub(above).max(LEAST_PLACE),
            )
        };
        place
            .iter()
            .fold(folder.to_path_buf(), |p, part| p.join(part))
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;

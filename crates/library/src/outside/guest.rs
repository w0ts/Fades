//! Guest drives: a drive a guest DJ plugs in shows its music as a guest
//! library, read where it is and never copied into the collection.
//!
//! What a drive holds decides how it is read, in a fixed order
//! ([`guest_kind`]): the readers an add-on brings, then a one-library
//! database, then a collection file, then the libraries of the other DJ
//! programs the app reads, and else its audio files as they are.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Program;
use crate::CuePoint;
use crate::external::{ExternalLibrary, ExternalTrack, Grid};

/// What a reader found on a drive.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GuestRead {
    pub library: ExternalLibrary,
    /// `Some` when the drive is the user's own, written from this
    /// collection: for each track of `library` (same index), the path of
    /// the collection's track it was made from, when known. Those rows load
    /// the collection's own track.
    pub own: Option<Vec<Option<String>>>,
}

/// A track's cues and beat grid, read when the track loads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GuestMarks {
    pub cues: Vec<CuePoint>,
    pub grid: Option<Grid>,
}

/// Reads a kind of library on a drive. An add-on hands its readers to the
/// app once, at start; they run on threads of their own, never on the UI
/// thread, except [`GuestReader::marks`], which runs when a track loads.
pub trait GuestReader: Send + Sync {
    /// The name of the kind of library, as the user sees it.
    fn name(&self) -> String;

    /// Whether the drive mounted at `root` holds a library this reader
    /// reads. Reads the disk: keep it short.
    fn detect(&self, root: &Path) -> bool;

    /// Reads the library on the drive mounted at `root`.
    fn read(&self, root: &Path) -> Result<GuestRead, String>;

    /// The cues and grid of `track` (the `index`th track of what `read`
    /// gave), when they are not in the library itself: read on demand,
    /// when the track loads. `None` keeps what the library said.
    fn marks(&self, root: &Path, index: usize, track: &ExternalTrack) -> Option<GuestMarks> {
        let _ = (root, index, track);
        None
    }
}

/// How a guest drive is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestKind {
    /// By the add-on's reader at this index.
    Reader(usize),
    /// A one-library database (its root is the drive).
    OneLibrary,
    /// A collection file, at this path.
    CollectionFile(PathBuf),
    /// Another DJ program's library, at this folder.
    Program(Program, PathBuf),
    /// Its audio files, as they are.
    Files,
}

impl GuestKind {
    /// What the drive holds, as the user sees it.
    pub fn name(&self, readers: &[Arc<dyn GuestReader>]) -> String {
        match self {
            Self::Reader(i) => readers.get(*i).map_or_else(String::new, |r| r.name()),
            Self::OneLibrary => Program::OneLibrary.name().to_owned(),
            Self::CollectionFile(_) => "Collection file".to_owned(),
            Self::Program(program, _) => program.name().to_owned(),
            Self::Files => "Files".to_owned(),
        }
    }
}

/// How the drive mounted at `root` is read: the first kind that finds
/// something, in the order the module describes. Reads the disk: never on
/// the UI thread.
pub fn guest_kind(root: &Path, readers: &[Arc<dyn GuestReader>]) -> GuestKind {
    if let Some(i) = readers.iter().position(|r| r.detect(root)) {
        return GuestKind::Reader(i);
    }
    if super::onelibrary::on_drive(root).is_some() {
        return GuestKind::OneLibrary;
    }
    if let Some(file) = super::collection_file::on_drive(root) {
        return GuestKind::CollectionFile(file);
    }
    for program in [Program::Serato, Program::VirtualDj, Program::EngineDj] {
        if let Some(folder) = program.on_drive(root) {
            return GuestKind::Program(program, folder);
        }
    }
    GuestKind::Files
}

/// Reads a drive of `kind` (any kind but `Files`, which streams). Reads the
/// disk: never on the UI thread.
pub fn read_guest(
    kind: &GuestKind,
    root: &Path,
    readers: &[Arc<dyn GuestReader>],
) -> Result<GuestRead, String> {
    let plain = |library: crate::Result<ExternalLibrary>| {
        library
            .map(|library| GuestRead { library, own: None })
            .map_err(|e| e.to_string())
    };
    match kind {
        GuestKind::Reader(i) => readers
            .get(*i)
            .ok_or_else(|| "The reader is gone".to_owned())?
            .read(root),
        GuestKind::OneLibrary => plain(super::onelibrary::read(root)),
        GuestKind::CollectionFile(file) => plain(super::collection_file::read(root, file)),
        GuestKind::Program(program, folder) => plain(program.read(folder)),
        GuestKind::Files => Ok(GuestRead::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader that finds a marker file at the root.
    struct Marked(&'static str);

    impl GuestReader for Marked {
        fn name(&self) -> String {
            self.0.to_owned()
        }

        fn detect(&self, root: &Path) -> bool {
            root.join(self.0).is_file()
        }

        fn read(&self, _root: &Path) -> Result<GuestRead, String> {
            Ok(GuestRead {
                library: ExternalLibrary {
                    tracks: vec![ExternalTrack {
                        title: self.0.to_owned(),
                        ..ExternalTrack::default()
                    }],
                    playlists: Vec::new(),
                },
                own: Some(vec![Some("/m/a.mp3".into())]),
            })
        }
    }

    fn drive(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fades-guest-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn a_drive_reads_as_the_first_kind_found() {
        let root = drive("order");
        let readers: Vec<Arc<dyn GuestReader>> = vec![Arc::new(Marked("a")), Arc::new(Marked("b"))];
        assert_eq!(guest_kind(&root, &readers), GuestKind::Files);
        touch(&root.join("Engine Library/Database2/m.db"));
        assert_eq!(
            guest_kind(&root, &readers),
            GuestKind::Program(Program::EngineDj, root.join("Engine Library"))
        );
        touch(&root.join("_Serato_/database V2"));
        assert_eq!(
            guest_kind(&root, &readers),
            GuestKind::Program(Program::Serato, root.join("_Serato_")),
            "in the programs' order"
        );
        touch(&root.join("Lists/collection.nml"));
        assert_eq!(
            guest_kind(&root, &readers),
            GuestKind::CollectionFile(root.join("Lists/collection.nml")),
            "before the programs"
        );
        touch(&root.join("PIONEER/rekordbox/exportLibrary.db"));
        assert_eq!(guest_kind(&root, &readers), GuestKind::OneLibrary);
        touch(&root.join("b"));
        assert_eq!(guest_kind(&root, &readers), GuestKind::Reader(1));
        touch(&root.join("a"));
        assert_eq!(guest_kind(&root, &readers), GuestKind::Reader(0));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_reader_says_which_rows_are_the_users_own() {
        let readers: Vec<Arc<dyn GuestReader>> = vec![Arc::new(Marked("a"))];
        let read = read_guest(&GuestKind::Reader(0), Path::new("/x"), &readers).unwrap();
        assert_eq!(read.library.tracks[0].title, "a");
        assert_eq!(read.own, Some(vec![Some("/m/a.mp3".to_owned())]));
        assert!(read_guest(&GuestKind::Reader(3), Path::new("/x"), &readers).is_err());
        assert_eq!(
            read_guest(&GuestKind::Files, Path::new("/x"), &[]).unwrap(),
            GuestRead::default()
        );
        assert_eq!(
            readers[0].marks(Path::new("/x"), 0, &ExternalTrack::default()),
            None
        );
    }
}

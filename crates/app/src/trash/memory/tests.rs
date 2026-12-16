use std::fs;

use fades_library::{Library, storage};
use tempfile::TempDir;

use super::*;

const NOW: u64 = 1_810_000_000_000;

struct Place {
    dir: TempDir,
    lib: Library,
    memory: Memory,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let memory = Memory::new(dir.path().join(".deleted"));
        Self {
            dir,
            lib: Library::open_in_memory().unwrap(),
            memory,
        }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let file = self.dir.path().join(name);
        fs::write(&file, bytes).unwrap();
        file
    }

    /// Remembers the track of a file, with its place in the library.
    fn remember(&mut self, file: &Path, at: u64) -> KeptTrack {
        let id = self.lib.add_file(file).unwrap();
        let kept = self.lib.keep_track(id).unwrap().unwrap();
        let who = Identity::of(file, &kept).unwrap();
        self.memory.remember(&who, &kept, at).unwrap();
        kept
    }
}

#[test]
fn the_same_audio_is_found_under_any_name_and_other_audio_is_not() {
    let mut p = Place::new();
    let file = p.file("a.mp3", b"one");
    let kept = p.remember(&file, NOW);
    let index = p.memory.index();
    assert_eq!(index.find(&p.file("a (2).mp3", b"two")), None, "one length");
    assert_eq!(index.find(&p.file("b.mp3", b"longer")), None);
    assert_eq!(index.find(&p.dir.path().join("none.mp3")), None);
    let found = index.find(&p.file("other name.mp3", b"one")).unwrap();
    assert_eq!(found.kept, kept);
    assert_eq!(index.find(&file), None, "given once");
    p.memory.forget(&found.name);
    assert_eq!(p.memory.index().find(&file), None);
}

#[test]
fn the_track_deleted_from_that_place_comes_first_then_the_last_one() {
    let mut p = Place::new();
    let files = ["a.mp3", "b.mp3", "c.mp3"].map(|n| p.file(n, b"one"));
    for (file, at) in files.iter().zip(NOW..) {
        p.remember(file, at);
    }
    let index = p.memory.index();
    let path = |file: &Path| index.find(file).map(|f| f.kept.path().to_owned());
    let text = |file: &Path| Some(file.to_string_lossy().into_owned());
    assert_eq!(path(&files[0]), text(&files[0]));
    assert_eq!(path(&p.file("new.mp3", b"one")), text(&files[2]));
}

/// The identities earlier versions gave: of all the bytes, or written into
/// the tags. They are found without working out another.
#[test]
fn the_identity_the_library_has_is_the_one_used() {
    let mut p = Place::new();
    let file = p.file("a.mp3", b"one");
    let id = p.lib.add_file(&file).unwrap();
    let whole = storage::hash_text(file_hashes(&file).unwrap().whole);
    p.lib.set_track_uid(id, &whole).unwrap();
    let kept = p.lib.keep_track(id).unwrap().unwrap();
    let who = Identity::of(&file, &kept).unwrap();
    assert_eq!(who.uid, whole);
    p.memory.remember(&who, &kept, NOW).unwrap();
    assert_eq!(p.memory.index().find(&file).unwrap().uid, whole);
}

#[test]
fn the_oldest_are_forgotten_when_there_are_too_many() {
    let mut p = Place::new();
    let files = ["one", "two2", "three"].map(|n| p.file(&format!("{n}.mp3"), n.as_bytes()));
    for (file, at) in files.iter().zip(NOW..) {
        p.remember(file, at);
    }
    let other = p.dir.path().join(".deleted/notes.txt");
    fs::write(&other, b"not ours").unwrap();
    let sizes: Vec<u64> = p.memory.names().iter().map(|(_, size)| *size).collect();
    p.memory.prune();
    assert_eq!(p.memory.names().len(), 3, "far from the most there may be");
    p.memory.prune_to(sizes[1] + sizes[2]);
    let index = p.memory.index();
    assert_eq!(index.find(&files[0]), None);
    assert!(index.find(&files[1]).is_some() && index.find(&files[2]).is_some());
    p.memory.prune_to(0);
    assert_eq!(p.memory.names(), []);
    assert!(other.is_file());
}

#[test]
fn what_cannot_be_read_is_a_new_file() {
    let mut p = Place::new();
    let file = p.file("a.mp3", b"one");
    p.remember(&file, NOW);
    let (name, _) = p.memory.names().remove(0);
    fs::write(p.dir.path().join(".deleted").join(name), b"{").unwrap();
    assert_eq!(p.memory.index().find(&file), None);
    for bad in [
        "",
        "x.json",
        "1-2.json",
        "1-x-a.json",
        "1-2-../a.json",
        "1-2-.json",
    ] {
        assert_eq!(named(bad), None, "{bad}");
    }
}

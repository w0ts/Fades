//! On computers: a deleted track whose file turns up again, put back by the
//! system's Trash or added anew, is the track it was.

use std::path::{Path, PathBuf};

use fades_library::NodeKind;
use tempfile::TempDir;

use super::Browser;
use crate::trash::{Memory, Trash};

/// The system's Trash: it only moves the file aside.
fn aside(file: &Path) -> Result<(), String> {
    std::fs::rename(file, file.with_extension("trashed")).map_err(|e| e.to_string())
}

fn refuses(_: &Path) -> Result<(), String> {
    Err("no Trash on this drive".into())
}

struct Desk {
    dir: TempDir,
    b: Browser,
    ids: Vec<i64>,
    list: i64,
}

impl Desk {
    /// Tracks of `names` in a music folder, rated 4 and in a playlist.
    fn new(names: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("music");
        std::fs::create_dir(&music).unwrap();
        let files: Vec<PathBuf> = names.iter().map(|n| music.join(n)).collect();
        for (n, file) in files.iter().enumerate() {
            std::fs::write(file, format!("audio {n}")).unwrap();
        }
        let mut b = Browser::in_memory();
        b.set_trash(Trash::System(aside));
        b.set_memory(Some(Memory::new(dir.path().join(".deleted"))));
        let ids = b.add_files(&files);
        b.wait_for_recall();
        let lib = b.library().unwrap();
        let list = lib
            .create_node(None, NodeKind::Playlist, "Friday", None)
            .unwrap();
        lib.add_to_playlist(list, &ids).unwrap();
        for &id in &ids {
            lib.set_rating(id, 4).unwrap();
        }
        b.refresh();
        Self { dir, b, ids, list }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join("music").join(name)
    }

    fn remembered(&self) -> usize {
        let entries = std::fs::read_dir(self.dir.path().join(".deleted"));
        entries.map_or(0, Iterator::count)
    }

    fn delete(&mut self, ids: &[i64]) {
        self.b.delete_tracks(ids, true);
        self.b.wait_for_deletion();
    }

    /// The system's Trash puts `name` back as `to`.
    fn back(&self, name: &str, to: &str) -> PathBuf {
        let to = self.file(to);
        std::fs::rename(self.file(name).with_extension("trashed"), &to).unwrap();
        to
    }

    fn scan(&mut self) {
        self.b.import_folders(vec![self.dir.path().join("music")]);
        for _ in 0..100_000 {
            self.b.continue_folder_import();
            if self.b.import_job().is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the scan did not end");
    }

    fn ratings(&self) -> Vec<u8> {
        self.b.rows.iter().map(|r| r.rating).collect()
    }

    fn until_forgotten(&self, left: usize) {
        for _ in 0..100_000 {
            if self.remembered() == left {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("{} are remembered", self.remembered());
    }
}

#[test]
fn a_file_put_back_by_the_system_is_its_track_again() {
    for to in ["a.mp3", "another name.mp3"] {
        let mut d = Desk::new(&["a.mp3", "b.mp3"]);
        d.delete(&[d.ids[0]]);
        assert_eq!((d.b.rows.len(), d.remembered()), (1, 1));
        d.back("a.mp3", to);
        d.scan();
        assert_eq!(d.ratings(), [4, 4], "{to}");
        let list = d.list;
        let held = d.b.library().unwrap().node_tracks(list).unwrap();
        assert_eq!(held.len(), 2, "{to}: in its playlist");
        assert_eq!(held[1], d.ids[1], "{to}: where it was");
        d.until_forgotten(0);
        d.scan();
        assert_eq!(d.b.rows.len(), 2, "once");
    }
}

#[test]
fn a_file_added_by_hand_is_its_track_again() {
    let mut d = Desk::new(&["a.mp3"]);
    d.delete(&d.ids.clone());
    let file = d.back("a.mp3", "again.mp3");
    let added = d.b.add_files(std::slice::from_ref(&file));
    assert_eq!(d.b.rows[0].rating, 0, "not known at once");
    d.b.wait_for_recall();
    assert_eq!(d.ratings(), [4]);
    assert_eq!(d.b.rows[0].id, added[0], "the id given out holds");
    assert_eq!(d.b.rows[0].path, file.to_string_lossy());
    d.until_forgotten(0);
}

#[test]
fn a_folder_added_as_a_playlist_finds_its_tracks_too() {
    let mut d = Desk::new(&["a.mp3"]);
    d.delete(&d.ids.clone());
    d.back("a.mp3", "a.mp3");
    let music = d.dir.path().join("music");
    d.b.import_folder_as_playlist(&music, "Again").unwrap();
    d.b.wait_for_recall();
    assert_eq!(d.ratings(), [4]);
}

#[test]
fn another_file_of_that_name_is_a_new_track() {
    let mut d = Desk::new(&["a.mp3"]);
    d.delete(&d.ids.clone());
    std::fs::write(d.file("a.mp3"), b"audio X").unwrap();
    d.scan();
    assert_eq!(d.ratings(), [0]);
    assert_eq!(d.remembered(), 1, "the deleted one may still come back");
}

#[test]
fn a_copy_of_a_track_in_the_collection_is_a_new_track() {
    let mut d = Desk::new(&["a.mp3"]);
    d.delete(&d.ids.clone());
    d.back("a.mp3", "a.mp3");
    d.scan();
    d.until_forgotten(0);
    // Deleted again, but its audio is in the collection meanwhile.
    let id = d.b.rows[0].id;
    let uid = d.b.library().unwrap().track_uid(id).unwrap().unwrap();
    d.delete(&[id]);
    std::fs::write(d.file("other.mp3"), b"other").unwrap();
    let other = d.b.add_files(&[d.file("other.mp3")])[0];
    d.b.wait_for_recall();
    assert!(d.b.library().unwrap().set_track_uid(other, &uid).unwrap());
    d.back("a.mp3", "a.mp3");
    d.scan();
    assert_eq!(d.ratings(), [0, 0]);
}

#[test]
fn a_track_on_a_deck_stays_as_it_was_loaded() {
    let mut d = Desk::new(&["a.mp3"]);
    d.delete(&d.ids.clone());
    let file = d.back("a.mp3", "a.mp3");
    d.b.loaded = d.b.add_files(&[file]);
    d.b.wait_for_recall();
    assert_eq!(d.ratings(), [0]);
}

#[test]
fn only_what_went_to_the_trash_is_remembered() {
    let mut d = Desk::new(&["a.mp3", "b.mp3", "c.mp3"]);
    let ids = d.ids.clone();
    d.b.delete_tracks(&ids[..1], false);
    d.b.wait_for_deletion();
    assert_eq!(d.remembered(), 0, "out of the collection alone");
    d.b.set_trash(Trash::System(refuses));
    d.delete(&ids[1..2]);
    assert_eq!(d.remembered(), 0, "refused");
    d.b.answer_trash_yes();
    d.b.wait_for_deletion();
    assert!(!d.file("b.mp3").exists());
    assert_eq!(d.remembered(), 0, "deleted for good");
    d.b.set_trash(Trash::System(aside));
    d.b.set_memory(None);
    d.delete(&ids[2..]);
    assert_eq!(d.remembered(), 0, "nowhere to");
}

//! What the person's own edit changed in the library, shown in the same
//! frame: only the rows concerned are read, not the whole library
//! (`Browser::refresh`), which a set in progress would feel.

use std::collections::HashSet;

use super::Browser;

/// From this many rows on, reading all of them at once is quicker.
const MANY: usize = 1000;

impl Browser {
    /// Takes in an edit made on this connection: the tracks that came and
    /// went, the rows `changed` by it, and the lists, histories and sets.
    pub(crate) fn refresh_changed(&mut self, changed: &[i64]) {
        let Ok(lib) = &self.lib else { return };
        let ids = match lib.track_ids() {
            Ok(ids) => ids,
            Err(e) => return crate::toast::error(e.to_string()),
        };
        let known = |id: &&i64| self.index.contains_key(id);
        let mut read: Vec<i64> = changed.iter().filter(known).copied().collect();
        read.extend(ids.iter().filter(|id| !known(id)));
        if read.len() >= MANY {
            return self.refresh();
        }
        let gone = self.rows.len() + read.len() > ids.len() && {
            let here: HashSet<i64> = ids.iter().copied().collect();
            self.drop_rows(&here)
        };
        for &id in &read {
            self.read_row(id);
        }
        if gone || !read.is_empty() {
            self.suggestions.matching.measures_arrived();
            self.rows_changed();
        }
        self.refresh_lists();
    }

    /// Takes out the rows of tracks the library no longer has; whether there
    /// were any.
    fn drop_rows(&mut self, here: &HashSet<i64>) -> bool {
        let gone: Vec<(i64, String)> = self
            .rows
            .iter()
            .filter(|r| !here.contains(&r.id))
            .map(|r| (r.id, r.path.clone()))
            .collect();
        for (id, path) in &gone {
            self.by_path.remove(path);
            self.sounds.remove(id);
            self.cue_marks.borrow_mut().remove(id);
        }
        if gone.is_empty() {
            return false;
        }
        self.collections.forget(here);
        self.rows.retain(|r| here.contains(&r.id));
        self.index_rows();
        true
    }

    /// Reads the row of one track, with its sound vector.
    fn read_row(&mut self, id: i64) {
        self.cue_marks.borrow_mut().remove(&id);
        let Ok(lib) = &self.lib else { return };
        let Ok(Some(row)) = lib.track(id) else { return };
        match lib.sound(id, fades_separate::embed::MODEL) {
            Ok(Some(sound)) => {
                self.sounds.insert(id, sound);
            }
            Ok(None) => {
                self.sounds.remove(&id);
            }
            Err(_) => {}
        }
        let path = row.path.clone();
        if let Some(&i) = self.index.get(&id) {
            let before = std::mem::replace(&mut self.rows[i], row);
            self.by_path.remove(&before.path);
        } else {
            // In the order the library lists them.
            let at = self.rows.partition_point(|r| r.id < id);
            let last = at == self.rows.len();
            self.rows.insert(at, row);
            if last {
                self.index.insert(id, at);
            } else {
                self.index_rows();
            }
        }
        self.by_path.insert(path, id);
    }

    pub(super) fn index_rows(&mut self) {
        let places = self.rows.iter().enumerate();
        self.index = places.map(|(i, r)| (r.id, i)).collect();
    }

    /// What follows from the rows.
    pub(super) fn rows_changed(&mut self) {
        self.update_members();
        self.scan.generation += 1;
        self.watch_drives();
    }

    /// Reads the lists, the histories and the sets again, and the list shown.
    pub(super) fn refresh_lists(&mut self) {
        let Ok(lib) = &mut self.lib else { return };
        self.recordings = lib.recordings_list().ok();
        self.loops = lib.loops_list().ok();
        self.shared.reload(lib);
        self.read_lately();
        self.read_nodes();
        self.refresh_sets();
        self.recompute();
    }

    /// The plays of the last day.
    fn read_lately(&mut self) {
        let Ok(lib) = &self.lib else { return };
        let since = crate::played_lately::Stamp::now().day_before();
        match lib.plays_since(since.date(), since.seconds()) {
            Ok(plays) => self
                .lately
                .load(plays.into_iter().map(|(track, date, seconds)| {
                    (track, crate::played_lately::Stamp::new(date, seconds))
                })),
            Err(e) => log::warn!("cannot read the plays of the last day: {e}"),
        }
    }

    fn read_nodes(&mut self) {
        let read = self.with_lib_value(|lib| Ok((lib.nodes()?, lib.history_sessions()?)));
        let (nodes, histories) = match read {
            Ok(read) => read,
            Err(e) => return crate::toast::error(e.to_string()),
        };
        self.nodes = self.shared.named(fades_library::playlists::visible(&nodes));
        self.load_notes();
        self.histories = histories;
        if let Ok(lib) = &self.lib {
            self.remote.load(lib);
        }
        if self.source_gone() {
            self.source = super::Source::Collection;
        }
    }

    /// Whether the list shown is no longer there.
    fn source_gone(&self) -> bool {
        use super::Source;
        match &self.source {
            Source::Node(id) => !self.nodes.iter().any(|n| n.id == *id),
            Source::History(id) => !self.histories.iter().any(|h| h.id == *id),
            Source::Remote(device, _) => !self.remote.has(device),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use fades_library::{FileFacts, Library, NodeKind, TrackRow};

    use super::super::Source;
    use super::*;

    /// A browser on a library file with tracks of these names.
    fn with(dir: &tempfile::TempDir, names: &[&str]) -> Browser {
        let path = dir.path().join("library.sqlite");
        let mut lib = Library::open(&path).expect("library");
        for name in names {
            lib.add_file(&PathBuf::from(format!("/m/{name}.mp3")))
                .expect("added");
        }
        Browser::in_file(&path)
    }

    /// Everything the browser keeps of the library.
    fn held(b: &Browser) -> impl PartialEq + std::fmt::Debug + use<> {
        let mut paths: Vec<(String, i64)> =
            b.by_path.iter().map(|(p, &id)| (p.clone(), id)).collect();
        paths.sort();
        let mut index: Vec<(i64, usize)> = b.index.iter().map(|(&id, &i)| (id, i)).collect();
        index.sort_unstable();
        let mut sounds: Vec<i64> = b.sounds.keys().copied().collect();
        sounds.sort_unstable();
        (
            b.rows
                .iter()
                .map(|r: &TrackRow| format!("{r:?}"))
                .collect::<Vec<_>>(),
            paths,
            index,
            sounds,
            b.nodes
                .iter()
                .map(|n| (n.id, n.name.clone()))
                .collect::<Vec<_>>(),
            b.view.clone(),
            b.lists_held,
        )
    }

    /// The same as a reading of everything gives.
    fn assert_as_read_whole(b: &mut Browser, what: &str) {
        let light = held(b);
        b.refresh();
        assert!(light == held(b), "{what}: {light:?}\nnot {:?}", held(b));
    }

    #[test]
    fn what_came_went_and_changed_is_as_if_all_was_read() {
        let dir = tempfile::tempdir().expect("folder");
        let mut b = with(&dir, &["a", "b", "c", "d"]);
        let ids: Vec<i64> = b.rows.iter().map(|r| r.id).collect();
        let lib = b.library().expect("library");
        lib.add_file(&PathBuf::from("/m/e.mp3")).expect("added");
        lib.delete_tracks(&[ids[1]]).expect("deleted");
        lib.set_rating(ids[2], 4).expect("rated");
        lib.set_track_path(ids[3], "/m/moved.mp3").expect("moved");
        let vector = vec![0.5; fades_library::sound::LEN];
        lib.save_sound(ids[2], fades_separate::embed::MODEL, &vector)
            .expect("vector");
        lib.create_node(None, NodeKind::Playlist, "New", None)
            .expect("list");
        b.refresh_changed(&ids[2..]);
        assert_eq!(b.rows.len(), 4);
        assert_eq!(b.row(ids[2]).expect("row").rating, 4);
        assert_as_read_whole(&mut b, "all kinds of edits");
    }

    #[test]
    fn a_track_that_returns_under_its_old_number_takes_its_place() {
        let dir = tempfile::tempdir().expect("folder");
        let mut b = with(&dir, &["a", "b", "c"]);
        let id = b.rows[1].id;
        let path = dir.path().join("library.sqlite");
        let hidden = b.rows.remove(1);
        b.by_path.remove(&hidden.path);
        b.index_rows();
        assert!(path.exists());
        b.refresh_changed(&[]);
        assert_eq!(b.rows[1].id, id);
        assert_as_read_whole(&mut b, "in the middle");
    }

    #[test]
    fn more_tracks_than_are_worth_reading_one_by_one_come_all_the_same() {
        let dir = tempfile::tempdir().expect("folder");
        let mut b = with(&dir, &["a"]);
        let files = (0..MANY)
            .map(|i| (PathBuf::from(format!("/m/{i}.mp3")), FileFacts::default()))
            .collect();
        b.library()
            .expect("library")
            .add_read_files(files)
            .expect("added");
        b.refresh_changed(&[]);
        assert_eq!(b.rows.len(), 1 + MANY);
    }

    #[test]
    fn the_selection_stays_and_a_list_that_is_gone_is_left() {
        let dir = tempfile::tempdir().expect("folder");
        let mut b = with(&dir, &["a", "b", "c"]);
        let ids: Vec<i64> = b.rows.iter().map(|r| r.id).collect();
        let lib = b.library().expect("library");
        let list = lib
            .create_node(None, NodeKind::Playlist, "Set", None)
            .expect("list");
        lib.add_to_playlist(list, &ids).expect("filled");
        b.refresh_changed(&[]);
        b.show(Source::Node(list));
        b.select_track(ids[2]);
        b.library()
            .expect("library")
            .delete_tracks(&[ids[0]])
            .expect("deleted");
        b.refresh_changed(&[]);
        assert_eq!(b.view, ids[1..]);
        assert_eq!(b.selected(), Some(ids[2]), "the same track");
        b.library()
            .expect("library")
            .delete_node(list)
            .expect("gone");
        b.refresh_changed(&[]);
        assert_eq!(b.source, Source::Collection);
        assert_eq!(b.view, ids[1..]);
    }

    /// The whole library is not read: a row changed unsaid stays as it was.
    #[test]
    fn only_the_rows_concerned_are_read() {
        let dir = tempfile::tempdir().expect("folder");
        let mut b = with(&dir, &["a", "b"]);
        let ids: Vec<i64> = b.rows.iter().map(|r| r.id).collect();
        let lib = b.library().expect("library");
        lib.set_rating(ids[0], 5).expect("rated");
        b.add_recordings(&[PathBuf::from("/m/Take.wav")]);
        assert_eq!(b.rows.len(), 3);
        assert_eq!(b.row(ids[0]).expect("row").rating, 0, "not read");
        b.add_sample(&PathBuf::from("/m/Loop.wav"), 120.0, 2.0, Some(0.0));
        b.new_playlist(None, NodeKind::Playlist, "New");
        assert_eq!(b.row(ids[0]).expect("row").rating, 0, "not read");
    }
}

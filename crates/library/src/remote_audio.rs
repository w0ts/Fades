//! The library's side of Wi-Fi sync stage 2, audio transfer: which file a
//! track identity stands for (the desktop serves only these), taking in a
//! track's identity without hashing it again (the tablet, after a verified
//! transfer), and the playlists chosen to be kept on this device.

use std::path::PathBuf;

use rusqlite::params;

use crate::{Library, Result, drives};

impl Library {
    /// The audio file of the track with this identity, for the desktop to
    /// send. The only way to a served file: the identity is looked up in
    /// this library's own tracks, so a path nobody put in the library can
    /// never be reached, whatever the other device asks for. `None` when no
    /// track has it, or its file is not there (a drive that is away).
    pub fn audio_file_of(&self, uid: &str) -> Result<Option<PathBuf>> {
        if uid.is_empty() {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare(
            "SELECT path FROM tracks WHERE uid = ?1 \
                 UNION ALL SELECT t.path FROM uid_aliases a JOIN tracks t ON t.id = a.track_id \
                 WHERE a.old_uid = ?1",
        )?;
        let paths = stmt.query_map([uid], |r| r.get::<_, String>(0))?;
        for path in paths {
            let path = PathBuf::from(drives::file_part(&path?));
            if path.is_file() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Whether `file`, the audio of the track with identity `uid`, is still
    /// the file that identity was taken from. An identity in the file's tags
    /// (written by an earlier version) is checked there (cheap: nothing is
    /// hashed); one that differs there is replaced by the file's, and
    /// `false`. An old identity of a track that goes by another one now is
    /// out of date: `false`. Otherwise the file is hashed: `uid` holds when
    /// it is the hash of its audio, or of all its bytes (the identity
    /// earlier versions stored, kept while the file is unchanged). When
    /// neither, the file was written to since (its tags, say): the track
    /// takes the audio hash, the old identity kept as an alias, so the next
    /// listing carries the right one, and `false`. A file that cannot be
    /// read counts as still the same.
    pub fn uid_still_holds(&mut self, uid: &str, file: &std::path::Path) -> Result<bool> {
        if let Some(burned) = crate::identity::tag_uid_of(file) {
            if burned == uid {
                return Ok(true);
            }
            self.conn.execute(
                "UPDATE tracks SET uid = ?2, uid_burn = 'burned' WHERE uid = ?1",
                params![uid, burned],
            )?;
            return Ok(false);
        }
        if self.is_replaced_uid(uid)? {
            return Ok(false);
        }
        let Ok(hashes) = crate::audio_hash::file_hashes(file) else {
            return Ok(true);
        };
        let audio = crate::storage::hash_text(hashes.audio);
        if audio == uid || crate::storage::hash_text(hashes.whole) == uid {
            return Ok(true);
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO uid_aliases (old_uid, track_id) SELECT ?1, id FROM tracks WHERE uid = ?1",
            [uid],
        )?;
        tx.execute(
            "UPDATE tracks SET uid = ?2, uid_burn = NULL WHERE uid = ?1",
            params![uid, audio],
        )?;
        tx.commit()?;
        Ok(false)
    }

    /// Gives a track its identity when it has none: for a file that was
    /// checked to have exactly that identity (a transfer verifies it), so
    /// the file is not read again. `false` when the track has one already
    /// or does not exist.
    pub fn set_track_uid(&mut self, id: i64, uid: &str) -> Result<bool> {
        if uid.is_empty() {
            return Ok(false);
        }
        let changed = self.conn.execute(
            "UPDATE tracks SET uid = ?2 WHERE id = ?1 AND uid IS NULL",
            params![id, uid],
        )?;
        Ok(changed > 0)
    }

    /// Chooses (or unchooses) a playlist of the computer `device` to keep on
    /// this device: its audio is brought over when asked.
    pub fn remote_set_keep(&mut self, device: &str, node_key: &str, keep: bool) -> Result<()> {
        if keep {
            self.conn.execute(
                "INSERT OR IGNORE INTO remote_keep (device, node_key) VALUES (?1, ?2)",
                params![device, node_key],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM remote_keep WHERE device = ?1 AND node_key = ?2",
                params![device, node_key],
            )?;
        }
        Ok(())
    }

    /// The keys of the playlists kept on this device from `device`: only
    /// those the computer still has (a deleted playlist drops out of the
    /// answer, not out of the table), in the computer's order.
    pub fn remote_kept(&self, device: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT k.node_key FROM remote_keep k \
             JOIN remote_playlists p ON p.device = k.device AND p.key = k.node_key \
             WHERE k.device = ?1 AND p.kind != 'folder' ORDER BY p.parent_key, p.position, p.key",
        )?;
        let rows = stmt.query_map([device], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::remote::Table;
    use crate::{FileFacts, Library};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fades-remote-audio-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_the_file_of_a_library_track_is_found_by_its_identity() {
        let dir = scratch("serve");
        let song = dir.join("Song.mp3");
        std::fs::write(&song, b"not really audio").unwrap();
        let secret = dir.join("secret.txt");
        std::fs::write(&secret, b"private").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![(song.clone(), FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        let uid = lib.track_uid(id).unwrap().unwrap();
        assert_eq!(lib.audio_file_of(&uid).unwrap(), Some(song.clone()));
        // Anything that is not an identity of this library finds nothing: a
        // path, a traversal, an empty text, an identity nobody has.
        for asked in [
            secret.to_string_lossy().into_owned(),
            "../secret.txt".to_owned(),
            format!("{}/../secret.txt", dir.display()),
            String::new(),
            "0".repeat(32),
        ] {
            assert_eq!(lib.audio_file_of(&asked).unwrap(), None, "{asked}");
        }
        // The file went away (a drive that is not there): nothing to serve.
        std::fs::remove_file(&song).unwrap();
        assert_eq!(lib.audio_file_of(&uid).unwrap(), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_identity_that_no_longer_matches_its_file_is_worked_out_again() {
        let dir = scratch("stale");
        let song = dir.join("Song.mp3");
        std::fs::write(&song, b"first bytes").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![(song.clone(), FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        let uid = lib.track_uid(id).unwrap().unwrap();
        assert!(lib.uid_still_holds(&uid, &song).unwrap());
        std::fs::write(&song, b"tags written, other bytes").unwrap();
        assert!(!lib.uid_still_holds(&uid, &song).unwrap());
        let fresh = lib.track_uid(id).unwrap().unwrap();
        assert_ne!(fresh, uid);
        assert!(lib.uid_still_holds(&fresh, &song).unwrap());
        // The old identity still finds the track, and is told it is out of date.
        assert_eq!(lib.track_by_uid(&uid).unwrap(), Some(id));
        assert!(!lib.uid_still_holds(&uid, &song).unwrap());
        assert_eq!(lib.track_uid(id).unwrap(), Some(fresh));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_identity_is_given_once_and_never_replaces_one() {
        let dir = scratch("uid");
        let song = dir.join("Song.mp3");
        std::fs::write(&song, b"bytes").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![(song, FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        assert!(lib.set_track_uid(id, "abc123").unwrap());
        assert!(!lib.set_track_uid(id, "other").unwrap());
        assert!(!lib.set_track_uid(id, "").unwrap());
        assert_eq!(lib.track_by_uid("abc123").unwrap(), Some(id));
        assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some("abc123"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn kept_playlists_survive_a_new_pull_and_leave_with_the_computer() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.remote_begin("d", "D", true).unwrap();
        let rows = vec![
            json!({"key": "f", "kind": "folder", "name": "Sets", "position": 0}),
            json!({"key": "p1", "parent_key": "f", "kind": "playlist", "name": "One", "position": 0}),
            json!({"key": "p2", "parent_key": "f", "kind": "smartlist", "name": "Two", "position": 1}),
        ];
        lib.remote_import_batch("d", Table::Playlists, &rows, 3)
            .unwrap();
        lib.remote_set_keep("d", "p2", true).unwrap();
        lib.remote_set_keep("d", "p1", true).unwrap();
        lib.remote_set_keep("d", "f", true).unwrap();
        lib.remote_set_keep("d", "gone", true).unwrap();
        // Folders and playlists the computer no longer has are not listed.
        assert_eq!(lib.remote_kept("d").unwrap(), vec!["p1", "p2"]);
        lib.remote_set_keep("d", "p1", false).unwrap();
        assert_eq!(lib.remote_kept("d").unwrap(), vec!["p2"]);
        // A fresh pull drops the rows but keeps the choice.
        lib.remote_begin("d", "D", true).unwrap();
        lib.remote_import_batch("d", Table::Playlists, &rows, 3)
            .unwrap();
        assert_eq!(lib.remote_kept("d").unwrap(), vec!["p2"]);
        lib.remote_forget("d").unwrap();
        lib.remote_begin("d", "D", true).unwrap();
        lib.remote_import_batch("d", Table::Playlists, &rows, 3)
            .unwrap();
        assert_eq!(lib.remote_kept("d").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_track_row_carries_its_size_and_an_older_row_reads_without_one() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.remote_begin("d", "D", true).unwrap();
        let rows = vec![
            json!({"uid": "a", "title": "With", "filesize_kib": 7000}),
            json!({"uid": "b", "title": "Without"}),
        ];
        lib.remote_import_batch("d", Table::Tracks, &rows, 2)
            .unwrap();
        let listed = lib.remote_tracks("d", 0, 10).unwrap();
        assert_eq!(listed[0].track.filesize_kib, Some(7000));
        assert_eq!(listed[1].track.filesize_kib, None);
    }
}

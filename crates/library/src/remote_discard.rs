//! Discarding a playlist a person shared with this device: what the library
//! knows to decide which received tracks go with it, and taking the
//! playlist out of what was taken from that person. Which tracks go is the
//! app's rule; nothing here removes a track of this library.

use std::collections::BTreeSet;

use rusqlite::params;

use crate::{Library, Result};

impl Library {
    /// The tracks received from `device` that are still in the library:
    /// id and identity.
    pub fn received_tracks_of(&self, device: &str) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, COALESCE(t.uid, '') FROM received_tracks r \
             JOIN tracks t ON t.id = r.track_id WHERE r.device = ?1 ORDER BY t.id",
        )?;
        let rows = stmt.query_map([device], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The playlists holding each of `tracks`: (track, playlist) pairs.
    pub fn lists_holding(&self, tracks: &[i64]) -> Result<Vec<(i64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT node_id FROM playlist_entries WHERE track_id = ?1")?;
        let mut out = Vec::new();
        for &track in tracks {
            let nodes = stmt.query_map([track], |r| r.get::<_, i64>(0))?;
            for node in nodes {
                out.push((track, node?));
            }
        }
        Ok(out)
    }

    /// The identities listed by every playlist taken from any device, but
    /// `device`'s playlist `node_key`.
    pub fn remote_uids_elsewhere(&self, device: &str, node_key: &str) -> Result<BTreeSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT track_uid FROM remote_entries \
             WHERE NOT (device = ?1 AND node_key = ?2)",
        )?;
        let rows = stmt.query_map(params![device, node_key], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes `device`'s playlist `node_key` out of what was taken from it:
    /// the playlist, its entries, the choice to keep its audio, and the
    /// device's tracks and cues no other of its playlists lists. The device
    /// itself stays (its heading, and a new offer from it).
    pub fn remote_discard(&mut self, device: &str, node_key: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        for sql in [
            "DELETE FROM remote_entries WHERE device = ?1 AND node_key = ?2",
            "DELETE FROM remote_playlists WHERE device = ?1 AND key = ?2",
            "DELETE FROM remote_keep WHERE device = ?1 AND node_key = ?2",
        ] {
            tx.execute(sql, params![device, node_key])?;
        }
        let unlisted = "NOT EXISTS (SELECT 1 FROM remote_entries e \
                        WHERE e.device = ?1 AND e.track_uid = {uid})";
        tx.execute(
            &format!(
                "DELETE FROM remote_cues WHERE device = ?1 AND {}",
                unlisted.replace("{uid}", "remote_cues.track_uid")
            ),
            [device],
        )?;
        tx.execute(
            &format!(
                "DELETE FROM remote_tracks WHERE device = ?1 AND {}",
                unlisted.replace("{uid}", "remote_tracks.uid")
            ),
            [device],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Makes `device`'s playlist `node_key` a playlist of this library,
    /// named `name`, holding in order the tracks of it this library has;
    /// the shared one is then discarded, its tracks kept. Returns the new
    /// playlist.
    pub fn remote_keep_as_playlist(
        &mut self,
        device: &str,
        node_key: &str,
        name: &str,
    ) -> Result<i64> {
        let uids = self.remote_playlist_uids(device, node_key)?;
        let local: Vec<i64> = self
            .remote_tracks_of(device, &uids)?
            .into_iter()
            .filter_map(|l| l.local_id)
            .collect();
        let list = self.create_playlist_named(None, name)?;
        self.add_to_playlist(list, &local)?;
        self.remote_discard(device, node_key)?;
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::remote::Table;
    use crate::{Library, NodeKind};

    const GIVER: &str = "giver-1";

    /// A giver's two playlists: "Set" (a, b) and "Late" (b, c).
    fn given(lib: &mut Library) {
        lib.remote_begin(GIVER, "Ana", true).unwrap();
        let tracks = ["a", "b", "c"].map(|n| json!({"uid": n, "title": n}));
        lib.remote_import_batch(GIVER, Table::Tracks, &tracks, 3)
            .unwrap();
        let cues = ["a", "c"].map(|n| json!({"track_uid": n, "name": "x", "start_s": 1.0}));
        lib.remote_import_batch(GIVER, Table::Cues, &cues, 2)
            .unwrap();
        let lists = [("set", "Set"), ("late", "Late")]
            .map(|(k, n)| json!({"key": k, "kind": "playlist", "name": n}));
        lib.remote_import_batch(GIVER, Table::Playlists, &lists, 2)
            .unwrap();
        let entries = [("set", "a"), ("set", "b"), ("late", "b"), ("late", "c")]
            .map(|(k, u)| json!({"node_key": k, "position": 0, "track_uid": u}));
        lib.remote_import_batch(GIVER, Table::Entries, &entries, 4)
            .unwrap();
        lib.remote_keep_all(GIVER).unwrap();
    }

    #[test]
    fn discarding_takes_the_playlist_and_what_only_it_listed() {
        let mut lib = Library::open_in_memory().unwrap();
        given(&mut lib);
        assert_eq!(
            lib.remote_uids_elsewhere(GIVER, "set").unwrap(),
            ["b", "c"].map(String::from).into()
        );
        lib.remote_discard(GIVER, "set").unwrap();
        let names: Vec<String> = lib
            .remote_playlists(GIVER)
            .unwrap()
            .into_iter()
            .map(|n| n.name)
            .collect();
        assert_eq!(names, ["Late"]);
        assert_eq!(lib.remote_match_counts(GIVER).unwrap().1, 2, "a is gone");
        assert!(
            lib.remote_cues(GIVER, "a").unwrap().is_empty(),
            "a's cues go"
        );
        assert_eq!(lib.remote_cues(GIVER, "c").unwrap().len(), 1);
        assert_eq!(lib.remote_kept(GIVER).unwrap(), ["late"]);
        // The last one goes too; the device stays, as its heading.
        lib.remote_discard(GIVER, "late").unwrap();
        assert!(
            lib.remote_playlists(GIVER).unwrap().is_empty(),
            "no playlist left"
        );
        assert_eq!(lib.remote_match_counts(GIVER).unwrap().1, 0);
        assert_eq!(lib.remote_devices().unwrap().len(), 1);
    }

    #[test]
    fn received_tracks_and_the_lists_holding_them_are_read() {
        let mut lib = Library::open_in_memory().unwrap();
        let dir = crate::test_files::scratch("discard");
        let ids: Vec<i64> = [1u8, 2]
            .map(|n| {
                let path = dir.join(format!("Song {n}.flac"));
                std::fs::write(&path, [n; 64]).unwrap();
                lib.add_read_files(vec![(path, crate::FileFacts::default())])
                    .unwrap()[0]
                    .unwrap()
            })
            .into();
        lib.set_track_uid(ids[0], "a").unwrap();
        lib.mark_received(ids[0], GIVER, "Ana").unwrap();
        lib.mark_received(ids[1], "other", "Bo").unwrap();
        assert_eq!(
            lib.received_tracks_of(GIVER).unwrap(),
            [(ids[0], "a".to_owned())]
        );
        let list = lib
            .create_node(None, NodeKind::Playlist, "Mine", None)
            .unwrap();
        lib.add_to_playlist(list, &[ids[0]]).unwrap();
        assert_eq!(lib.lists_holding(&ids).unwrap(), [(ids[0], list)]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_shared_playlist_kept_becomes_one_of_this_library() {
        let mut lib = Library::open_in_memory().unwrap();
        given(&mut lib);
        let dir = crate::test_files::scratch("keep-shared");
        let ids: Vec<i64> = ["b", "a"]
            .map(|uid| {
                let path = dir.join(format!("{uid}.flac"));
                std::fs::write(&path, uid.as_bytes().repeat(64)).unwrap();
                let id = lib
                    .add_read_files(vec![(path, crate::FileFacts::default())])
                    .unwrap()[0]
                    .unwrap();
                lib.set_track_uid(id, uid).unwrap();
                id
            })
            .into();
        let list = lib.remote_keep_as_playlist(GIVER, "set", "Set").unwrap();
        // "Set" lists a then b; both are here (c, not in it, is not).
        assert_eq!(lib.node_tracks(list).unwrap(), [ids[1], ids[0]]);
        let names: Vec<String> = lib
            .remote_playlists(GIVER)
            .unwrap()
            .into_iter()
            .map(|n| n.name)
            .collect();
        assert_eq!(names, ["Late"], "the shared one is gone");
        std::fs::remove_dir_all(&dir).ok();
    }
}

//! The library's side of Wi-Fi sync stage 3, sharing playlists with other
//! people: what a guest may see (a [`Scope`] worked out from the playlists the
//! guest was given, never wider), the playlists that can be shared, who a
//! pulled device is to this one (a computer, or a giver of playlists), and
//! the mark on tracks that arrived from a giver.

use std::path::PathBuf;

use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter};

use crate::{Library, Result, drives};

/// The most playlists one guest can be given.
pub const MAX_SHARED: usize = 500;

/// What a pulled device is to this one.
pub const ROLE_COMPUTER: &str = "computer";
/// A person that shared playlists with this device (the guest's side).
pub const ROLE_GIVER: &str = "giver";

/// Everything a guest may read: the playlists it was given and the tracks
/// in them (only tracks that have an identity). Made from the grants at the
/// moment of each request, in the same step as the read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// Ids of the granted playlists (never folders or smart lists), sorted.
    pub(crate) nodes: Vec<i64>,
    /// Ids of the tracks in them, sorted.
    pub(crate) tracks: Vec<i64>,
}

impl Scope {
    pub fn playlist_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    /// Whether the track with this local id is inside the scope.
    pub fn has_track(&self, id: i64) -> bool {
        self.tracks.binary_search(&id).is_ok()
    }
}

/// `(1, 2, 3)` for a SQL `IN`; an empty list gives one that matches nothing.
/// Only integers go in, so there is nothing to escape.
pub(crate) fn in_list(ids: &[i64]) -> String {
    if ids.is_empty() {
        return "(-1)".to_owned();
    }
    let items: Vec<String> = ids.iter().map(i64::to_string).collect();
    format!("({})", items.join(", "))
}

/// What a set of shared playlists holds, see `Library::shared_totals`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SharedTotals {
    pub playlists: usize,
    pub tracks: usize,
    pub identified: usize,
}

/// A playlist the owner can share, as the picker lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sharable {
    pub key: String,
    pub name: String,
    /// Tracks in it.
    pub tracks: usize,
    /// Of those, the ones that have an identity yet (only these are given out).
    pub identified: usize,
}

impl Library {
    /// The scope of the playlists with these keys. A key that is not a
    /// playlist (a folder, a smart list, an unknown text) adds nothing.
    pub fn shared_scope(&self, keys: &[String]) -> Result<Scope> {
        let hidden = self.hidden_node_ids()?;
        let mut nodes: Vec<i64> = Vec::new();
        for chunk in keys.iter().take(MAX_SHARED).collect::<Vec<_>>().chunks(200) {
            let marks = vec!["?"; chunk.len()].join(", ");
            let mut stmt = self.conn.prepare(&format!(
                "SELECT id FROM nodes WHERE kind = 'playlist' \
                 AND COALESCE(uuid, 'n' || id) IN ({marks})"
            ))?;
            let found = stmt.query_map(
                params_from_iter(chunk.iter().map(|k| Sql::Text((*k).clone()))),
                |r| r.get::<_, i64>(0),
            )?;
            for id in found {
                let id = id?;
                if !hidden.contains(&id) {
                    nodes.push(id);
                }
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT e.track_id FROM playlist_entries e \
             JOIN tracks t ON t.id = e.track_id \
             WHERE t.uid IS NOT NULL AND e.node_id IN {} ORDER BY e.track_id",
            in_list(&nodes)
        ))?;
        let tracks = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Scope { nodes, tracks })
    }

    /// What sharing these playlists comes to, for telling the owner before
    /// an invitation: how many of the keys are playlists, how many distinct
    /// tracks they hold, and how many of those have an identity (only
    /// those are given out).
    pub fn shared_totals(&self, keys: &[String]) -> Result<SharedTotals> {
        let scope = self.shared_scope(keys)?;
        let tracks: i64 = self.conn.query_row(
            &format!(
                "SELECT COUNT(DISTINCT track_id) FROM playlist_entries \
                 WHERE track_id IS NOT NULL AND node_id IN {}",
                in_list(&scope.nodes)
            ),
            [],
            |r| r.get(0),
        )?;
        Ok(SharedTotals {
            playlists: scope.playlist_count(),
            tracks: usize::try_from(tracks).unwrap_or(0),
            identified: scope.track_count(),
        })
    }

    /// The audio file of the track with this identity, for a guest: found
    /// only among the tracks of `scope`, so a track that is in no granted
    /// playlist is as good as unknown, whatever its identity.
    pub fn shared_audio_file_of(&self, uid: &str, scope: &Scope) -> Result<Option<PathBuf>> {
        if uid.is_empty() {
            return Ok(None);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM tracks WHERE uid = ?1 ORDER BY id")?;
        let rows = stmt.query_map([uid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, path) = row?;
            if !scope.has_track(id) {
                continue;
            }
            let path = PathBuf::from(drives::file_part(&path));
            if path.is_file() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// The size in bytes of the audio files of the tracks in `keys`, for
    /// telling the sender what an offer weighs. A file that cannot be read
    /// (a drive that is away) counts for nothing.
    pub fn shared_audio_bytes(&self, keys: &[String]) -> Result<u64> {
        let scope = self.shared_scope(keys)?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT path FROM tracks WHERE id IN {}",
            in_list(&scope.tracks)
        ))?;
        let paths = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(paths
            .iter()
            .filter_map(|p| std::fs::metadata(drives::file_part(p)).ok())
            .map(|m| m.len())
            .sum())
    }

    /// The share key of a playlist by its node id, `None` for anything that
    /// cannot be shared (a folder, a smart list, a list the browser hides).
    pub fn sharable_key_of(&self, node_id: i64) -> Result<Option<String>> {
        if self.hidden_node_ids()?.contains(&node_id) {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(uuid, 'n' || id) FROM nodes WHERE id = ?1 AND kind = 'playlist'",
        )?;
        let mut rows = stmt.query_map([node_id], |r| r.get::<_, String>(0))?;
        rows.next().transpose().map_err(Into::into)
    }

    /// The ids of the lists the browser hides: a name that starts with `_`
    /// (loops, recordings) and everything under such a folder. Never shared.
    fn hidden_node_ids(&self) -> Result<std::collections::HashSet<i64>> {
        let nodes = self.nodes()?;
        let shown: std::collections::HashSet<i64> = crate::playlists::visible(&nodes)
            .iter()
            .map(|n| n.id)
            .collect();
        Ok(nodes
            .iter()
            .map(|n| n.id)
            .filter(|id| !shown.contains(id))
            .collect())
    }

    /// The playlists that can be shared (not folders, not smart lists), by name.
    pub fn sharable_playlists(&self) -> Result<Vec<Sharable>> {
        let hidden = self.hidden_node_ids()?;
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(n.uuid, 'n' || n.id), n.name, \
             (SELECT COUNT(DISTINCT e.track_id) FROM playlist_entries e WHERE e.node_id = n.id), \
             (SELECT COUNT(DISTINCT e.track_id) FROM playlist_entries e \
              JOIN tracks t ON t.id = e.track_id WHERE e.node_id = n.id AND t.uid IS NOT NULL) \
             , n.id FROM nodes n WHERE n.kind = 'playlist' ORDER BY n.name COLLATE NOCASE, n.id",
        )?;
        let rows = stmt.query_map([], |r| {
            let count = |i| r.get::<_, i64>(i).map(|n| usize::try_from(n).unwrap_or(0));
            Ok((
                r.get::<_, i64>(4)?,
                Sharable {
                    key: r.get(0)?,
                    name: r.get(1)?,
                    tracks: count(2)?,
                    identified: count(3)?,
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, playlist) = row?;
            if !hidden.contains(&id) {
                out.push(playlist);
            }
        }
        Ok(out)
    }

    /// Says what a pulled device is to this one ([`ROLE_COMPUTER`] or
    /// [`ROLE_GIVER`]); a pull from it keeps the role.
    pub fn remote_set_role(&mut self, device: &str, role: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO remote_devices (device, name, complete, role) VALUES (?1, '', 0, ?2) \
             ON CONFLICT(device) DO UPDATE SET role = ?2",
            params![device, role],
        )?;
        Ok(())
    }

    /// The devices taken in from, with their role: id, name, whether the
    /// last pull finished, role.
    pub fn remote_devices_with_role(&self) -> Result<Vec<(String, String, bool, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT device, name, complete, role FROM remote_devices ORDER BY name, device",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Chooses every playlist `device` gave, so its audio is brought over
    /// when asked (a giver shared them with audio included).
    pub fn remote_keep_all(&mut self, device: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO remote_keep (device, node_key) \
             SELECT device, key FROM remote_playlists WHERE device = ?1 AND kind != 'folder'",
            [device],
        )?;
        Ok(())
    }

    /// Marks a track as one that came from a giver (`device`, named `giver`).
    pub fn mark_received(&mut self, track_id: i64, device: &str, giver: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO received_tracks (track_id, device, giver) VALUES (?1, ?2, ?3)",
            params![track_id, device, giver],
        )?;
        Ok(())
    }

    /// Who gave the track with this id, when it was received.
    pub fn received_from(&self, track_id: i64) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT giver FROM received_tracks WHERE track_id = ?1 \
             AND EXISTS (SELECT 1 FROM tracks WHERE id = ?1)",
        )?;
        let mut rows = stmt.query_map([track_id], |r| r.get::<_, String>(0))?;
        Ok(rows.next().transpose()?)
    }

    /// The ids of the tracks that were received (ones since removed are left out).
    pub fn received_ids(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT r.track_id FROM received_tracks r JOIN tracks t ON t.id = r.track_id \
             ORDER BY r.track_id",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::remote::Table;
    use crate::{FileFacts, NodeKind};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fades-remote-share-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Four tracks with files and identities, a shared playlist of the first
    /// two, a private one of the last two, a folder and a smart list.
    fn owner(dir: &std::path::Path) -> (Library, Vec<(i64, String)>, String, String) {
        let mut lib = Library::open_in_memory().unwrap();
        let mut tracks = Vec::new();
        for n in 0..4u8 {
            let path = dir.join(format!("Artist {n} - Song {n}.flac"));
            std::fs::write(&path, [n; 64]).unwrap();
            let id = lib
                .add_read_files(vec![(path, FileFacts::default())])
                .unwrap()[0]
                .unwrap();
            lib.set_track_uid(id, &format!("uid{n}")).unwrap();
            tracks.push((id, format!("uid{n}")));
        }
        let folder = lib
            .create_node(None, NodeKind::Folder, "Sets", None)
            .unwrap();
        let shared = lib
            .create_node(Some(folder), NodeKind::Playlist, "Shared", None)
            .unwrap();
        let private = lib
            .create_node(Some(folder), NodeKind::Playlist, "Private", None)
            .unwrap();
        lib.add_to_playlist(shared, &[tracks[0].0, tracks[1].0])
            .unwrap();
        lib.add_to_playlist(private, &[tracks[2].0, tracks[3].0])
            .unwrap();
        lib.create_node(None, NodeKind::Smartlist, "Everything", Some("rating >= 0"))
            .ok();
        let key = |name: &str| {
            lib.sharable_playlists()
                .unwrap()
                .into_iter()
                .find(|p| p.name == name)
                .unwrap()
                .key
        };
        let (shared_key, private_key) = (key("Shared"), key("Private"));
        (lib, tracks, shared_key, private_key)
    }

    fn all_rows(lib: &Library, scope: &Scope, table: Table) -> Vec<serde_json::Value> {
        let mut rows = Vec::new();
        let mut after = 0;
        loop {
            let batch = lib.export_shared(table, after, 2, scope).unwrap();
            if batch.rows.is_empty() {
                return rows;
            }
            after = batch.next;
            rows.extend(batch.rows);
        }
    }

    #[test]
    fn a_scope_holds_only_the_granted_playlists_and_their_tracks() {
        let dir = scratch("scope");
        let (lib, tracks, shared, private) = owner(&dir);
        let scope = lib.shared_scope(std::slice::from_ref(&shared)).unwrap();
        assert_eq!((scope.playlist_count(), scope.track_count()), (1, 2));
        assert_eq!(
            lib.shared_totals(std::slice::from_ref(&shared)).unwrap(),
            SharedTotals {
                playlists: 1,
                tracks: 2,
                identified: 2
            }
        );
        assert!(scope.has_track(tracks[0].0) && !scope.has_track(tracks[2].0));
        // A folder, a smart list, an unknown key and a key that is not even a
        // key add nothing.
        let nothing: Vec<String> = ["n1", "n99", "", "'); DROP TABLE nodes;--", "%"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(lib.shared_scope(&nothing).unwrap(), Scope::default());
        assert_eq!(lib.shared_scope(&[]).unwrap(), Scope::default());
        let both = lib.shared_scope(&[shared, private]).unwrap();
        assert_eq!((both.playlist_count(), both.track_count()), (2, 4));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_shared_export_never_carries_anything_outside_the_scope() {
        let dir = scratch("export");
        let (lib, _, shared, _) = owner(&dir);
        let scope = lib.shared_scope(&[shared]).unwrap();
        let text = |table| serde_json::to_string(&all_rows(&lib, &scope, table)).unwrap();
        let tracks = text(Table::Tracks);
        assert!(tracks.contains("uid0") && tracks.contains("uid1"));
        assert!(!tracks.contains("uid2") && !tracks.contains("uid3"));
        let playlists = text(Table::Playlists);
        assert!(playlists.contains("Shared"));
        for hidden in ["Private", "Sets", "Everything"] {
            assert!(!playlists.contains(hidden), "{hidden} leaked");
        }
        // Flat: no folder is named as the parent.
        assert!(
            all_rows(&lib, &scope, Table::Playlists)
                .iter()
                .all(|n| n["parent_key"].is_null())
        );
        let entries = text(Table::Entries);
        assert!(entries.contains("uid0") && !entries.contains("uid2"));
        assert_eq!(all_rows(&lib, &scope, Table::Smart).len(), 0);
        // The whole-library export is unchanged and does carry the rest.
        let all = lib.export_batch(Table::Tracks, 0, 100).unwrap();
        assert_eq!(all.rows.len(), 4);
        // Nothing carries a path.
        assert!(!tracks.contains(".flac") && !tracks.contains("path"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_scope_with_nothing_exports_nothing() {
        let dir = scratch("empty");
        let (lib, _, _, _) = owner(&dir);
        let scope = Scope::default();
        for table in Table::ALL {
            assert!(all_rows(&lib, &scope, table).is_empty(), "{table:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_guest_finds_the_audio_of_its_tracks_only() {
        let dir = scratch("audio");
        let (lib, _, shared, _) = owner(&dir);
        let scope = lib.shared_scope(&[shared]).unwrap();
        assert!(lib.shared_audio_file_of("uid0", &scope).unwrap().is_some());
        assert!(lib.shared_audio_file_of("uid1", &scope).unwrap().is_some());
        // A known identity that is in no granted playlist is not found.
        for asked in ["uid2", "uid3", "", "../x", "nothing"] {
            assert_eq!(
                lib.shared_audio_file_of(asked, &scope).unwrap(),
                None,
                "{asked}"
            );
        }
        // The owner's own lookup still finds every track.
        assert!(lib.audio_file_of("uid2").unwrap().is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_picker_lists_playlists_only_with_what_is_identified() {
        let dir = scratch("picker");
        let (mut lib, _, _, _) = owner(&dir);
        let extra = lib
            .create_node(None, NodeKind::Playlist, "alpha", None)
            .unwrap();
        let path = dir.join("Unknown.flac");
        std::fs::write(&path, [9u8; 8]).unwrap();
        let id = lib
            .add_read_files(vec![(path, FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        lib.add_to_playlist(extra, &[id]).unwrap();
        let list = lib.sharable_playlists().unwrap();
        let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Private", "Shared"]);
        let alpha = &list[0];
        assert_eq!((alpha.tracks, alpha.identified), (1, 0));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn roles_keep_across_pulls_and_old_rows_read_as_computers() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.remote_begin("a", "A", true).unwrap();
        lib.remote_begin("b", "B", true).unwrap();
        lib.remote_set_role("b", ROLE_GIVER).unwrap();
        lib.remote_begin("b", "B", true).unwrap();
        let roles: Vec<(String, String)> = lib
            .remote_devices_with_role()
            .unwrap()
            .into_iter()
            .map(|(id, _, _, role)| (id, role))
            .collect();
        assert_eq!(
            roles,
            [
                ("a".into(), ROLE_COMPUTER.into()),
                ("b".into(), ROLE_GIVER.into())
            ]
        );
        // A role can be set before the first pull makes the row.
        lib.remote_set_role("c", ROLE_GIVER).unwrap();
        assert_eq!(lib.remote_devices().unwrap().len(), 3);
    }

    #[test]
    fn a_giver_s_playlists_are_all_kept_and_received_tracks_are_marked() {
        let dir = scratch("received");
        let (mut lib, tracks, _, _) = owner(&dir);
        lib.remote_begin("g", "Giver", true).unwrap();
        let rows = vec![
            serde_json::json!({"key": "p1", "kind": "playlist", "name": "One"}),
            serde_json::json!({"key": "f1", "kind": "folder", "name": "Folder"}),
        ];
        lib.remote_import_batch("g", Table::Playlists, &rows, 2)
            .unwrap();
        lib.remote_keep_all("g").unwrap();
        lib.remote_keep_all("g").unwrap();
        assert_eq!(lib.remote_kept("g").unwrap(), ["p1"]);
        assert_eq!(lib.received_from(tracks[0].0).unwrap(), None);
        lib.mark_received(tracks[0].0, "g", "Giver").unwrap();
        assert_eq!(
            lib.received_from(tracks[0].0).unwrap().as_deref(),
            Some("Giver")
        );
        assert_eq!(lib.received_ids().unwrap(), [tracks[0].0]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_file_from_before_roles_gets_the_column_and_reads_as_computers() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.remote_begin("old", "Old", true).unwrap();
        lib.conn
            .execute_batch("ALTER TABLE remote_devices DROP COLUMN role")
            .unwrap();
        crate::remote::migrate(&lib.conn).unwrap();
        assert_eq!(
            lib.remote_devices_with_role().unwrap(),
            [("old".into(), "Old".into(), false, ROLE_COMPUTER.into())]
        );
    }

    #[test]
    fn the_in_list_is_integers_only_and_never_empty() {
        assert_eq!(in_list(&[]), "(-1)");
        assert_eq!(in_list(&[3, 5]), "(3, 5)");
    }

    #[test]
    fn hidden_playlists_are_never_offered_and_never_granted() {
        let dir = scratch("hidden");
        let (mut lib, _, shared, _) = owner(&dir);
        let loops = lib.recordings_list().unwrap();
        let under = lib
            .create_node(None, NodeKind::Folder, "_Work", None)
            .unwrap();
        lib.create_node(Some(under), NodeKind::Playlist, "Inside", None)
            .unwrap();
        let names: Vec<String> = lib
            .sharable_playlists()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert!(names.contains(&"Shared".to_owned()));
        for hidden in ["_RECORDINGS", "Inside"] {
            assert!(!names.iter().any(|n| n == hidden), "{hidden} offered");
        }
        // Even a stored grant of a hidden list adds nothing.
        let keys = lib
            .nodes()
            .unwrap()
            .into_iter()
            .filter(|n| n.id == loops || n.name == "Inside")
            .map(|n| format!("n{}", n.id))
            .collect::<Vec<_>>();
        assert_eq!(lib.shared_scope(&keys).unwrap().playlist_count(), 0);
        assert_eq!(lib.shared_scope(&[shared]).unwrap().playlist_count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}

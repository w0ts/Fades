//! What this library remembers of received music, in two local tables that
//! never travel: where each received file went (`received_files`) and the
//! folder each sender has in each destination folder (`received_senders`). And the one way a received
//! file's row follows it when it moves: [`Library::repoint`], the path
//! alone, never a synced edit.

use rusqlite::{OptionalExtension as _, Transaction, params};

use crate::{Library, Result};

pub(crate) const SCHEMA: &str = r"
CREATE TABLE IF NOT EXISTS received_files (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    origin TEXT NOT NULL DEFAULT '',
    sender TEXT NOT NULL DEFAULT '',
    place TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS received_files_sender ON received_files(sender);
CREATE TABLE IF NOT EXISTS received_senders (
    sender TEXT NOT NULL,
    root TEXT NOT NULL DEFAULT '',
    folder TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (sender, root)
);
";

/// The separators a stored path may use (Windows paths may hold either).
const SEPARATORS: [char; 2] = ['/', '\\'];
/// A row's path lies inside the folder `?1`.
const UNDER: &str = "(substr(path, 1, length(?1) + 1) = ?1 || '/' \
     OR substr(path, 1, length(?1) + 1) = ?1 || char(92))";

/// How a received file came.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    /// Fades Sync, from one of the person's own devices.
    Sync,
    /// Fades Sync, from playlists another person shares.
    ShareIn,
    /// Fades Sync, audio a guest added to a shared playlist.
    Back,
    /// Fades Share (Wi-Fi send and accept).
    Share,
}

impl Origin {
    pub const ALL: [Self; 4] = [Self::Sync, Self::ShareIn, Self::Back, Self::Share];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::ShareIn => "share-in",
            Self::Back => "back",
            Self::Share => "share",
        }
    }

    /// `None` for a word of a later version.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.as_str() == text)
    }
}

/// Where one received file went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFile {
    pub track_id: i64,
    pub origin: Origin,
    /// The sender's ID (a device ID, or a paired computer's fingerprint).
    pub sender: String,
    /// The place the sender gave, as cleaned here (`Techno/a.mp3`); empty
    /// when it gave none and the file went under its name alone.
    pub place: String,
}

/// A received file as its row has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedFile {
    pub track_id: i64,
    pub path: String,
    pub uid: Option<String>,
    pub place: String,
}

/// A sender and the folder its files go into in one destination folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    pub sender: String,
    /// The destination folder (a collection's folder for receiving).
    pub root: String,
    /// The folder's name, inside `root`.
    pub folder: String,
    /// The name the sender had when the folder was named.
    pub name: String,
}

fn sender_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Sender> {
    Ok(Sender {
        sender: r.get(0)?,
        root: r.get(1)?,
        folder: r.get(2)?,
        name: r.get(3)?,
    })
}

/// Whether the library has the change journal's switch (it synced once).
fn has_mute(tx: &Transaction<'_>) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sync_mute')",
        [],
        |r| r.get(0),
    )?)
}

/// Runs `f` with the change journal muted (when there is one) and puts it
/// back as it was.
fn muted<T>(tx: &Transaction<'_>, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
    if !has_mute(tx)? {
        return f(tx);
    }
    let was: i64 = tx.query_row("SELECT muted FROM sync_mute", [], |r| r.get(0))?;
    tx.execute("UPDATE sync_mute SET muted = 1", [])?;
    let out = f(tx)?;
    tx.execute("UPDATE sync_mute SET muted = ?1", params![was])?;
    Ok(out)
}

impl Library {
    /// Points rows at the new paths of their files, in one transaction: the
    /// path alone (cues, grid, lists, history and stems are keyed by row or
    /// content and stay), with the journal muted: a path never travels.
    /// Returns how many rows changed.
    pub fn repoint(&mut self, moves: &[(i64, String)]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let changed = muted(&tx, |tx| {
            let mut n = 0;
            for (id, path) in moves {
                n += tx.execute(
                    "UPDATE tracks SET path = ?2 WHERE id = ?1 AND path != ?2",
                    params![id, path],
                )?;
            }
            Ok(n)
        })?;
        tx.commit()?;
        Ok(changed)
    }

    /// Points every row under the folder `from` at the same place under
    /// `to` (a folder renamed, a drive mounted elsewhere), as [`repoint`]
    /// does. Returns how many rows changed.
    ///
    /// [`repoint`]: Library::repoint
    pub fn repoint_folder(&mut self, from: &str, to: &str) -> Result<usize> {
        let (from, to) = (
            from.trim_end_matches(SEPARATORS),
            to.trim_end_matches(SEPARATORS),
        );
        if from.is_empty() || from == to {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let changed = muted(&tx, |tx| {
            Ok(tx.execute(
                &format!(
                    "UPDATE tracks SET path = ?2 || substr(path, length(?1) + 1) WHERE {UNDER}"
                ),
                params![from, to],
            )?)
        })?;
        tx.commit()?;
        Ok(changed)
    }

    /// Points the rows of the file at `from` (a file added more than once
    /// has several: `…#2`) at `to`, as [`repoint`] does. Returns how many
    /// rows changed: none when they were there already.
    ///
    /// [`repoint`]: Library::repoint
    pub fn repoint_file(&mut self, from: &str, to: &str) -> Result<usize> {
        if from == to {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let changed = muted(&tx, |tx| {
            let more: Vec<String> = {
                // `$` comes after `#`: every path that goes on with `#`.
                let mut stmt = tx.prepare_cached(
                    "SELECT path FROM tracks WHERE path > ?1 || '#' AND path < ?1 || '$'",
                )?;
                let rows = stmt.query_map([from], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut update = tx.prepare_cached("UPDATE tracks SET path = ?2 WHERE path = ?1")?;
            let mut n = update.execute([from, to])?;
            for path in more {
                if crate::drives::file_part(&path) == from {
                    let number = &path[from.len()..];
                    n += update.execute([path.as_str(), &format!("{to}{number}")])?;
                }
            }
            Ok(n)
        })?;
        tx.commit()?;
        Ok(changed)
    }

    /// Points the senders' destination folders that are `from` or lie
    /// under it at the same place under `to` (a folder renamed). Returns
    /// how many rows changed.
    pub fn repoint_sender_roots(&mut self, from: &str, to: &str) -> Result<usize> {
        let (from, to) = (
            from.trim_end_matches(SEPARATORS),
            to.trim_end_matches(SEPARATORS),
        );
        if from.is_empty() || from == to {
            return Ok(0);
        }
        let under = UNDER.replace("path", "root");
        Ok(self.conn.execute(
            &format!(
                "UPDATE OR IGNORE received_senders \
                 SET root = ?2 || substr(root, length(?1) + 1) WHERE root = ?1 OR {under}"
            ),
            params![from, to],
        )?)
    }

    /// The path of row `id`.
    pub fn path_of_row(&self, id: i64) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare("SELECT path FROM tracks WHERE id = ?1")?;
        let mut rows = stmt.query_map([id], |r| r.get(0))?;
        Ok(rows.next().transpose()?)
    }

    /// Who gave received track `track_id` over Wi-Fi: (device, giver).
    pub fn received_giver(&self, track_id: i64) -> Result<Option<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT device, giver FROM received_tracks WHERE track_id = ?1")?;
        let mut rows = stmt.query_map([track_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.next().transpose()?)
    }

    /// The rows whose file lies under the folder `dir`: (row, path).
    pub fn tracks_under_folder(&self, dir: &str) -> Result<Vec<(i64, String)>> {
        let dir = dir.trim_end_matches(SEPARATORS);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, path FROM tracks WHERE {UNDER} ORDER BY id"
        ))?;
        let rows = stmt.query_map([dir], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The row whose path is `path` exactly, with its identity: (row, uid).
    pub fn row_at_path(&self, path: &str) -> Result<Option<(i64, Option<String>)>> {
        Ok(self
            .conn
            .query_row("SELECT id, uid FROM tracks WHERE path = ?1", [path], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    /// The rows of the track identity `uid` (stand-ins included): (row, path).
    pub fn rows_of_uid(&self, uid: &str) -> Result<Vec<(i64, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM tracks WHERE uid = ?1 ORDER BY id")?;
        let rows = stmt.query_map([uid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Remembers where a received file went (replacing what was known).
    pub fn mark_received_file(&self, file: &ReceivedFile) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO received_files (track_id, origin, sender, place) \
             VALUES (?1, ?2, ?3, ?4)",
            params![file.track_id, file.origin.as_str(), file.sender, file.place],
        )?;
        Ok(())
    }

    /// Where the received file of a row went, when it is one.
    pub fn received_file(&self, track_id: i64) -> Result<Option<ReceivedFile>> {
        Ok(self
            .conn
            .query_row(
                "SELECT track_id, origin, sender, place FROM received_files WHERE track_id = ?1",
                [track_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?
            .and_then(|(track_id, origin, sender, place)| {
                Some(ReceivedFile {
                    track_id,
                    origin: Origin::parse(&origin)?,
                    sender,
                    place,
                })
            }))
    }

    /// The received files of a sender, with their rows' paths now.
    pub fn received_files_of(&self, sender: &str) -> Result<Vec<PlacedFile>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.path, t.uid, f.place FROM received_files f \
             JOIN tracks t ON t.id = f.track_id WHERE f.sender = ?1 ORDER BY t.id",
        )?;
        let rows = stmt.query_map([sender], |r| {
            Ok(PlacedFile {
                track_id: r.get(0)?,
                path: r.get(1)?,
                uid: r.get(2)?,
                place: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forgets the received files of these rows (their files were removed).
    pub fn forget_received_files(&self, ids: &[i64]) -> Result<()> {
        for id in ids {
            self.conn
                .execute("DELETE FROM received_files WHERE track_id = ?1", [id])?;
        }
        Ok(())
    }

    /// The folder a sender has in the destination folder `root`, once its
    /// first file arrived there.
    pub fn received_sender(&self, sender: &str, root: &str) -> Result<Option<Sender>> {
        Ok(self
            .conn
            .query_row(
                "SELECT sender, root, folder, name FROM received_senders \
                 WHERE sender = ?1 AND root = ?2",
                [sender, root],
                sender_of,
            )
            .optional()?)
    }

    /// Every sender's folder, in every destination folder.
    pub fn received_senders(&self) -> Result<Vec<Sender>> {
        let mut stmt = self.conn.prepare(
            "SELECT sender, root, folder, name FROM received_senders ORDER BY sender, root",
        )?;
        let rows = stmt.query_map([], sender_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps a sender's folder in a destination (new, or renamed).
    pub fn set_received_sender(&self, sender: &Sender) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO received_senders (sender, root, folder, name) \
             VALUES (?1, ?2, ?3, ?4)",
            params![sender.sender, sender.root, sender.folder, sender.name],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;

    fn library() -> (Library, i64) {
        let lib = Library::open_in_memory().expect("library");
        lib.conn
            .execute(
                "INSERT INTO tracks (path, title, uid) VALUES ('/staging/u1/a.mp3', 'A', 'u1')",
                [],
            )
            .expect("track");
        let id = lib.conn.last_insert_rowid();
        (lib, id)
    }

    fn path_of(lib: &Library, id: i64) -> String {
        lib.track(id).expect("q").expect("row").path
    }

    #[test]
    fn a_repoint_changes_the_path_and_keeps_lists_and_cues() {
        let (mut lib, id) = library();
        let list = lib
            .create_node(None, NodeKind::Playlist, "Set", None)
            .expect("list");
        lib.add_to_playlist(list, &[id]).expect("add");
        lib.conn
            .execute(
                "INSERT INTO cues (track_id, position, kind, start_s) VALUES (?1, 0, 0, 12.5)",
                [id],
            )
            .expect("cue");
        let moved = lib
            .repoint(&[(id, "/Received/Salim/a.mp3".to_owned())])
            .expect("repoint");
        assert_eq!(moved, 1);
        assert_eq!(path_of(&lib, id), "/Received/Salim/a.mp3");
        assert_eq!(lib.node_tracks(list).expect("entries"), [id]);
        assert_eq!(lib.cues(id).expect("cues").len(), 1);
        assert_eq!(
            lib.repoint(&[(id, "/Received/Salim/a.mp3".to_owned())])
                .expect("again"),
            0,
            "nothing to change"
        );
    }

    #[test]
    fn a_files_rows_follow_it_all_of_them_or_none() {
        let mut lib = Library::open_in_memory().expect("library");
        for path in ["/a/x.mp3", "/a/x.mp3#2", "/a/x.mp3 #1.mp3", "/b/taken.mp3"] {
            lib.conn
                .execute("INSERT INTO tracks (path, title) VALUES (?1, 'A')", [path])
                .expect("track");
        }
        assert_eq!(lib.repoint_file("/a/x.mp3", "/b/y.mp3").expect("moved"), 2);
        let paths = |lib: &Library| -> Vec<String> {
            let rows = lib.tracks().expect("rows");
            rows.into_iter().map(|t| t.path).collect()
        };
        let now = ["/b/y.mp3", "/b/y.mp3#2", "/a/x.mp3 #1.mp3", "/b/taken.mp3"];
        assert_eq!(paths(&lib), now);
        assert_eq!(lib.repoint_file("/a/x.mp3", "/b/y.mp3").expect("again"), 0);
        // Another track has that path: nothing changes.
        assert!(lib.repoint_file("/b/y.mp3", "/b/taken.mp3").is_err());
        assert_eq!(paths(&lib), now);
    }

    #[test]
    fn a_folder_repoint_moves_only_what_is_inside_it() {
        let (mut lib, id) = library();
        lib.conn
            .execute(
                "INSERT INTO tracks (path, title) VALUES ('/staging-other/b.mp3', 'B')",
                [],
            )
            .expect("track");
        let other = lib.conn.last_insert_rowid();
        assert_eq!(
            lib.repoint_folder("/staging/", "/r/Bob").expect("folder"),
            1
        );
        assert_eq!(path_of(&lib, id), "/r/Bob/u1/a.mp3");
        assert_eq!(path_of(&lib, other), "/staging-other/b.mp3");
        assert_eq!(
            lib.tracks_under_folder("/r/Bob").expect("under"),
            [(id, "/r/Bob/u1/a.mp3".to_owned())]
        );
        assert_eq!(lib.repoint_folder("", "/x").expect("nothing"), 0);
    }

    #[test]
    fn sender_roots_inside_a_renamed_folder_follow_it() {
        let (mut lib, _) = library();
        for root in ["/m/Old", "/m/Old/House", "/m/Older"] {
            lib.set_received_sender(&Sender {
                sender: "abc".to_owned(),
                root: root.to_owned(),
                folder: "Salim".to_owned(),
                name: "Salim".to_owned(),
            })
            .expect("sender");
        }
        assert_eq!(
            lib.repoint_sender_roots("/m/Old/", "/m/New")
                .expect("roots"),
            2
        );
        let roots: Vec<String> = lib
            .received_senders()
            .expect("all")
            .into_iter()
            .map(|s| s.root)
            .collect();
        assert_eq!(roots, ["/m/New", "/m/New/House", "/m/Older"]);
        assert_eq!(lib.repoint_sender_roots("", "/x").expect("nothing"), 0);
    }

    #[test]
    fn received_files_and_senders_are_kept_and_go_with_their_row() {
        let (mut lib, id) = library();
        let file = ReceivedFile {
            track_id: id,
            origin: Origin::Share,
            sender: "abc".to_owned(),
            place: "Techno/a.mp3".to_owned(),
        };
        lib.mark_received_file(&file).expect("mark");
        assert_eq!(lib.received_file(id).expect("q"), Some(file));
        assert_eq!(lib.received_files_of("abc").expect("of").len(), 1);
        let salim = Sender {
            sender: "abc".to_owned(),
            root: "/m/Techno".to_owned(),
            folder: "Salim".to_owned(),
            name: "Salim".to_owned(),
        };
        lib.set_received_sender(&salim).expect("sender");
        let elsewhere = Sender {
            root: "/m/House".to_owned(),
            folder: "Salim (ABC)".to_owned(),
            ..salim.clone()
        };
        lib.set_received_sender(&elsewhere).expect("sender");
        assert_eq!(
            lib.received_sender("abc", "/m/Techno").expect("q"),
            Some(salim)
        );
        assert_eq!(
            lib.received_sender("abc", "/m/House").expect("q"),
            Some(elsewhere)
        );
        assert_eq!(lib.received_sender("abc", "/m/x").expect("q"), None);
        assert_eq!(lib.received_senders().expect("all").len(), 2);
        lib.delete_tracks(&[id]).expect("delete");
        assert_eq!(lib.received_file(id).expect("q"), None, "gone with its row");
        for origin in Origin::ALL {
            assert_eq!(Origin::parse(origin.as_str()), Some(origin));
        }
        assert_eq!(Origin::parse("later"), None);
    }
}

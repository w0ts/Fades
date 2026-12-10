//! Free text notes on playlists and comments on playlist entries.
//!
//! A note belongs to a regular playlist (`nodes.notes`). A comment belongs to
//! one entry of one playlist (`playlist_entries.comment`), not to the track:
//! the same track in two playlists, or twice in one, has independent
//! comments. Entries are addressed by their index among the entries that have
//! a track, the same index `remove_entries` and `move_playlist_entries` use.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Library, NodeKind, Result};

/// Most characters a playlist note keeps.
pub const NOTE_MAX_CHARS: usize = 20_000;
/// Most characters an entry comment keeps.
pub const COMMENT_MAX_CHARS: usize = 500;

/// Gives a library made before notes and comments their two columns.
pub(crate) fn migrate(conn: &Connection) -> Result<()> {
    for (table, column) in [("nodes", "notes"), ("playlist_entries", "comment")] {
        let present: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
            [column],
            |r| r.get(0),
        )?;
        if present == 0 {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} TEXT"))?;
        }
    }
    Ok(())
}

/// A note as it is stored: line breaks kept, other control characters
/// dropped, trimmed, cut at [`NOTE_MAX_CHARS`].
#[must_use]
pub fn clean_note(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .take(NOTE_MAX_CHARS)
        .collect();
    kept.trim().to_owned()
}

/// A comment as it is stored: one line (breaks and tabs become spaces), other
/// control characters dropped, trimmed, cut at [`COMMENT_MAX_CHARS`].
#[must_use]
pub fn clean_comment(text: &str) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .take(COMMENT_MAX_CHARS)
        .collect();
    kept.trim().to_owned()
}

/// The first `lines` non-empty lines of a note, for a tooltip.
#[must_use]
pub fn note_preview(note: &str, lines: usize) -> String {
    note.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(lines)
        .collect::<Vec<_>>()
        .join("\n")
}

fn none_if_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

impl Library {
    fn require_playlist(&self, node: i64) -> Result<()> {
        let kind: String =
            self.conn
                .query_row("SELECT kind FROM nodes WHERE id = ?1", [node], |r| r.get(0))?;
        if NodeKind::parse(&kind) == NodeKind::Playlist {
            Ok(())
        } else {
            Err(Error::Invalid(
                "Only a playlist can have notes and comments.".into(),
            ))
        }
    }

    /// Stores the note of a playlist; an empty note removes it.
    ///
    /// # Errors
    /// The node is not a playlist, or the database fails.
    pub fn set_playlist_note(&mut self, node: i64, text: &str) -> Result<()> {
        self.require_playlist(node)?;
        self.conn.execute(
            "UPDATE nodes SET notes = ?2 WHERE id = ?1",
            params![node, none_if_empty(clean_note(text))],
        )?;
        Ok(())
    }

    /// The note of a node, empty when it has none.
    ///
    /// # Errors
    /// The database fails.
    pub fn playlist_note(&self, node: i64) -> Result<String> {
        let note: Option<Option<String>> = self
            .conn
            .query_row("SELECT notes FROM nodes WHERE id = ?1", [node], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(note.flatten().unwrap_or_default())
    }

    /// Every note in the library, by node id.
    ///
    /// # Errors
    /// The database fails.
    pub fn playlist_notes(&self) -> Result<HashMap<i64, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, notes FROM nodes WHERE notes IS NOT NULL AND notes <> ''")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores the comment of the `index`-th entry of a playlist; an empty
    /// comment removes it. An index past the end does nothing.
    ///
    /// # Errors
    /// The node is not a playlist, or the database fails.
    pub fn set_entry_comment(&mut self, node: i64, index: usize, text: &str) -> Result<()> {
        self.require_playlist(node)?;
        self.conn.execute(
            "UPDATE playlist_entries SET comment = ?3 WHERE rowid = (SELECT rowid FROM \
             playlist_entries WHERE node_id = ?1 AND track_id IS NOT NULL ORDER BY position \
             LIMIT 1 OFFSET ?2)",
            params![node, index as i64, none_if_empty(clean_comment(text))],
        )?;
        Ok(())
    }

    /// The comments of a playlist, one per entry in list order (empty when
    /// an entry has none).
    ///
    /// # Errors
    /// The database fails.
    pub fn entry_comments(&self, node: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT comment FROM playlist_entries WHERE node_id = ?1 AND track_id IS NOT NULL \
             ORDER BY position",
        )?;
        let rows = stmt.query_map([node], |r| r.get::<_, Option<String>>(0))?;
        Ok(rows
            .map(|c| c.map(Option::unwrap_or_default))
            .collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn library_with_playlist(n: usize) -> (Library, i64, Vec<i64>) {
        let mut lib = Library::open_in_memory().unwrap();
        let tracks: Vec<i64> = (0..n)
            .map(|i| lib.add_file(Path::new(&format!("/m/{i}.mp3"))).unwrap())
            .collect();
        let list = lib
            .create_node(None, NodeKind::Playlist, "Set", None)
            .unwrap();
        lib.add_to_playlist(list, &tracks).unwrap();
        (lib, list, tracks)
    }

    #[test]
    fn notes_are_cleaned_and_limited() {
        assert_eq!(clean_note("  a\u{7}b\r\nc\td  "), "ab\ncd");
        assert_eq!(
            clean_note(&"x".repeat(NOTE_MAX_CHARS + 5)).len(),
            NOTE_MAX_CHARS
        );
        assert_eq!(clean_note("  \n "), "");
    }

    #[test]
    fn comments_are_one_clean_line() {
        assert_eq!(clean_comment(" drop\nhere\u{0}\tnow "), "drop here now");
        let long = "é".repeat(COMMENT_MAX_CHARS + 9);
        assert_eq!(clean_comment(&long).chars().count(), COMMENT_MAX_CHARS);
    }

    #[test]
    fn preview_takes_the_first_lines() {
        assert_eq!(note_preview("\none\n\n two \nthree", 2), "one\ntwo");
        assert_eq!(note_preview("", 3), "");
    }

    #[test]
    fn note_round_trip_and_only_playlists() {
        let (mut lib, list, _) = library_with_playlist(1);
        assert_eq!(lib.playlist_note(list).unwrap(), "");
        lib.set_playlist_note(list, "  Warm up\nthen peak ")
            .unwrap();
        assert_eq!(lib.playlist_note(list).unwrap(), "Warm up\nthen peak");
        assert_eq!(lib.playlist_notes().unwrap().len(), 1);
        lib.set_playlist_note(list, "").unwrap();
        assert!(lib.playlist_notes().unwrap().is_empty());
        let folder = lib
            .create_node(None, NodeKind::Folder, "Folder", None)
            .unwrap();
        assert!(lib.set_playlist_note(folder, "x").is_err());
        let smart = lib
            .create_node(None, NodeKind::Smartlist, "All", Some("$TITLE % \"\""))
            .unwrap();
        assert!(lib.set_playlist_note(smart, "x").is_err());
        assert!(lib.set_entry_comment(smart, 0, "x").is_err());
    }

    #[test]
    fn comments_belong_to_the_playlist_entry() {
        let (mut lib, list, tracks) = library_with_playlist(3);
        let other = lib
            .create_node(None, NodeKind::Playlist, "Other", None)
            .unwrap();
        lib.add_to_playlist(other, &tracks[..1]).unwrap();
        lib.set_entry_comment(list, 0, "opener").unwrap();
        lib.set_entry_comment(other, 0, "closer").unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["opener", "", ""]);
        assert_eq!(lib.entry_comments(other).unwrap(), ["closer"]);
        lib.set_entry_comment(list, 9, "nowhere").unwrap();
        lib.set_entry_comment(list, 0, "").unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["", "", ""]);
    }

    #[test]
    fn comments_follow_reorder_and_removal() {
        let (mut lib, list, tracks) = library_with_playlist(4);
        for (i, text) in ["a", "b", "c", "d"].iter().enumerate() {
            lib.set_entry_comment(list, i, text).unwrap();
        }
        lib.move_playlist_entries(list, &[0], 3).unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["b", "c", "a", "d"]);
        lib.consolidate_playlist(list, &[3, 2]).unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["d", "a", "b", "c"]);
        let first = lib.node_tracks(list).unwrap()[0];
        assert!(tracks.contains(&first));
        lib.remove_entries(list, &[1]).unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["d", "b", "c"]);
        lib.remove_from_playlist(list, 0).unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["b", "c"]);
    }

    #[test]
    fn duplicated_track_keeps_one_comment_per_entry() {
        let (mut lib, list, tracks) = library_with_playlist(1);
        lib.add_to_playlist(list, &tracks).unwrap();
        lib.set_entry_comment(list, 1, "second").unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["", "second"]);
        assert_eq!(lib.remove_duplicate_entries(list).unwrap(), 1);
        // The kept entry was empty: it takes the removed one's comment.
        assert_eq!(lib.entry_comments(list).unwrap(), ["second"]);

        lib.add_to_playlist(list, &tracks).unwrap();
        lib.set_entry_comment(list, 0, "first").unwrap();
        lib.set_entry_comment(list, 1, "second").unwrap();
        assert_eq!(lib.remove_duplicate_entries(list).unwrap(), 1);
        assert_eq!(lib.entry_comments(list).unwrap(), ["first"]);
    }

    #[test]
    fn duplicate_list_copies_note_and_comments() {
        let (mut lib, list, _) = library_with_playlist(2);
        lib.set_playlist_note(list, "plan").unwrap();
        lib.set_entry_comment(list, 1, "swap").unwrap();
        let copy = lib.duplicate_list(list).unwrap();
        assert_eq!(lib.playlist_note(copy).unwrap(), "plan");
        assert_eq!(lib.entry_comments(copy).unwrap(), ["", "swap"]);
        lib.set_entry_comment(copy, 1, "changed").unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["", "swap"]);
    }

    #[test]
    fn our_file_carries_the_note_and_comments() {
        let (mut lib, list, _) = library_with_playlist(3);
        lib.set_playlist_note(list, "Plan\nB side").unwrap();
        lib.set_entry_comment(list, 2, "last").unwrap();
        let dir = std::env::temp_dir().join(format!("fades-notes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let own = dir.join("Set.fades");
        std::fs::write(&own, lib.export_playlist(list, "Set").unwrap()).unwrap();
        let mut other = Library::open_in_memory().unwrap();
        other.import_file(&own, None).unwrap();
        let node = other.nodes().unwrap()[0].id;
        assert_eq!(other.playlist_note(node).unwrap(), "Plan\nB side");
        assert_eq!(other.entry_comments(node).unwrap(), ["", "", "last"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deleting_the_playlist_drops_its_comments() {
        let (mut lib, list, _) = library_with_playlist(1);
        lib.set_entry_comment(list, 0, "x").unwrap();
        lib.delete_node(list).unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn migration_adds_the_columns_to_an_old_database() {
        let (lib, _, _) = library_with_playlist(1);
        for stmt in [
            "ALTER TABLE nodes DROP COLUMN notes",
            "ALTER TABLE playlist_entries DROP COLUMN comment",
        ] {
            lib.conn.execute_batch(stmt).unwrap();
        }
        migrate(&lib.conn).unwrap();
        migrate(&lib.conn).unwrap();
        let mut lib = lib;
        let list = lib.nodes().unwrap()[0].id;
        lib.set_playlist_note(list, "back").unwrap();
        lib.set_entry_comment(list, 0, "again").unwrap();
        assert_eq!(lib.entry_comments(list).unwrap(), ["again"]);
    }
}

use std::collections::HashMap;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Error, ImportReport, Library, NodeKind, Result};

/// The extension of the library, playlist and history files the app writes.
pub const EXTENSION: &str = "fades";
/// The extension they had under the app's earlier name: still read.
pub const EARLIER_EXTENSION: &str = "backspn";
/// Every extension of these files, the current one first.
pub const EXTENSIONS: [&str; 2] = [EXTENSION, EARLIER_EXTENSION];
const FORMAT: &str = "fades.library";
/// The format name in the files written under the app's earlier name.
const EARLIER_FORMAT: &str = "backspn.library";

/// Whether `path` is a library, playlist or history file of the app, by its
/// extension.
pub fn is_library_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}
const VERSION: u32 = 1;

const SKIPPED_TRACK_COLUMNS: [&str; 3] = ["id", "nml_raw", "dirty"];
const SKIPPED_CUE_COLUMNS: [&str; 1] = ["track_id"];

#[derive(Debug, Default, Serialize, Deserialize)]
struct LibraryFile {
    format: String,
    version: u32,
    #[serde(default)]
    tracks: Vec<TrackFile>,
    #[serde(default)]
    nodes: Vec<NodeFile>,
    #[serde(default)]
    history: Vec<SessionFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackFile {
    fields: Map<String, Value>,
    #[serde(default)]
    cues: Vec<Map<String, Value>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct NodeFile {
    parent: Option<usize>,
    kind: String,
    name: String,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    entries: Vec<usize>,
    /// The playlist's note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    /// The comment of each entry, in the order of `entries` (empty when no
    /// entry has one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    comments: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionFile {
    name: String,
    entries: Vec<PlayFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PlayFile {
    /// The track, among the file's (none for a guest's track).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    track: Option<usize>,
    /// A guest's track: what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guest: Option<crate::GuestPlay>,
    deck: usize,
    start_date: u32,
    start_time: u32,
    duration: f64,
    played_public: bool,
}

fn columns(conn: &Connection, table: &str) -> Result<Vec<(String, bool)>> {
    let mut stmt = conn.prepare("SELECT name, type FROM pragma_table_info(?1)")?;
    let rows = stmt.query_map([table], |r| {
        let kind: String = r.get(1)?;
        Ok((r.get::<_, String>(0)?, kind.eq_ignore_ascii_case("BLOB")))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn to_json(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => i.into(),
        ValueRef::Real(f) => f.into(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned().into(),
        ValueRef::Blob(b) => BASE64.encode(b).into(),
    }
}

fn to_sql(value: &Value, blob: bool) -> Result<rusqlite::types::Value> {
    use rusqlite::types::Value as Sql;
    Ok(match value {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0)), Sql::Integer),
        Value::String(s) if blob => Sql::Blob(
            BASE64
                .decode(s)
                .map_err(|e| Error::Invalid(format!("bad blob: {e}")))?,
        ),
        Value::String(s) => Sql::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => {
            return Err(Error::Invalid("unexpected value in a column".into()));
        }
    })
}

fn rows(
    conn: &Connection,
    sql: &str,
    id: i64,
    skipped: &[&str],
) -> Result<Vec<Map<String, Value>>> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().iter().map(|&n| n.to_owned()).collect();
    let mut rows = stmt.query([id])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut map = Map::new();
        for (i, name) in names.iter().enumerate() {
            if skipped.contains(&name.as_str()) {
                continue;
            }
            let value = to_json(row.get_ref(i)?);
            if !value.is_null() {
                map.insert(name.clone(), value);
            }
        }
        out.push(map);
    }
    Ok(out)
}

fn insert(
    conn: &Connection,
    table: &str,
    known: &[(String, bool)],
    skipped: &[&str],
    fields: &Map<String, Value>,
    extra: &[(&str, rusqlite::types::Value)],
) -> Result<()> {
    let mut names: Vec<&str> = Vec::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    for (name, blob) in known {
        if skipped.contains(&name.as_str()) {
            continue;
        }
        if let Some(value) = fields.get(name) {
            names.push(name);
            values.push(to_sql(value, *blob)?);
        }
    }
    for (name, value) in extra {
        names.push(name);
        values.push(value.clone());
    }
    let marks = vec!["?"; names.len()].join(", ");
    conn.execute(
        &format!(
            "INSERT INTO {table} ({}) VALUES ({marks})",
            names.join(", ")
        ),
        rusqlite::params_from_iter(values),
    )?;
    Ok(())
}

impl LibraryFile {
    fn new() -> Self {
        Self {
            format: FORMAT.to_owned(),
            version: VERSION,
            ..Self::default()
        }
    }

    fn to_text(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| Error::Invalid(e.to_string()))
    }
}

struct Written<'a> {
    conn: &'a Connection,
    file: LibraryFile,
    index: HashMap<i64, usize>,
}

impl<'a> Written<'a> {
    fn new(conn: &'a Connection) -> Self {
        Self {
            conn,
            file: LibraryFile::new(),
            index: HashMap::new(),
        }
    }

    fn track(&mut self, id: i64) -> Result<Option<usize>> {
        if let Some(&i) = self.index.get(&id) {
            return Ok(Some(i));
        }
        let Some(fields) = rows(
            self.conn,
            "SELECT * FROM tracks WHERE id = ?1",
            id,
            &SKIPPED_TRACK_COLUMNS,
        )?
        .pop() else {
            return Ok(None);
        };
        let cues = rows(
            self.conn,
            "SELECT * FROM cues WHERE track_id = ?1 ORDER BY position",
            id,
            &SKIPPED_CUE_COLUMNS,
        )?;
        let i = self.file.tracks.len();
        self.file.tracks.push(TrackFile { fields, cues });
        self.index.insert(id, i);
        Ok(Some(i))
    }

    fn tracks(&mut self, ids: &[i64]) -> Result<Vec<usize>> {
        Ok(self.tracks_with(ids, &[])?.0)
    }

    /// The entries for `ids` and their `comments` (the same length as
    /// `ids`, or empty), keeping each comment with the entry it belongs to
    /// when a track is left out. No comments at all gives an empty list.
    fn tracks_with(
        &mut self,
        ids: &[i64],
        comments: &[String],
    ) -> Result<(Vec<usize>, Vec<String>)> {
        let mut entries = Vec::new();
        let mut kept = Vec::new();
        for (i, &id) in ids.iter().enumerate() {
            if let Some(entry) = self.track(id)? {
                entries.push(entry);
                kept.push(comments.get(i).cloned().unwrap_or_default());
            }
        }
        if kept.iter().all(String::is_empty) {
            kept.clear();
        }
        Ok((entries, kept))
    }
}

impl Library {
    pub fn export_collection(&self) -> Result<String> {
        let mut w = Written::new(&self.conn);
        for t in self.tracks()? {
            w.track(t.id)?;
        }
        let mut index: HashMap<i64, usize> = HashMap::new();
        for node in self.nodes()? {
            let (entries, comments) = if node.kind == NodeKind::Playlist {
                w.tracks_with(&self.node_tracks(node.id)?, &self.entry_comments(node.id)?)?
            } else {
                (Vec::new(), Vec::new())
            };
            let note = Some(self.playlist_note(node.id)?).filter(|n| !n.is_empty());
            index.insert(node.id, w.file.nodes.len());
            w.file.nodes.push(NodeFile {
                parent: node.parent.and_then(|p| index.get(&p).copied()),
                kind: node.kind.as_str().to_owned(),
                name: node.name,
                query: node.query,
                entries,
                note,
                comments,
            });
        }
        w.file.to_text()
    }

    pub fn export_list(&self, node: Option<i64>, title: &str) -> Result<String> {
        let (_, tracks) = self.list(node)?;
        self.export_tracks(&tracks, title)
    }

    /// The regular playlist `node` as one playlist named `title`, with its
    /// note and the comment of each entry.
    pub fn export_playlist(&self, node: i64, title: &str) -> Result<String> {
        let mut w = Written::new(&self.conn);
        let (entries, comments) =
            w.tracks_with(&self.node_tracks(node)?, &self.entry_comments(node)?)?;
        w.file.nodes.push(NodeFile {
            parent: None,
            kind: NodeKind::Playlist.as_str().to_owned(),
            name: title.to_owned(),
            query: None,
            entries,
            note: Some(self.playlist_note(node)?).filter(|n| !n.is_empty()),
            comments,
        });
        w.file.to_text()
    }

    /// `tracks` as one playlist named `title`, in the library file format.
    pub fn export_tracks(&self, tracks: &[i64], title: &str) -> Result<String> {
        let mut w = Written::new(&self.conn);
        let entries = w.tracks(tracks)?;
        w.file.nodes.push(NodeFile {
            parent: None,
            kind: NodeKind::Playlist.as_str().to_owned(),
            name: title.to_owned(),
            query: None,
            entries,
            note: None,
            comments: Vec::new(),
        });
        w.file.to_text()
    }

    pub fn export_history(&self, session: i64) -> Result<String> {
        let name = self.history_session_name(session)?.unwrap_or_default();
        let mut w = Written::new(&self.conn);
        let mut entries = Vec::new();
        for e in self.history_entries(session)? {
            let track = match e.track_id {
                Some(id) => Some(w.track(id)?),
                None => None,
            };
            let (track, guest) = match (track, e.guest) {
                (Some(Some(track)), _) => (Some(track), None),
                (None, Some(guest)) => (None, Some(guest)),
                _ => continue,
            };
            entries.push(PlayFile {
                track,
                guest,
                deck: e.deck,
                start_date: e.start_date,
                start_time: e.start_time,
                duration: e.duration,
                played_public: e.played_public,
            });
        }
        w.file.history.push(SessionFile { name, entries });
        w.file.to_text()
    }

    pub fn import_file(&mut self, file: &Path, parent: Option<i64>) -> Result<ImportReport> {
        let data = read(file)?;
        let mut report = ImportReport::default();
        let tracks = self.import_tracks(&data.tracks, &mut report)?;
        let mut nodes: Vec<i64> = Vec::new();
        for n in &data.nodes {
            let under = match n.parent {
                Some(p) => Some(
                    *nodes
                        .get(p)
                        .ok_or_else(|| Error::Invalid("a node's parent comes after it".into()))?,
                ),
                None => parent,
            };
            let name = if n.parent.is_none() {
                self.unique_node_name(under, &n.name)?
            } else {
                n.name.clone()
            };
            let kind = NodeKind::parse(&n.kind);
            let id = self.create_node(under, kind, &name, n.query.as_deref())?;
            match kind {
                NodeKind::Folder => report.folders += 1,
                NodeKind::Playlist => report.playlists += 1,
                NodeKind::Smartlist => report.smartlists += 1,
            }
            let (entries, comments): (Vec<i64>, Vec<&str>) = n
                .entries
                .iter()
                .enumerate()
                .filter_map(|(at, &i)| {
                    let comment = n.comments.get(at).map_or("", String::as_str);
                    tracks.get(i).map(|&t| (t, comment))
                })
                .unzip();
            self.add_to_playlist(id, &entries)?;
            if kind == NodeKind::Playlist {
                if let Some(note) = &n.note {
                    self.set_playlist_note(id, note)?;
                }
                for (at, comment) in comments.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                    self.set_entry_comment(id, at, comment)?;
                }
            }
            nodes.push(id);
        }
        for s in &data.history {
            self.import_session(s, &tracks)?;
        }
        // A file of an earlier version holds section cues as plain cues.
        crate::automatic_cues::type_section_cues(&self.conn, true)?;
        Ok(report)
    }

    pub fn import_history_file(&mut self, file: &Path) -> Result<usize> {
        let data = read(file)?;
        if data.history.is_empty() {
            return Err(Error::Invalid(format!(
                "{}: no history in it",
                file.display()
            )));
        }
        let tracks = self.import_tracks(&data.tracks, &mut ImportReport::default())?;
        let mut played = 0;
        for s in &data.history {
            played += self.import_session(s, &tracks)?;
        }
        Ok(played)
    }

    fn import_tracks(
        &mut self,
        files: &[TrackFile],
        report: &mut ImportReport,
    ) -> Result<Vec<i64>> {
        let track_columns = columns(&self.conn, "tracks")?;
        let cue_columns = columns(&self.conn, "cues")?;
        let tx = self.conn.transaction()?;
        let mut ids = Vec::with_capacity(files.len());
        for t in files {
            let path = t
                .fields
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Invalid("a track without a path".into()))?;
            let existing: Option<i64> = tx
                .query_row("SELECT id FROM tracks WHERE path = ?1", [path], |r| {
                    r.get(0)
                })
                .ok();
            if let Some(id) = existing {
                ids.push(id);
                continue;
            }
            insert(
                &tx,
                "tracks",
                &track_columns,
                &SKIPPED_TRACK_COLUMNS,
                &t.fields,
                &[],
            )?;
            let id = tx.last_insert_rowid();
            for cue in &t.cues {
                insert(
                    &tx,
                    "cues",
                    &cue_columns,
                    &SKIPPED_CUE_COLUMNS,
                    cue,
                    &[("track_id", id.into())],
                )?;
            }
            report.tracks += 1;
            report.cues += t.cues.len();
            ids.push(id);
        }
        tx.commit()?;
        Ok(ids)
    }

    fn import_session(&mut self, s: &SessionFile, tracks: &[i64]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        tx.execute("INSERT INTO history_sessions (name) VALUES (?1)", [&s.name])?;
        let session = tx.last_insert_rowid();
        let mut played = 0;
        for (position, e) in s.entries.iter().enumerate() {
            let track = e.track.and_then(|t| tracks.get(t).copied());
            let Some(track) = track else {
                if let Some(guest) = &e.guest {
                    played += 1;
                    let at = (e.deck, e.start_date, e.start_time);
                    crate::history::insert_guest_entry(&tx, session, position as i64, guest, at)?;
                    tx.execute(
                        "UPDATE history_entries SET duration = ?3, played_public = ?4 \
                         WHERE session_id = ?1 AND position = ?2",
                        params![session, position as i64, e.duration, e.played_public],
                    )?;
                }
                continue;
            };
            played += 1;
            tx.execute(
                "INSERT INTO history_entries (session_id, position, track_id, deck, start_date, \
                 start_time, duration, played_public) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    session,
                    position as i64,
                    track,
                    e.deck as i64,
                    e.start_date,
                    e.start_time,
                    e.duration,
                    e.played_public,
                ],
            )?;
        }
        tx.commit()?;
        Ok(played)
    }
}

fn read(file: &Path) -> Result<LibraryFile> {
    let text = std::fs::read_to_string(file).map_err(|source| Error::Io {
        path: file.to_owned(),
        source,
    })?;
    let data: LibraryFile =
        serde_json::from_str(&text).map_err(|e| Error::Invalid(e.to_string()))?;
    if data.format != FORMAT && data.format != EARLIER_FORMAT {
        return Err(Error::Invalid(format!(
            "{}: not a library file",
            file.display()
        )));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CuePoint;
    use crate::clock::LocalTime;

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("fades-libfile-{}-{name}", std::process::id()))
    }

    fn cue(start_s: f64) -> CuePoint {
        CuePoint {
            kind: CuePoint::CUE,
            name: "Drop".to_owned(),
            start_s,
            len_s: 0.0,
            hotcue: Some(2),
            display_order: 0,
            repeats: -1,
            color: None,
        }
    }

    #[test]
    fn a_collection_goes_out_and_into_another_library() {
        let mut lib = Library::open_in_memory().unwrap();
        let a = lib.add_file(Path::new("/m/Ann - A.mp3")).unwrap();
        let b = lib.add_file(Path::new("/m/Bob - B.mp3")).unwrap();
        lib.set_rating(a, 4).unwrap();
        lib.save_overview(a, &[1, 2, 3]).unwrap();
        lib.save_cues(a, &[cue(12.5)]).unwrap();
        let folder = lib
            .create_node(None, NodeKind::Folder, "Gigs", None)
            .unwrap();
        let list = lib
            .create_node(Some(folder), NodeKind::Playlist, "Friday", None)
            .unwrap();
        lib.add_to_playlist(list, &[b, a, b]).unwrap();
        lib.create_node(None, NodeKind::Smartlist, "Good", Some("$RATING >= 4"))
            .unwrap();

        let text = lib.export_collection().unwrap();
        assert!(text.contains("\"format\": \"fades.library\""));
        assert!(!text.contains("NML"), "nothing of a foreign format");
        let file = temp("collection.fades");
        std::fs::write(&file, text).unwrap();

        let mut other = Library::open_in_memory().unwrap();
        let report = other.import_file(&file, None).unwrap();
        assert_eq!(
            (
                report.tracks,
                report.cues,
                report.folders,
                report.playlists,
                report.smartlists
            ),
            (2, 1, 1, 1, 1)
        );
        let a2 = other.track_by_path("/m/Ann - A.mp3").unwrap().unwrap();
        assert_eq!(a2.rating, 4);
        assert_eq!(other.cues(a2.id).unwrap(), [cue(12.5)]);
        let nodes = other.nodes().unwrap();
        let friday = nodes.iter().find(|n| n.name == "Friday").unwrap();
        let gigs = nodes.iter().find(|n| n.name == "Gigs").unwrap();
        assert_eq!(friday.parent, Some(gigs.id));
        let names: Vec<String> = other
            .node_tracks(friday.id)
            .unwrap()
            .iter()
            .map(|&t| other.track(t).unwrap().unwrap().path)
            .collect();
        assert_eq!(
            names,
            ["/m/Bob - B.mp3", "/m/Ann - A.mp3", "/m/Bob - B.mp3"]
        );
        let good = nodes.iter().find(|n| n.name == "Good").unwrap();
        assert_eq!(good.query.as_deref(), Some("$RATING >= 4"));

        let again = other.import_file(&file, None).unwrap();
        assert_eq!(again.tracks, 0);
        assert!(other.nodes().unwrap().iter().any(|n| n.name == "Gigs (2)"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn drop_and_break_cues_keep_their_type_through_the_library_and_its_file() {
        let typed = |kind, start_s, hotcue| CuePoint {
            kind,
            name: String::new(),
            hotcue,
            ..cue(start_s)
        };
        let cues = [
            typed(CuePoint::DROP, 30.0, Some(0)),
            typed(CuePoint::BREAK, 60.0, None),
            typed(CuePoint::FADE_IN, 1.0, None),
        ];
        let mut lib = Library::open_in_memory().unwrap();
        let a = lib.add_file(Path::new("/m/Ann - A.mp3")).unwrap();
        lib.save_cues(a, &cues).unwrap();
        assert_eq!(lib.cues(a).unwrap(), cues, "the library table");
        let file = temp("typed.fades");
        std::fs::write(&file, lib.export_collection().unwrap()).unwrap();
        let mut other = Library::open_in_memory().unwrap();
        other.import_file(&file, None).unwrap();
        let a2 = other.track_by_path("/m/Ann - A.mp3").unwrap().unwrap();
        assert_eq!(other.cues(a2.id).unwrap(), cues, "the library file");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_history_session_goes_out_and_back() {
        let mut lib = Library::open_in_memory().unwrap();
        let a = lib.add_file(Path::new("/m/Ann - A.mp3")).unwrap();
        let now = LocalTime {
            year: 2026,
            month: 10,
            day: 23,
            seconds: 3600,
        };
        let session = lib.start_history_session(now).unwrap();
        lib.add_history_entry(session, a, 1, now).unwrap();
        let guest = crate::GuestPlay {
            artist: "Guest".into(),
            title: "Theirs".into(),
            bpm: Some(125.0),
            key: "5A".into(),
            source: "KEY".into(),
        };
        let played = lib
            .add_guest_history_entry(session, &guest, 0, now)
            .unwrap();
        lib.set_history_duration(session, played, 12.5).unwrap();
        let file = temp("history.fades");
        let text = lib.export_history(session).unwrap();
        assert!(text.contains("\"guest\""));
        std::fs::write(&file, text).unwrap();

        let mut other = Library::open_in_memory().unwrap();
        assert_eq!(other.import_history_file(&file).unwrap(), 2);
        let sessions = other.history_sessions().unwrap();
        assert_eq!(sessions.len(), 1);
        let entries = other.history_entries(sessions[0].id).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].deck, entries[0].start_time), (1, 3600));
        assert_eq!(
            (entries[1].track_id, entries[1].guest.as_ref()),
            (None, Some(&guest))
        );
        assert!((entries[1].duration - 12.5).abs() < 1e-9);
        assert_eq!(
            other.tracks().unwrap().len(),
            1,
            "the guest's track stays out"
        );
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_history_file_from_before_guests_still_reads() {
        let file = temp("old-history.fades");
        let text = r#"{"format": "fades.library", "version": 1, "tracks": [], "history": [
            {"name": "old", "entries": [{"track": 3, "deck": 0, "start_date": 1,
             "start_time": 2, "duration": 0.0, "played_public": true}]}]}"#;
        std::fs::write(&file, text).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(
            lib.import_history_file(&file).unwrap(),
            0,
            "its track is not in it"
        );
        assert_eq!(lib.history_sessions().unwrap().len(), 1);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn other_files_are_refused() {
        let file = temp("other.backspn");
        std::fs::write(&file, r#"{"format": "something", "version": 1}"#).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        assert!(lib.import_file(&file, None).is_err());
        std::fs::write(&file, r#"{"format": "backspn.library", "version": 1}"#).unwrap();
        assert!(lib.import_history_file(&file).is_err(), "no history in it");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn files_written_under_the_earlier_name_are_read() {
        let file = temp("earlier.backspn");
        let earlier = r#"{"format": "backspn.library", "version": 1,
            "tracks": [{"fields": {"path": "/m/Ann - A.mp3", "rating": 3}}]}"#;
        std::fs::write(&file, earlier).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.import_file(&file, None).unwrap().tracks, 1);
        let a = lib.track_by_path("/m/Ann - A.mp3").unwrap().unwrap();
        assert_eq!(a.rating, 3);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn library_files_go_by_either_extension() {
        assert!(is_library_file(Path::new("/x/Set.fades")));
        assert!(is_library_file(Path::new("/x/Set.BACKSPN")));
        assert!(!is_library_file(Path::new("/x/Set.nml")));
        assert!(!is_library_file(Path::new("/x/fades")));
    }
}

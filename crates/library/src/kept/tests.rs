use super::*;
use crate::NodeKind;
use crate::clock::LocalTime;

/// Tables with a `track_id` that a kept track leaves out, and why.
const LEFT_OUT: [&str; 3] = [
    // A deleted track waits for nothing.
    "analysis_waiting",
    "lookup_waiting",
    // Not filled any more.
    "transients",
];

/// The tables with a `track_id`, from the library itself.
fn tables_of_a_track(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT m.name FROM sqlite_master m WHERE m.type = 'table' AND EXISTS \
             (SELECT 1 FROM pragma_table_info(m.name) c WHERE c.name = 'track_id') ORDER BY m.name",
        )
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// A row of `table` for track `id`, every column filled by its type.
fn filled(conn: &Connection, table: &str, id: i64) -> Row {
    let mut stmt = conn
        .prepare("SELECT name, type FROM pragma_table_info(?1)")
        .unwrap();
    let columns: Vec<(String, String)> = stmt
        .query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    columns
        .into_iter()
        .enumerate()
        .map(|(n, (name, kind))| {
            let value = match kind.as_str() {
                _ if name == "track_id" || name == "id" => json!(id),
                "INTEGER" => json!(n),
                "REAL" => to_json(ValueRef::Real(0.1 + 0.2 * n as f64)),
                "BLOB" => to_json(ValueRef::Blob(&[0, 255, 7])),
                _ => json!(format!("{name}, \"é\"")),
            };
            (name, value)
        })
        .collect()
}

/// A library with a track that has something in every table it can be in.
fn full() -> (Library, i64) {
    let mut lib = Library::open_in_memory().unwrap();
    let id = 41;
    let tx = lib.conn.transaction().unwrap();
    for table in std::iter::once("tracks").chain(OWN_TABLES) {
        let row = filled(&tx, table, id);
        insert(&tx, table, &row).unwrap();
    }
    tx.execute("UPDATE tracks SET path = '/m/Bob - A.mp3'", [])
        .unwrap();
    tx.commit().unwrap();
    (lib, id)
}

fn id_free(mut kept: KeptTrack) -> KeptTrack {
    kept.track.remove("id");
    let places = kept.playlists.iter_mut().chain(&mut kept.plays);
    let rows = kept.own.values_mut().flatten();
    for row in rows.chain(places.map(|p| &mut p.row)) {
        row.remove("track_id");
    }
    kept
}

fn through_text(kept: &KeptTrack) -> KeptTrack {
    serde_json::from_str(&serde_json::to_string(kept).unwrap()).unwrap()
}

#[test]
fn every_table_with_a_track_is_kept() {
    let lib = Library::open_in_memory().unwrap();
    let mut known: Vec<&str> = OWN_TABLES.into_iter().chain(LEFT_OUT).collect();
    known.extend([&PLAYLISTS, &HISTORIES, &SAMPLE_SETS].map(|h| h.entries));
    known.sort_unstable();
    assert_eq!(
        tables_of_a_track(&lib.conn),
        known,
        "a new table with a track's rows: keep it, or say why not"
    );
}

#[test]
fn a_deleted_track_comes_back_whole() {
    let (mut lib, id) = full();
    let kept = lib.keep_track(id).unwrap().unwrap();
    assert_eq!(kept.own.len(), OWN_TABLES.len(), "a row in each table");
    let row = lib.track(id).unwrap().unwrap();
    lib.delete_tracks(&[id]).unwrap();
    // Its id goes to another track meanwhile.
    let other = lib.add_file(Path::new("/m/Other.mp3")).unwrap();

    let back = lib
        .bring_back(&through_text(&kept), Path::new("/m/Bob - A.mp3"))
        .unwrap();
    assert_ne!(back, other);
    let again = lib.track(back).unwrap().unwrap();
    assert_eq!(again, crate::TrackRow { id: back, ..row });
    assert_eq!(
        id_free(lib.keep_track(back).unwrap().unwrap()),
        id_free(kept)
    );
}

#[test]
fn it_goes_back_to_its_place_in_the_lists() {
    let mut lib = Library::open_in_memory().unwrap();
    let ids: Vec<i64> = ["a", "b", "c"]
        .iter()
        .map(|n| lib.add_file(Path::new(&format!("/m/{n}.mp3"))).unwrap())
        .collect();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    let gone = lib
        .create_node(None, NodeKind::Playlist, "Gone", None)
        .unwrap();
    // Twice in the same list.
    lib.add_to_playlist(list, &[ids[0], ids[1], ids[2], ids[1]])
        .unwrap();
    lib.set_entry_comment(list, 1, "mix out early").unwrap();
    lib.add_to_playlist(gone, &[ids[1]]).unwrap();
    let kept = lib.keep_track(ids[1]).unwrap().unwrap();
    lib.delete_tracks(&[ids[1]]).unwrap();
    lib.delete_node(gone).unwrap();
    // The deleted list's id goes to another list.
    let reused = lib
        .create_node(None, NodeKind::Playlist, "New", None)
        .unwrap();
    assert_eq!(reused, gone);

    let back = lib.bring_back(&kept, Path::new("/m/b.mp3")).unwrap();
    assert_eq!(
        lib.node_tracks(list).unwrap(),
        [ids[0], back, ids[2], back],
        "where it was"
    );
    assert_eq!(lib.entry_comments(list).unwrap()[1], "mix out early");
    assert_eq!(lib.node_tracks(reused).unwrap(), Vec::<i64>::new());
}

#[test]
fn a_position_taken_meanwhile_is_shared_out() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    let b = lib.add_file(Path::new("/m/b.mp3")).unwrap();
    let c = lib.add_file(Path::new("/m/c.mp3")).unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    lib.add_to_playlist(list, &[a, b]).unwrap();
    let kept = lib.keep_track(b).unwrap().unwrap();
    lib.delete_tracks(&[b]).unwrap();
    lib.add_to_playlist(list, &[c]).unwrap();
    let back = lib.bring_back(&kept, Path::new("/m/b.mp3")).unwrap();
    assert_eq!(lib.node_tracks(list).unwrap(), [a, back, c]);
}

#[test]
fn its_plays_come_back_and_no_other_play_moves() {
    let now = LocalTime {
        year: 2026,
        month: 12,
        day: 16,
        seconds: 60,
    };
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    let b = lib.add_file(Path::new("/m/b.mp3")).unwrap();
    let session = lib.start_history_session(now).unwrap();
    lib.add_history_entry(session, a, 0, now).unwrap();
    lib.add_history_entry(session, b, 1, now).unwrap();
    let kept = lib.keep_track(b).unwrap().unwrap();
    lib.delete_tracks(&[b]).unwrap();
    // The running session goes on, on the position the deletion freed.
    let later = lib.add_history_entry(session, a, 0, now).unwrap();
    let back = lib.bring_back(&kept, Path::new("/m/b.mp3")).unwrap();
    let plays: Vec<_> = lib
        .history_entries(session)
        .unwrap()
        .iter()
        .map(|e| (e.position, e.track_id))
        .collect();
    assert_eq!(plays, [(0, Some(a)), (later, Some(a)), (2, Some(back))]);
}

#[test]
fn a_sample_cell_gets_its_track_again_unless_it_has_another() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.wav")).unwrap();
    let b = lib.add_file(Path::new("/m/b.wav")).unwrap();
    lib.conn
        .execute_batch(&format!(
            "INSERT INTO sample_sets (id, position, title) VALUES (1, 0, 'Kit');
             INSERT INTO sample_cells (set_id, slot, idx, track_id, key) VALUES (1, 0, 0, {a}, 'ka');
             INSERT INTO sample_cells (set_id, slot, idx, track_id, key) VALUES (1, 0, 1, {a}, 'ka');"
        ))
        .unwrap();
    let kept = lib.keep_track(a).unwrap().unwrap();
    lib.delete_tracks(&[a]).unwrap();
    lib.conn
        .execute("UPDATE sample_cells SET track_id = ?1 WHERE idx = 1", [b])
        .unwrap();
    let back = lib.bring_back(&kept, Path::new("/m/a.wav")).unwrap();
    let cells: Vec<Option<i64>> = {
        let mut stmt = lib
            .conn
            .prepare("SELECT track_id FROM sample_cells ORDER BY idx")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    };
    assert_eq!(cells, [Some(back), Some(b)]);
}

#[test]
fn a_row_still_there_is_joined_not_doubled() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Recordings", None)
        .unwrap();
    lib.add_to_playlist(list, &[a]).unwrap();
    let kept = lib.keep_track(a).unwrap().unwrap();
    lib.set_rating(a, 5).unwrap();
    // A recording: it left its list, the row stayed.
    lib.conn
        .execute("DELETE FROM playlist_entries", [])
        .unwrap();
    assert_eq!(lib.bring_back(&kept, Path::new("/m/a.mp3")).unwrap(), a);
    assert_eq!(lib.bring_back(&kept, Path::new("/m/a.mp3")).unwrap(), a);
    assert_eq!(lib.node_tracks(list).unwrap(), [a], "once");
    assert_eq!(
        lib.track(a).unwrap().unwrap().rating,
        5,
        "the row is newer than what was kept"
    );
}

#[test]
fn a_stand_in_gets_the_file() {
    let (mut lib, id) = full();
    let kept = lib.keep_track(id).unwrap().unwrap();
    let path = format!("{STAND_IN}{}", kept.text("uid"));
    lib.conn
        .execute("UPDATE tracks SET path = ?1", [&path])
        .unwrap();
    assert_eq!(
        lib.bring_back(&kept, Path::new("/m/Bob - A.mp3")).unwrap(),
        id
    );
    assert_eq!(lib.track(id).unwrap().unwrap().path, "/m/Bob - A.mp3");
}

#[test]
fn another_place_marks_the_row_as_changed() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    lib.conn.execute("UPDATE tracks SET dirty = 0", []).unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    lib.add_to_playlist(list, &[a]).unwrap();
    let kept = lib.keep_track(a).unwrap().unwrap();
    lib.delete_tracks(&[a]).unwrap();
    let back = lib.bring_back(&kept, Path::new("/m/a (2).mp3")).unwrap();
    assert_eq!(lib.track(back).unwrap().unwrap().path, "/m/a (2).mp3");
    let (dirty, key): (i64, String) = lib
        .conn
        .query_row(
            "SELECT t.dirty, e.key FROM tracks t JOIN playlist_entries e ON e.track_id = t.id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(dirty, 1);
    assert!(key.ends_with("a (2).mp3"), "{key}");
}

#[test]
fn a_duplicate_comes_back_without_its_places() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Set", None)
        .unwrap();
    lib.add_to_playlist(list, &[a]).unwrap();
    let kept = lib.keep_track(a).unwrap().unwrap().without_places();
    lib.delete_tracks(&[a]).unwrap();
    lib.bring_back(&kept, Path::new("/m/a.mp3")).unwrap();
    assert_eq!(lib.node_tracks(list).unwrap(), Vec::<i64>::new());
}

#[test]
fn what_cannot_be_read_is_left_out_and_the_track_comes_back() {
    let mut lib = Library::open_in_memory().unwrap();
    let text = r#"{"track": {"title": "T", "bpm": {"real": "x"}, "rating": true, "later": 3},
        "own": {"cues": [{"kind": 1}], "tracks; DROP TABLE cues": [{"a": 1}]},
        "playlists": [{"of": "", "row": {}}], "new field": 1}"#;
    let kept: KeptTrack = serde_json::from_str(text).unwrap();
    let id = lib.bring_back(&kept, Path::new("/m/t.mp3")).unwrap();
    let track = lib.track(id).unwrap().unwrap();
    assert_eq!(
        (track.title.as_str(), track.bpm, track.rating),
        ("T", None, 0)
    );
    assert_eq!(lib.cues(id).unwrap(), []);
    assert!(lib.keep_track(id + 1).unwrap().is_none());
}

#[test]
fn reals_come_back_to_the_last_bit() {
    for x in [0.1 + 0.2, 1e-300, 123_456.789, -0.0, f64::MAX] {
        let text = serde_json::to_string(&to_json(ValueRef::Real(x))).unwrap();
        let back = from_json(&serde_json::from_str(&text).unwrap());
        assert!(
            matches!(back, Some(Value::Real(y)) if y.to_bits() == x.to_bits()),
            "{x}"
        );
    }
}

#[test]
fn a_file_added_anew_becomes_the_track_it_was() {
    let (mut lib, id) = full();
    let kept = lib.keep_track(id).unwrap().unwrap();
    lib.delete_tracks(&[id]).unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Now", None)
        .unwrap();
    let before = lib.add_file(Path::new("/m/Before.mp3")).unwrap();
    let new = lib.add_file(Path::new("/elsewhere/x.mp3")).unwrap();
    lib.add_to_playlist(list, &[before, new]).unwrap();

    let kept = through_text(&kept);
    assert!(lib.give_back(new, &kept, "other").unwrap());
    let again = lib.keep_track(new).unwrap().unwrap();
    assert_eq!(again.path(), "/elsewhere/x.mp3", "its file is where it is");
    assert_eq!(id_free(again.clone()).own, id_free(kept.clone()).own);
    for (column, value) in &id_free(kept.clone()).track {
        if !["path", "dirty"].contains(&column.as_str()) {
            assert_eq!(again.track.get(column), Some(value), "{column}");
        }
    }
    assert_eq!(lib.node_tracks(list).unwrap(), [before, new]);
    assert!(
        !lib.give_back(new, &kept, "other").unwrap(),
        "it has cues of its own now"
    );
    assert!(!lib.give_back(new + 9, &kept, "other").unwrap());
}

#[test]
fn a_list_it_was_added_to_again_holds_it_once() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    let b = lib.add_file(Path::new("/m/b.mp3")).unwrap();
    let lists = ["One", "Two"].map(|name| {
        lib.create_node(None, NodeKind::Playlist, name, None)
            .unwrap()
    });
    for list in lists {
        lib.add_to_playlist(list, &[a, b]).unwrap();
    }
    let kept = lib.keep_track(a).unwrap().unwrap();
    lib.delete_tracks(&[a]).unwrap();
    let new = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    lib.add_to_playlist(lists[0], &[new]).unwrap();
    assert!(lib.give_back(new, &kept, "x").unwrap());
    assert_eq!(lib.node_tracks(lists[0]).unwrap(), [b, new]);
    assert_eq!(lib.node_tracks(lists[1]).unwrap(), [new, b]);
}

/// What another track of the same audio says is newer, and on paired
/// devices both would go by one identity.
#[test]
fn a_found_file_is_not_the_kept_track_while_another_has_its_audio() {
    let mut lib = Library::open_in_memory().unwrap();
    let a = lib.add_file(Path::new("/m/a.mp3")).unwrap();
    lib.set_track_uid(a, "aa01").unwrap();
    let kept = lib.keep_track(a).unwrap().unwrap();
    let copy = Path::new("/m/copy.mp3");
    for (uid, what) in [("aa01", "its own"), ("", "the kept one")] {
        assert_eq!(
            lib.bring_back_found(&kept, uid, copy).unwrap(),
            None,
            "{what}"
        );
    }
    let fresh = lib.add_file(copy).unwrap();
    assert!(!lib.give_back(fresh, &kept, "aa01").unwrap());
    lib.delete_tracks(&[a]).unwrap();
    assert_eq!(
        lib.bring_back_found(&kept, "aa01", copy).unwrap(),
        None,
        "a row is there"
    );
    lib.delete_tracks(&[fresh]).unwrap();
    // A stand-in has no file: it is the track, and gets this one.
    let stand_in = format!("{STAND_IN}aa01");
    lib.conn
        .execute(
            "INSERT INTO tracks (path, uid) VALUES (?1, 'aa01')",
            [&stand_in],
        )
        .unwrap();
    let back = lib.bring_back_found(&kept, "aa01", copy).unwrap();
    assert!(back.is_some());
    assert_eq!(lib.tracks().unwrap().len(), 1);
    assert_eq!(lib.tracks().unwrap()[0].path, "/m/copy.mp3");
}

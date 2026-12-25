use super::*;
use crate::covers::tests::png;
use crate::engine::convert::engine_track;
use crate::engine::schema;
use crate::engine::{beat_data, quick_cues};
use crate::track::DeviceTrack;

const UUID: &str = "11111111-2222-4333-8444-555555555555";

fn library() -> Connection {
    let db = Connection::open_in_memory().expect("db");
    schema::create(&db, UUID, 7).expect("schema");
    db
}

fn track(name: &str) -> EngineTrack {
    let t = DeviceTrack {
        device_path: format!("/Contents/A/{name}.mp3"),
        title: name.to_owned(),
        bpm: 124.0,
        duration_s: 30,
        cues: vec![crate::anlz::Cue {
            time_ms: 1000,
            hot_cue: 1,
            ..crate::anlz::Cue::default()
        }],
        ..DeviceTrack::default()
    };
    engine_track(&t, 44_100, 0.0, None)
}

fn key(folders: &[&str], name: &str) -> PlaylistKey {
    PlaylistKey {
        folders: folders.iter().map(|s| (*s).to_owned()).collect(),
        name: name.to_owned(),
    }
}

/// The titles of a list's tracks, following its chain.
fn list_titles(db: &Connection, list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let list_id: i64 = db
        .query_row("SELECT id FROM Playlist WHERE title = ?1", [list], |r| {
            r.get(0)
        })
        .expect("list");
    let ids: HashSet<i64> = db
        .prepare("SELECT nextEntityId FROM PlaylistEntity WHERE listId = ?1")
        .expect("prep")
        .query_map([list_id], |r| r.get(0))
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("rows");
    // The head is the one no other entity points at.
    let mut at: Option<i64> = db
        .prepare("SELECT id FROM PlaylistEntity WHERE listId = ?1")
        .expect("prep")
        .query_map([list_id], |r| r.get::<_, i64>(0))
        .expect("query")
        .map(|r| r.expect("row"))
        .find(|id| !ids.contains(id));
    while let Some(id) = at.filter(|&id| id != 0) {
        let (title, next): (String, i64) = db
            .query_row(
                "SELECT t.title, e.nextEntityId FROM PlaylistEntity e JOIN Track t \
                 ON t.id = e.trackId WHERE e.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("entity");
        out.push(title);
        at = Some(next);
    }
    out
}

fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).expect("count")
}

fn write(
    db: &mut Connection,
    tracks: &[EngineTrack],
    lists: &[(PlaylistKey, Vec<usize>)],
    replace: bool,
) -> Counts {
    write_with_art(db, tracks, &[], lists, replace)
}

fn write_with_art(
    db: &mut Connection,
    tracks: &[EngineTrack],
    art: &[Art],
    lists: &[(PlaylistKey, Vec<usize>)],
    replace: bool,
) -> Counts {
    write_library(
        db,
        UUID,
        &Write {
            tracks,
            playlists: lists,
            art,
            replace,
            now: 1_700_000_000,
        },
    )
    .expect("write")
    .0
}

#[test]
fn the_library_holds_the_tracks_lists_in_order_grids_and_cues() {
    let mut db = library();
    let tracks = vec![track("a"), track("b"), track("c")];
    let lists = vec![
        (key(&["Gigs", "2026"], "Friday"), vec![2, 0, 1]),
        (key(&[], "Top"), vec![1]),
        (key(&[], "Nothing on the key"), vec![]),
    ];
    let c = write(&mut db, &tracks, &lists, false);
    assert_eq!((c.added, c.updated, c.kept, c.playlists), (3, 0, 0, 2));
    assert_eq!(list_titles(&db, "Friday"), ["c", "a", "b"]);
    assert_eq!(list_titles(&db, "Top"), ["b"]);
    let path: String = db
        .query_row(
            "SELECT path FROM PlaylistPath p JOIN Playlist l USING (id) WHERE l.title = 'Friday'",
            [],
            |r| r.get(0),
        )
        .expect("path");
    assert_eq!(path, "Gigs;2026;Friday;");
    // The top level is one chain: Gigs, then Top.
    let next_of_gigs: i64 = count(&db, "SELECT nextListId FROM Playlist WHERE title = 'Gigs'");
    let top: i64 = count(&db, "SELECT id FROM Playlist WHERE title = 'Top'");
    assert_eq!(next_of_gigs, top);
    assert_eq!(
        count(&db, "SELECT nextListId FROM Playlist WHERE title = 'Top'"),
        0
    );
    let (origin, blob): (String, Vec<u8>) = db
        .query_row(
            "SELECT t.originDatabaseUuid, p.beatData FROM Track t JOIN PerformanceData p \
             ON p.trackId = t.id WHERE t.path = '../Contents/A/a.mp3'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("row");
    assert_eq!(origin, UUID);
    let grid = beat_data::decode(&blob).expect("grid");
    assert!(grid.is_set && grid.default_grid.len() == 2);
    let cues: Vec<u8> = db
        .query_row("SELECT quickCues FROM PerformanceData LIMIT 1", [], |r| {
            r.get(0)
        })
        .expect("cues");
    assert_eq!(
        quick_cues::decode(&cues).expect("cues").cues[0].sample,
        44_100.0
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM PerformanceData"), 3);
}

/// Each list's edit date, by title.
fn edit_dates(db: &Connection) -> Vec<(String, rusqlite::types::Value)> {
    db.prepare("SELECT title, lastEditTime FROM Playlist ORDER BY title")
        .expect("prep")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("rows")
}

#[test]
fn lists_say_their_edit_date_as_text_and_earlier_numbers_become_text() {
    let text = |title: &str, date: &str| (title.to_owned(), date.to_owned().into());
    let mut db = library();
    let lists = vec![(key(&["Gigs"], "Friday"), vec![0])];
    write(&mut db, &[track("a")], &lists, false);
    let now = "2023-11-14 22:13:20";
    assert_eq!(edit_dates(&db), [text("Friday", now), text("Gigs", now)]);
    // A key from before: the date as seconds.
    db.execute(
        "UPDATE Playlist SET lastEditTime = 1600000000 WHERE title = 'Gigs'",
        [],
    )
    .expect("older");
    write(&mut db, &[track("a")], &lists, false);
    let older = "2020-09-13 12:26:40";
    assert_eq!(edit_dates(&db), [text("Friday", now), text("Gigs", older)]);
}

#[test]
fn writing_twice_changes_nothing_it_should_not() {
    let mut db = library();
    let tracks = vec![track("a"), track("b")];
    let lists = vec![(key(&["F"], "L"), vec![0, 1, 0])];
    write(&mut db, &tracks, &lists, false);
    let first_id = count(&db, "SELECT id FROM Track WHERE title = 'a'");
    let c = write(&mut db, &tracks, &lists, false);
    assert_eq!((c.added, c.updated), (0, 2));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM Track"), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM PerformanceData"), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM Playlist"), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM PlaylistEntity"), 2);
    assert_eq!(
        count(&db, "SELECT id FROM Track WHERE title = 'a'"),
        first_id
    );
    assert_eq!(list_titles(&db, "L"), ["a", "b"]);
}

#[test]
fn tracks_and_lists_someone_else_added_stay() {
    let mut db = library();
    db.execute(
        "INSERT INTO Track (path, filename, title) VALUES ('../Music/x.mp3', 'x.mp3', 'theirs')",
        [],
    )
    .expect("theirs");
    let theirs = db.last_insert_rowid();
    db.execute(
        "INSERT INTO Playlist (title, parentListId, isPersisted, nextListId) VALUES ('Mine', 0, 1, 0)",
        [],
    )
    .expect("list");
    let list = db.last_insert_rowid();
    db.execute(
        "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, membershipReference) \
         VALUES (?1, ?2, ?3, 0, 0)",
        params![list, theirs, UUID],
    )
    .expect("entity");
    let c = write(&mut db, &[track("a")], &[(key(&[], "Ours"), vec![0])], true);
    assert_eq!((c.added, c.kept, c.removed), (1, 1, 0));
    assert_eq!(list_titles(&db, "Mine"), ["theirs"]);
    assert_eq!(list_titles(&db, "Ours"), ["a"]);
}

#[test]
fn replace_drops_our_tracks_no_longer_exported_and_merge_keeps_them() {
    let mut db = library();
    let lists = vec![(key(&[], "L"), vec![0, 1])];
    write(&mut db, &[track("a"), track("b")], &lists, false);
    let c = write(&mut db, &[track("b")], &[], false);
    assert_eq!((c.kept, c.removed), (1, 0));
    let lists = vec![(key(&[], "L"), vec![0])];
    let c = write(&mut db, &[track("b")], &lists, true);
    assert_eq!((c.kept, c.removed), (0, 1));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM Track"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM PerformanceData"), 1);
    assert_eq!(list_titles(&db, "L"), ["b"]);
    // The removed id is never handed out again.
    write(&mut db, &[track("a")], &[], false);
    assert!(count(&db, "SELECT MAX(id) FROM Track") > 2);
}

/// The library's list titles, in the order of their ids.
fn all_lists(db: &Connection) -> Vec<String> {
    db.prepare("SELECT title FROM Playlist ORDER BY id")
        .expect("prep")
        .query_map([], |r| r.get(0))
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("rows")
}

#[test]
fn replace_drops_the_lists_no_longer_exported_and_merge_keeps_them() {
    let mut db = library();
    let tracks = [track("a"), track("b")];
    let before = vec![
        (key(&["Gigs", "2025"], "Old"), vec![0, 1]),
        (key(&["Gigs"], "Friday"), vec![0]),
        (key(&[], "Top"), vec![1]),
        (key(&[], "Last"), vec![1]),
    ];
    write(&mut db, &tracks, &before, false);
    let now = vec![
        (key(&["Gigs"], "Friday"), vec![1]),
        (key(&[], "Last"), vec![0]),
    ];
    write(&mut db, &tracks, &now, false);
    let every = ["Gigs", "2025", "Old", "Friday", "Top", "Last"];
    assert_eq!(all_lists(&db), every);
    write(&mut db, &tracks, &now, true);
    assert_eq!(all_lists(&db), ["Gigs", "Friday", "Last"]);
    assert_eq!(list_titles(&db, "Friday"), ["b"]);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM PlaylistEntity"), 2);
    // The chain closes over the list that went.
    assert_eq!(
        count(&db, "SELECT nextListId FROM Playlist WHERE title = 'Gigs'"),
        count(&db, "SELECT id FROM Playlist WHERE title = 'Last'")
    );
}

#[test]
fn replace_keeps_a_list_with_a_track_that_is_not_ours_and_its_folders() {
    let mut db = library();
    let lists = vec![(key(&["Theirs"], "Mixed"), vec![0])];
    write(&mut db, &[track("a")], &lists, false);
    db.execute(
        "INSERT INTO Track (path, filename, title) VALUES ('../Music/x.mp3', 'x.mp3', 'x')",
        [],
    )
    .expect("track");
    db.execute(
        "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, \
         membershipReference) SELECT id, ?1, ?2, 0, 0 FROM Playlist WHERE title = 'Mixed'",
        params![db.last_insert_rowid(), UUID],
    )
    .expect("entity");
    write(&mut db, &[track("a")], &[], true);
    assert_eq!(all_lists(&db), ["Theirs", "Mixed"]);
}

#[test]
fn replace_keeps_an_entry_of_another_library_whose_number_a_track_of_ours_has() {
    let mut db = library();
    write(&mut db, &[track("a")], &[(key(&[], "L"), vec![0])], false);
    db.execute("UPDATE PlaylistEntity SET databaseUuid = 'another'", [])
        .expect("theirs");
    let c = write(&mut db, &[track("b")], &[], true);
    assert_eq!(c.removed, 1);
    assert_eq!(all_lists(&db), ["L"]);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM PlaylistEntity"), 1);
}

/// Two covers and four tracks: a and b of one album, c of another, d without one.
fn album_tracks() -> (Vec<EngineTrack>, Vec<Art>) {
    let mut gallery = crate::covers::Gallery::default();
    let one = gallery.add(&png(600, 600, [10, 200, 10]));
    let two = gallery.add(&png(300, 300, [10, 10, 200]));
    let tracks = [("a", one), ("b", one), ("c", two), ("d", None)]
        .into_iter()
        .map(|(name, art)| EngineTrack { art, ..track(name) })
        .collect();
    (tracks, gallery.arts)
}

fn art_of(db: &Connection, title: &str) -> i64 {
    db.query_row(
        "SELECT albumArtId FROM Track WHERE title = ?1",
        [title],
        |r| r.get(0),
    )
    .expect("art id")
}

#[test]
fn covers_are_stored_once_and_tracks_without_one_keep_the_empty_row() {
    let mut db = library();
    let (tracks, art) = album_tracks();
    write_with_art(&mut db, &tracks, &art, &[], false);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM AlbumArt"), 3);
    let (a, b, c, d) = (
        art_of(&db, "a"),
        art_of(&db, "b"),
        art_of(&db, "c"),
        art_of(&db, "d"),
    );
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert_eq!(d, NO_ART);
    let (hash, blob): (Vec<u8>, Vec<u8>) = db
        .query_row(
            "SELECT hash, albumArt FROM AlbumArt WHERE id = ?1",
            [a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("row");
    assert_eq!(hash, art[0].hash);
    let picture =
        image::load_from_memory_with_format(&blob, image::ImageFormat::Jpeg).expect("a JPEG");
    assert_eq!((picture.width(), picture.height()), (256, 256));
    let kind: String = db
        .query_row(
            "SELECT typeof(hash) FROM AlbumArt WHERE id = ?1",
            [c],
            |r| r.get(0),
        )
        .expect("type");
    assert_eq!(kind, "blob");
}

#[test]
fn a_merge_reuses_cover_rows_and_leaves_others_alone() {
    let mut db = library();
    db.execute(
        "INSERT INTO AlbumArt (hash, albumArt) VALUES ('theirs', X'0102')",
        [],
    )
    .expect("their art");
    let theirs = db.last_insert_rowid();
    db.execute(
        "INSERT INTO Track (path, filename, title, albumArtId) \
         VALUES ('../Music/x.mp3', 'x.mp3', 'theirs', ?1)",
        [theirs],
    )
    .expect("their track");
    let (tracks, art) = album_tracks();
    write_with_art(&mut db, &tracks, &art, &[], false);
    let before = (art_of(&db, "a"), art_of(&db, "c"));
    // Again, then d gains a's cover: nothing new is stored.
    write_with_art(&mut db, &tracks, &art, &[], false);
    let mut again = tracks.clone();
    again[3].art = again[0].art;
    let c = write_with_art(&mut db, &again, &art, &[], true);
    assert_eq!((c.added, c.updated), (0, 4));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM AlbumArt"), 4);
    assert_eq!((art_of(&db, "a"), art_of(&db, "c")), before);
    assert_eq!(art_of(&db, "d"), before.0);
    // An export without covers leaves a track's cover as it was.
    write(&mut db, &tracks, &[], false);
    assert_eq!(art_of(&db, "a"), before.0);
    assert_eq!(art_of(&db, "theirs"), theirs);
    let blob: Vec<u8> = db
        .query_row(
            "SELECT albumArt FROM AlbumArt WHERE id = ?1",
            [theirs],
            |r| r.get(0),
        )
        .expect("theirs");
    assert_eq!(blob, [1, 2]);
}

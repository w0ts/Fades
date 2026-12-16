use super::*;
use crate::key_fixture::mp3_with_cover;
use crate::m3u::PlaylistKey;

/// [`write_key`], the files read afresh and no nudge.
fn write(
    dest: &Path,
    tracks: &[DeviceTrack],
    playlists: &Playlists,
    replace: bool,
) -> Result<KeyWritten> {
    write_key(
        dest,
        tracks,
        playlists,
        replace,
        0.0,
        &mut CopiedFiles::default(),
    )
}

fn tracks() -> Vec<DeviceTrack> {
    ["a", "b"]
        .iter()
        .map(|n| DeviceTrack {
            device_path: format!("/Contents/X/{n}.mp3"),
            title: (*n).to_owned(),
            bpm: 128.0,
            duration_s: 10,
            sample_rate: 44_100,
            ..DeviceTrack::default()
        })
        .chain(std::iter::once(DeviceTrack {
            title: "not copied".into(),
            ..DeviceTrack::default()
        }))
        .collect()
}

#[test]
fn a_key_gets_a_library_that_a_second_export_updates() {
    let dir = tempfile::tempdir().expect("dir");
    let lists: Playlists = vec![(
        PlaylistKey {
            folders: vec![],
            name: "Set".into(),
        },
        vec![2, 1, 0],
    )];
    let c = write(dir.path(), &tracks(), &lists, false)
        .expect("write")
        .counts;
    assert_eq!((c.added, c.playlists), (2, 1));
    let db = db_path(dir.path());
    assert!(db.is_file());
    assert!(!db.with_file_name("m.db.part").exists());
    let c = write(dir.path(), &tracks(), &lists, false)
        .expect("again")
        .counts;
    assert_eq!((c.added, c.updated), (0, 2));
    let conn = Connection::open(&db).expect("open");
    let id = schema::identity(&conn).expect("identity");
    assert_eq!(id.version, schema::VERSION);
    assert_eq!(id.uuid.len(), 36);
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM PlaylistEntity", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 2);
}

#[test]
fn an_older_library_is_left_alone() {
    let dir = tempfile::tempdir().expect("dir");
    let lib = dir.path().join(LIBRARY_DIR);
    std::fs::create_dir_all(&lib).expect("dir");
    std::fs::write(lib.join("m.db"), b"old").expect("old");
    assert!(write(dir.path(), &tracks(), &Vec::new(), false).is_err());
    assert_eq!(std::fs::read(lib.join("m.db")).expect("read"), b"old");
    assert!(!db_path(dir.path()).exists());
}

#[test]
fn uuids_have_the_usual_shape() {
    let u = new_uuid().expect("uuid");
    let parts: Vec<usize> = u.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12]);
    assert_eq!(&u[14..15], "4");
}

#[test]
fn covers_in_the_tags_reach_the_library_and_its_artwork_folder() {
    use crate::covers::tests::png;

    let dir = tempfile::tempdir().expect("dir");
    let folder = dir.path().join("Contents/X");
    std::fs::create_dir_all(&folder).expect("dir");
    let cover = png(500, 500, [250, 120, 0]);
    mp3_with_cover(&folder.join("a.mp3"), Some(cover.clone()));
    mp3_with_cover(&folder.join("b.mp3"), Some(cover.clone()));
    mp3_with_cover(&folder.join("c.mp3"), None);
    let mut list = tracks();
    list.push(DeviceTrack {
        device_path: "/Contents/X/c.mp3".into(),
        title: "c".into(),
        ..DeviceTrack::default()
    });
    write(dir.path(), &list, &Vec::new(), false).expect("write");
    let hash = crate::covers::hash_of(&cover);
    let file = dir
        .path()
        .join(LIBRARY_DIR)
        .join(art::ARTWORK_DIR)
        .join(art::file_name(&hash));
    let jpeg = std::fs::read(&file).expect("artwork file");
    let conn = Connection::open(db_path(dir.path())).expect("open");
    let ids: Vec<(String, i64)> = conn
        .prepare("SELECT title, albumArtId FROM Track ORDER BY title")
        .expect("prep")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("rows");
    assert_eq!(ids[0].1, ids[1].1);
    assert_ne!(ids[0].1, art::NO_ART);
    assert_eq!(ids[2], ("c".to_owned(), art::NO_ART));
    let (stored_hash, blob): (Vec<u8>, Vec<u8>) = conn
        .query_row(
            "SELECT hash, albumArt FROM AlbumArt WHERE id = ?1",
            [ids[0].1],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("art");
    assert_eq!(stored_hash, hash);
    assert_eq!(blob, jpeg);
    drop(conn);
    // A second export into the same key stores nothing new.
    write(dir.path(), &list, &Vec::new(), false).expect("again");
    let conn = Connection::open(db_path(dir.path())).expect("open");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM AlbumArt", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 2);
    drop(conn);
    let db = db_path(dir.path());
    let names: Vec<_> = std::fs::read_dir(db.parent().expect("folder"))
        .expect("read")
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(names, ["m.db"], "only the finished library reaches the key");
}

/// The Engine library's tracks, as (title, cover row), by title.
fn covers_of(conn: &Connection) -> Vec<(String, i64)> {
    conn.prepare("SELECT title, albumArtId FROM Track ORDER BY title")
        .expect("prep")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("rows")
}

#[test]
fn a_replace_removes_only_the_covers_its_dropped_tracks_alone_showed() {
    use crate::covers::{hash_of, tests::png};

    let dir = tempfile::tempdir().expect("dir");
    let key = dir.path();
    let folder = key.join("Contents/X");
    std::fs::create_dir_all(&folder).expect("dir");
    let (red, blue, green) = (
        png(300, 300, [255, 0, 0]),
        png(300, 300, [0, 0, 255]),
        png(300, 300, [0, 255, 0]),
    );
    let list: Vec<DeviceTrack> = [
        ("a", Some(&red)),
        ("b", Some(&red)),
        ("c", Some(&blue)),
        ("d", None),
        ("e", Some(&green)),
    ]
    .into_iter()
    .map(|(name, cover)| {
        mp3_with_cover(&folder.join(format!("{name}.mp3")), cover.cloned());
        DeviceTrack {
            device_path: format!("/Contents/X/{name}.mp3"),
            title: name.into(),
            ..DeviceTrack::default()
        }
    })
    .collect();
    write(key, &list, &Vec::new(), true).expect("write");
    // Other software's: a cover nothing points at, its file, and a track showing green.
    let art = key.join(LIBRARY_DIR).join(art::ARTWORK_DIR);
    let file = |cover: &[u8]| art.join(art::file_name(&hash_of(cover)));
    let theirs = art.join(art::file_name(&[7; 20]));
    std::fs::write(&theirs, b"theirs").expect("file");
    let conn = Connection::open(db_path(key)).expect("open");
    conn.execute("INSERT INTO AlbumArt (hash) VALUES (?1)", [[7u8; 20]])
        .expect("their row");
    let green_row = covers_of(&conn)[4].1;
    conn.execute(
        "INSERT INTO Track (path, filename, title, albumArtId) \
         VALUES ('../Music/x.mp3', 'x.mp3', 'x', ?1)",
        [green_row],
    )
    .expect("their track");
    let red_row = covers_of(&conn)[0].1;
    drop(conn);

    // b, c, d and e go: red is still a's, green still theirs, d had the empty row.
    let w = write(key, &list[..1], &Vec::new(), true).expect("replace");
    assert_eq!((w.counts.removed, w.cover_errors), (4, vec![]));
    let conn = Connection::open(db_path(key)).expect("open");
    assert_eq!(
        covers_of(&conn),
        [("a".to_owned(), red_row), ("x".to_owned(), green_row)]
    );
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM AlbumArt", [], |r| r.get(0))
        .expect("count");
    assert_eq!(rows, 4, "the empty row, red, green and theirs");
    let empty: i64 = conn
        .query_row("SELECT COUNT(*) FROM AlbumArt WHERE id = 1", [], |r| {
            r.get(0)
        })
        .expect("count");
    assert_eq!(empty, 1);
    assert!(!file(&blue).exists());
    assert!(file(&red).is_file() && file(&green).is_file() && theirs.is_file());
}

#[test]
fn a_cover_file_that_cannot_go_is_said_and_costs_nothing() {
    use crate::covers::{hash_of, tests::png};

    let dir = tempfile::tempdir().expect("dir");
    let key = dir.path();
    let folder = key.join("Contents/X");
    std::fs::create_dir_all(&folder).expect("dir");
    let cover = png(30, 30, [1, 2, 3]);
    mp3_with_cover(&folder.join("a.mp3"), Some(cover.clone()));
    mp3_with_cover(&folder.join("b.mp3"), None);
    write(key, &tracks(), &Vec::new(), true).expect("write");
    let art = key.join(LIBRARY_DIR).join(art::ARTWORK_DIR);
    let file = art.join(art::file_name(&hash_of(&cover)));
    std::fs::remove_file(&file).expect("remove");
    std::fs::create_dir(&file).expect("a folder in its place");
    let w = write(key, &tracks()[1..], &Vec::new(), true).expect("replace");
    assert_eq!((w.counts.removed, w.cover_errors.len()), (1, 1));
}

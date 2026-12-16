use fades_library::{Library, NodeKind};

use super::*;

const MAC: &str = "MAC";

fn library() -> Library {
    let mut lib = Library::open_in_memory().expect("lib");
    db::install(lib.sync_connection()).expect("install");
    db::set_meta(lib.sync_connection(), "device", MAC).expect("device");
    lib
}

/// A track `uid` whose existence `author` wrote, and its row id.
fn track(lib: &mut Library, uid: &str, author: &str) -> i64 {
    let conn = lib.sync_connection();
    conn.execute(
        "INSERT INTO tracks (path, title, uid) VALUES (?1, 'T', ?2)",
        params![format!("/m/{uid}.mp3"), uid],
    )
    .expect("track");
    let id = conn.last_insert_rowid();
    register(lib, uid, EXISTS, author);
    id
}

fn register(lib: &mut Library, uid: &str, group: &str, author: &str) {
    lib.sync_connection()
        .execute(
            "INSERT OR REPLACE INTO sync_state (kind, key, grp, clock, value, author, seq) \
             VALUES ('track', ?1, ?2, ?3, 'true', ?4, 1)",
            params![
                uid,
                group,
                format!("0000000000000001-00000000-{author}"),
                author
            ],
        )
        .expect("register");
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_track_another_device_made_has_arrived_one_made_here_has_not() {
    let mut lib = library();
    let own = track(&mut lib, "u-own", MAC);
    let pad = track(&mut lib, "u-pad", "PAD");
    lib.sync_connection()
        .execute(
            "INSERT INTO tracks (path, uid) VALUES ('fades-sync:u-gone', 'u-gone')",
            [],
        )
        .expect("stand-in");
    let stand_in = lib.sync_connection().last_insert_rowid();
    // The same file on both: made here first, known by the iPad's identity now.
    let merged = track(&mut lib, "u-pad2", "PAD");
    lib.sync_connection()
        .execute(
            "INSERT INTO uid_aliases (old_uid, track_id) VALUES ('u-old', ?1)",
            [merged],
        )
        .expect("alias");
    register(&mut lib, "u-old", EXISTS, MAC);
    let arrived = arrived_tracks(lib.sync_connection()).expect("arrived");
    assert!(arrived.contains(&pad) && arrived.contains(&stand_in));
    assert!(!arrived.contains(&own) && !arrived.contains(&merged));
}

/// One walk through this device's registers for each track took over half a
/// second on a library of 22,000 tracks.
#[test]
fn each_track_is_looked_up_by_its_key_alone() {
    let mut lib = library();
    let conn = lib.sync_connection();
    let sql = format!("EXPLAIN QUERY PLAN {}", arrived_sql(true));
    let mut stmt = conn.prepare(&sql).expect("plan");
    let steps: Vec<String> = stmt
        .query_map(params![MAC, "track", EXISTS, "x%"], |r| r.get(3))
        .expect("steps")
        .collect::<rusqlite::Result<_>>()
        .expect("text");
    let registers: Vec<&String> = steps.iter().filter(|s| s.contains(" s ")).collect();
    assert!(registers.len() >= 3, "{steps:?}");
    let by_key = |s: &&String| s.contains("(kind=? AND key=? AND grp=?)");
    assert!(registers.iter().all(by_key), "{steps:?}");
}

#[test]
fn before_the_first_sync_only_stand_ins_have_arrived() {
    let mut lib = Library::open_in_memory().expect("lib");
    lib.sync_connection()
        .execute(
            "INSERT INTO tracks (path, uid) VALUES ('/m/a.mp3', 'a')",
            [],
        )
        .expect("track");
    assert!(
        arrived_tracks(lib.sync_connection())
            .expect("arrived")
            .is_empty()
    );
}

/// The track `uid` becomes a stand-in: its audio is not here.
fn without_audio(lib: &mut Library, uid: &str) {
    let path = format!("{PLACEHOLDER_PREFIX}{uid}");
    lib.sync_connection()
        .execute("UPDATE tracks SET path = ?1 WHERE uid = ?2", [&path, uid])
        .expect("stand-in");
}

#[test]
fn only_a_stand_in_no_share_covers_and_never_edited_here_leaves_the_library() {
    let mut lib = library();
    for uid in ["gone", "covered", "edited", "listed"] {
        track(&mut lib, uid, "PAD");
        without_audio(&mut lib, uid);
    }
    // Copied to this device: it stays, shared or not.
    track(&mut lib, "audio here", "PAD");
    register(&mut lib, "edited", "cues", MAC);
    track(&mut lib, "guest", "GUEST");
    without_audio(&mut lib, "guest");
    track(&mut lib, "own", MAC);
    without_audio(&mut lib, "own");
    let listed = lib.track_by_uid("listed").expect("lookup").expect("row");
    let node = lib
        .create_node(None, NodeKind::Playlist, "Mine", None)
        .expect("list");
    lib.add_to_playlist(node, &[listed]).expect("added");
    let conn = lib.sync_connection();
    let tx = conn.transaction().expect("tx");
    let (devices, covered) = (set(&["PAD"]), set(&["covered"]));
    let shared = Shared {
        own: MAC,
        devices: &devices,
        covered: &covered,
    };
    let gone = uncovered(&tx, &shared, None).expect("looked up");
    assert_eq!(gone.len(), 1);
    assert!(forget_uncovered(&tx, &shared, gone[0]).expect("forget"));
    // Looked at again as it goes: the person may have listed it meanwhile.
    assert!(!forget_uncovered(&tx, &shared, listed).expect("looked at"));
    tx.commit().expect("commit");
    let left: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT uid FROM tracks ORDER BY uid")
            .expect("q");
        stmt.query_map([], |r| r.get(0))
            .expect("rows")
            .collect::<rusqlite::Result<_>>()
            .expect("uids")
    };
    assert_eq!(
        left,
        ["audio here", "covered", "edited", "guest", "listed", "own"]
    );
    let registers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sync_state WHERE key = 'gone'",
            [],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(registers, 0, "a later share brings it back whole");
}

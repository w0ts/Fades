//! Two files of one identity (the same audio twice), one of them merged into
//! another track: the one that stays is still that track.

use fades_library::Library;
use rusqlite::params;

use super::*;
use crate::record::{EXISTS, Kind, visible};

/// The tracks "kept", and "twice" with two files, the first merged into
/// "kept".
fn merged() -> (Dev, i64) {
    let mut d = Dev::new("DEV-A");
    let kept = d.add_track("kept", "Kept");
    let gone = d.add_track("twice", "Twice");
    d.sql(
        "INSERT INTO tracks (path, title, uid) VALUES ('/music/again.mp3', 'Twice', 'twice')",
        params![],
    );
    let stays = d.lib.sync_connection().last_insert_rowid();
    d.export();
    d.lib.merge_duplicates(kept, &[gone]).expect("merged");
    (d, stays)
}

fn there(lib: &mut Library, uid: &str) -> bool {
    visible(&crate::db::load(lib.sync_connection(), Kind::Track, uid).expect("registers"))
}

#[test]
fn the_file_that_stays_is_not_said_to_be_gone() {
    let (mut d, stays) = merged();
    d.export();
    assert!(there(&mut d.lib, "twice") && there(&mut d.lib, "kept"));
    // Its edits travel as its own.
    d.lib.set_rating(stays, 5).expect("rated");
    let mut devs = [d, Dev::new("DEV-B")];
    settle(&mut devs);
    let rating = |d: &mut Dev, uid: &str| -> i64 {
        let sql = "SELECT rating FROM tracks WHERE uid = ?1";
        let conn = d.lib.sync_connection();
        conn.query_row(sql, [uid], |r| r.get(0)).expect("there")
    };
    let [_, b] = &mut devs;
    assert!(rating(b, "twice") > 0);
    assert_eq!(rating(b, "kept"), 0);
}

/// As an earlier version wrote it down.
#[test]
fn one_said_to_be_gone_before_is_said_to_be_there_once() {
    let (mut d, _) = merged();
    d.export();
    let wrong = |d: &mut Dev, author: &str| {
        d.sql(
            "UPDATE sync_state SET author = ?1, value = '{\"alive\":false,\"moved_to\":\"kept\"}' \
             WHERE kind = 'track' AND grp = ?2 AND key = 'twice'",
            params![author, EXISTS],
        );
        d.sql("DELETE FROM sync_dirty", params![]);
        d.sql(
            "DELETE FROM sync_meta WHERE key = 'still_here_told'",
            params![],
        );
    };
    wrong(&mut d, "DEV-A");
    d.export();
    assert!(there(&mut d.lib, "twice"));
    // What another device said is that device's to put right.
    wrong(&mut d, "DEV-B");
    d.export();
    assert!(!there(&mut d.lib, "twice"));
}

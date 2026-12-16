use super::*;
use crate::record::{Kind, visible};

const MAC: &str = "MAC";

fn captured(lib: &mut Library) {
    let tx = lib.sync_connection().transaction().expect("tx");
    let mut ctx = Ctx::new(&tx, MAC).expect("ctx");
    capture(&mut ctx).expect("captured");
    ctx.finish().expect("kept");
    tx.commit().expect("commit");
}

/// A library with the track u1, written down, then edited.
fn library() -> Library {
    let mut lib = Library::open_in_memory().expect("library");
    let conn = lib.sync_connection();
    db::install(conn).expect("journal");
    conn.execute(
        "INSERT INTO tracks (path, title, uid) VALUES ('/m/u1.mp3', 'Title', 'u1')",
        [],
    )
    .expect("row");
    captured(&mut lib);
    lib.sync_connection()
        .execute("UPDATE tracks SET title = 'Edited'", [])
        .expect("edit");
    lib
}

#[test]
fn its_row_goes_and_no_deletion_is_ever_written_down() {
    let mut lib = library();
    let row = lib.track_by_uid("u1").expect("query").expect("row");
    let kept = lib.keep_track(row).expect("kept").expect("a track");
    let_go(&mut lib, MAC, row).expect("let go");
    assert_eq!(lib.track_by_uid("u1").expect("query"), None);
    let dirty = |lib: &mut Library| {
        let conn = lib.sync_connection();
        conn.query_row("SELECT COUNT(*) FROM sync_dirty", [], |r| r.get(0))
    };
    assert_eq!(dirty(&mut lib), Ok(0));
    // A later round writes down what there is: still no deletion, and the
    // edit made before is not lost.
    captured(&mut lib);
    let regs = db::load(lib.sync_connection(), Kind::Track, "u1").expect("registers");
    assert!(visible(&regs), "{regs:?}");
    let said = serde_json::to_string(&regs["tags"].1).expect("text");
    assert!(said.contains("Edited"), "{said}");
    // Put back, it is the track it was, and alive as it always was.
    lib.bring_back(&kept, std::path::Path::new("/m/u1.mp3"))
        .expect("back");
    captured(&mut lib);
    let again = db::load(lib.sync_connection(), Kind::Track, "u1").expect("registers");
    assert_eq!(again, regs);
}

#[test]
fn it_can_come_back_from_the_other_devices() {
    let mut lib = library();
    let row = lib.track_by_uid("u1").expect("query").expect("row");
    let_go(&mut lib, MAC, row).expect("let go");
    let uids = ["u1".to_owned()].into();
    assert_eq!(
        crate::bring_back::bring_back(&mut lib, MAC, &uids).expect("back"),
        1
    );
    let row = lib.track_by_uid("u1").expect("query").expect("row");
    let path = lib.path_of_row(row).expect("query").expect("a path");
    assert_eq!(path, "fades-sync:u1", "until its audio is here");
}

use super::*;

const MAC: &str = "MAC";

/// A library with the track `uid`, captured once.
fn library(uid: &str) -> Library {
    let mut lib = Library::open_in_memory().expect("library");
    let conn = lib.sync_connection();
    db::install(conn).expect("journal");
    conn.execute(
        "INSERT INTO tracks (path, title, artist, uid) VALUES ('/m/' || ?1, 'Title', 'Who', ?1)",
        [uid],
    )
    .expect("row");
    captured(&mut lib);
    lib
}

fn captured(lib: &mut Library) {
    let tx = lib.sync_connection().transaction().expect("tx");
    let mut ctx = Ctx::new(&tx, MAC).expect("ctx");
    capture(&mut ctx).expect("captured");
    ctx.finish().expect("kept");
    tx.commit().expect("commit");
}

fn rows(lib: &mut Library) -> Vec<(String, String)> {
    let mut stmt = lib
        .sync_connection()
        .prepare("SELECT path, title FROM tracks")
        .expect("query");
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
    rows.expect("rows").map(|r| r.expect("row")).collect()
}

#[test]
fn a_deleted_track_comes_back_with_its_tags_and_stays() {
    // Whether the deletion was written down before or not.
    for before in [true, false] {
        let mut lib = library("u1");
        lib.sync_connection()
            .execute("DELETE FROM tracks", [])
            .expect("deleted");
        if before {
            captured(&mut lib);
        }
        let uids = ["u1".to_owned(), "unknown".to_owned()].into();
        assert_eq!(bring_back(&mut lib, MAC, &uids).expect("back"), 1);
        let want = [("fades-sync:u1".to_owned(), "Title".to_owned())];
        assert_eq!(rows(&mut lib), want);
        let regs = db::load(lib.sync_connection(), Kind::Track, "u1").expect("registers");
        assert!(visible(&regs));
        assert_eq!(bring_back(&mut lib, MAC, &uids).expect("again"), 0);
        // Not an edit of the person's: nothing waits for a round.
        let dirty = lib
            .sync_connection()
            .query_row("SELECT COUNT(*) FROM sync_dirty", [], |r| r.get(0));
        assert_eq!(dirty, Ok(0));
    }
}

#[test]
fn a_track_that_is_here_is_left_alone() {
    let mut lib = library("u1");
    let uids = ["u1".to_owned()].into();
    assert_eq!(bring_back(&mut lib, MAC, &uids).expect("nothing"), 0);
    assert_eq!(rows(&mut lib)[0].0, "/m/u1");
}

fn mark(lib: &mut Library) -> Option<(i64, i64, i64)> {
    db::unsynced(lib.sync_connection()).expect("journal")
}

/// Sends what waits, into a folder of its own; the lines written.
fn export(lib: &mut Library) -> usize {
    let dir = tempfile::tempdir().expect("folder");
    let options = crate::exporter::ExportOptions {
        identify: false,
        compact: false,
    };
    let exporter = crate::exporter::Exporter::new(MAC, dir.path());
    let report = exporter.run(lib, options, &fades_bep::CancelToken::new());
    report.expect("exported").lines_written
}

#[test]
fn every_edit_moves_the_journals_mark() {
    let mut lib = library("u1");
    export(&mut lib);
    assert_eq!(mark(&mut lib), None);
    let mut seen = vec![None];
    for title in ["a", "b", "c"] {
        lib.sync_connection()
            .execute("UPDATE tracks SET title = ?1", [title])
            .expect("edit");
        let now = mark(&mut lib);
        assert!(!seen.contains(&now), "{title}: {now:?} after {seen:?}");
        assert_eq!(now.map(|m| m.0), Some(1), "the same one row");
        seen.push(now);
        // The journal's times are in milliseconds.
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
}

/// An edit made while a round runs is written down by that round's import,
/// after its export: it still has to go out.
#[test]
fn an_edit_written_down_after_the_export_is_still_unsynced() {
    let mut lib = library("u1");
    export(&mut lib);
    assert_eq!(mark(&mut lib), None);
    lib.sync_connection()
        .execute("UPDATE tracks SET title = 'late'", [])
        .expect("edit");
    let edited = mark(&mut lib);
    captured(&mut lib);
    let late = mark(&mut lib);
    assert!(
        late.is_some() && late != edited,
        "{late:?} after {edited:?}"
    );
    assert_eq!(export(&mut lib), 1);
    assert_eq!(mark(&mut lib), None, "now it went");
}

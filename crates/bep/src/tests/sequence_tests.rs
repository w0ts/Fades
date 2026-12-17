//! The numbers of the index updates a device sends: each update follows the
//! last record the peer got, even when records were forgotten before they
//! went out.

use crate::folder::Db;
use crate::proto::FileInfo;

fn record(name: &str) -> FileInfo {
    FileInfo {
        name: name.to_owned(),
        ..FileInfo::default()
    }
}

fn names(files: &[FileInfo]) -> Vec<&str> {
    files.iter().map(|f| f.name.as_str()).collect()
}

#[test]
fn a_record_forgotten_before_it_went_out_leaves_no_gap_in_the_updates() {
    let mut db = Db::default();
    for name in ["a", "b", "c"] {
        db.put_local(record(name));
    }
    // The app forgets the newest one before it was sent (a file removed).
    db.files.remove("c");
    let (sent, held) = db.news_after(0);
    assert_eq!(names(&sent), ["a", "b"]);
    // The peer holds up to b's number, not the highest number given out:
    // the next update says it follows that one, or the peer drops the link.
    assert_eq!(held, 2);
    db.put_local(record("d"));
    let (next, held) = db.news_after(held);
    assert_eq!(names(&next), ["d"]);
    assert_eq!(held, 4);
}

#[test]
fn nothing_new_keeps_what_the_peer_holds() {
    let mut db = Db::default();
    db.put_local(record("a"));
    db.put_local(record("b"));
    db.files.remove("b");
    let (sent, held) = db.news_after(1);
    assert_eq!(names(&sent), Vec::<&str>::new());
    assert_eq!(held, 1);
}

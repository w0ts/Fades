use super::*;
use crate::pdb::edit::{Editor, TrackFields};
use crate::pdb::seed;

fn library() -> Library {
    let mut ed = Editor::new(seed::build()).expect("seed");
    let id = ed
        .add_track(&TrackFields {
            title: "Grüv".into(),
            file_path: "/Contents/A/B/a.flac".into(),
            filename: "a.flac".into(),
            artist: Some("Kölsch".into()),
            album: Some("Alb".into()),
            analyze_path: "/PIONEER/USBANLZ/P000/00000001/ANLZ0000.DAT".into(),
            date_added: "2026-12-03".into(),
            tempo: 12_800,
            ..TrackFields::default()
        })
        .expect("track");
    let list = ed.create_playlist("Set", 0, false).expect("list");
    ed.add_to_playlist(list, id).expect("entry");
    read_pdb(&Database::parse(&ed.into_bytes()).expect("parses"))
}

#[test]
fn the_plain_database_mirrors_the_pdb() {
    let lib = library();
    assert_eq!(lib.artists, vec![(1, "Kölsch".to_owned())]);
    let dir = tempfile::tempdir().expect("dir");
    let plain = build_plain(&lib, "2026-12-03", dir.path()).expect("builds");
    assert_eq!(plain[20] as usize, sqlcipher::RESERVE);
    let path = dir.path().join("check.db");
    std::fs::write(&path, &plain).expect("write");
    let conn = Connection::open(&path).expect("opens");
    let (title, search, kind, bits): (String, String, i64, i64) = conn
        .query_row(
            "SELECT title, titleForSearch, fileType, analysedBits FROM content",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("row");
    assert_eq!(
        (title.as_str(), search.as_str(), kind, bits),
        ("Grüv", "GRUV", 5, 41)
    );
    let n: i64 = conn
        .query_row("SELECT count(*) FROM playlist_content", [], |r| r.get(0))
        .expect("count");
    assert_eq!(n, 1);
    let menu: String = conn
        .query_row("SELECT name FROM menuItem WHERE menuItem_id = 1", [], |r| {
            r.get(0)
        })
        .expect("menu");
    assert_eq!(menu, "\u{FFFA}GENRE\u{FFFB}");
}

#[test]
fn names_for_search_and_file_types() {
    assert_eq!(for_search("Maōh straße"), "MAOH STRASSE");
    assert_eq!(file_type("/a/b.AIFF"), Some(12));
    assert_eq!(file_type("/a/b.ogg"), None);
}

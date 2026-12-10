use super::*;
use crate::FileFacts;
use crate::retag::discogs::Details;

fn library(n: usize) -> (Library, Vec<i64>) {
    let mut lib = Library::open_in_memory().unwrap();
    let files = (0..n)
        .map(|i| (format!("/music/{i}.mp3").into(), FileFacts::default()))
        .collect();
    let ids = lib
        .add_read_files(files)
        .unwrap()
        .into_iter()
        .map(Option::unwrap)
        .collect();
    (lib, ids)
}

fn found(release_id: i64, picked: bool) -> Found {
    Found {
        record: Record {
            release_id,
            label: "Warp".into(),
            ..Record::default()
        },
        details: Details {
            picked,
            ..Details::default()
        },
    }
}

fn stored(track_id: i64, answer: Answer) -> Stored {
    Stored {
        track_id,
        answer,
        confidence: Some(0.5),
        found: (answer == Answer::Matched).then(|| found(7, false)),
        candidates: vec![Candidate {
            release_id: 7,
            title: "A - B".into(),
            ..Candidate::default()
        }],
        error: String::new(),
        looked_up_at: 1.0,
    }
}

fn track(id: i64, artist: &str, title: &str) -> TrackRow {
    TrackRow {
        id,
        artist: artist.into(),
        title: title.into(),
        duration_s: Some(300.0),
        ..TrackRow::default()
    }
}

fn details(sure: bool, label: &str, date: &str) -> TrackDetails {
    TrackDetails {
        id: "x".into(),
        album: "Album".into(),
        release_date: date.into(),
        label: label.into(),
        sure,
        ..TrackDetails::default()
    }
}

#[test]
fn a_lookup_round_trips_and_leaves_with_its_track() {
    let (mut lib, ids) = library(1);
    let s = stored(ids[0], Answer::Matched);
    lib.save_lookup(&s).unwrap();
    assert_eq!(lib.lookup_of(ids[0]).unwrap(), Some(s.clone()));
    lib.save_lookup(&s.clone().with_answer(Answer::Review))
        .unwrap();
    assert_eq!(
        lib.lookups().unwrap()[&ids[0]].answer,
        Answer::Review,
        "replaced"
    );
    lib.delete_tracks(&ids).unwrap();
    assert!(lib.lookups().unwrap().is_empty());
}

#[test]
fn an_unreadable_record_reads_as_none_and_an_unknown_status_as_an_error() {
    let (lib, ids) = library(1);
    lib.conn
        .execute(
            "INSERT INTO retag_lookups (track_id, status, record, candidates) \
             VALUES (?1, 'later', '{broken', '[{\"release_id\": 3, \"new\": 1}]')",
            params![ids[0]],
        )
        .unwrap();
    let s = lib.lookup_of(ids[0]).unwrap().unwrap();
    assert_eq!(s.answer, Answer::Error);
    assert_eq!(s.found, None);
    assert_eq!(s.candidates[0].release_id, 3, "unknown fields ignored");
}

#[test]
fn skipping_keeps_the_candidates_and_drops_the_record() {
    let (mut lib, ids) = library(1);
    lib.save_lookup(&stored(ids[0], Answer::Matched)).unwrap();
    lib.skip_lookup(ids[0]).unwrap();
    let s = lib.lookup_of(ids[0]).unwrap().unwrap();
    assert_eq!(
        (s.answer, s.found.is_none(), s.candidates.len()),
        (Answer::Skipped, true, 1)
    );
    lib.forget_lookups(&ids).unwrap();
    assert_eq!(lib.lookup_of(ids[0]).unwrap(), None);
}

#[test]
fn pending_skips_answers_unless_again_and_puts_failures_last() {
    let tracks = vec![
        track(1, "b", "x"),
        track(2, "a", "y"),
        track(3, "c", "z"),
        track(4, "", "no artist"),
        track(5, "d", "picked"),
    ];
    let mut lookups = HashMap::new();
    lookups.insert(2, stored(2, Answer::Error));
    lookups.insert(3, stored(3, Answer::NotFound));
    let mut picked = stored(5, Answer::Matched);
    picked.found = Some(found(9, true));
    lookups.insert(5, picked);
    let none: Option<&HashMap<i64, CatalogueRow>> = None;
    let ids = |todo: Vec<(i64, Query)>| todo.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(ids(pending(&tracks, &lookups, none, false)), [1, 2]);
    assert_eq!(ids(pending(&tracks, &lookups, none, true)), [1, 3, 2]);
    let q = &pending(&tracks, &lookups, none, false)[0].1;
    assert_eq!((q.artist.as_str(), q.seconds), ("b", Some(300.0)));
}

#[test]
fn pending_takes_back_what_the_catalogue_still_owes() {
    let tracks = vec![track(1, "a", "x"), track(2, "b", "y")];
    let mut lookups = HashMap::new();
    lookups.insert(1, stored(1, Answer::NotFound));
    lookups.insert(2, stored(2, Answer::Review));
    let mut rows = HashMap::new();
    rows.insert(
        2,
        CatalogueRow {
            track_id: 2,
            tried: Tried::NoMatch,
            details: None,
            tried_at: 0.0,
        },
    );
    let todo = pending(&tracks, &lookups, Some(&rows), false);
    assert_eq!(todo.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [1]);
}

#[test]
fn the_catalogue_is_asked_once_unless_again_and_never_when_complete() {
    let row = |details: Option<TrackDetails>| CatalogueRow {
        track_id: 1,
        tried: Tried::NoMatch,
        details,
        tried_at: 0.0,
    };
    assert!(should_ask_catalogue(None, false));
    assert!(!should_ask_catalogue(Some(&row(None)), false));
    assert!(should_ask_catalogue(Some(&row(None)), true));
    let complete = row(Some(details(false, "Warp", "2001")));
    assert!(!should_ask_catalogue(Some(&complete), true));
}

#[test]
fn searches_are_kept_and_guesses_decided() {
    let (mut lib, ids) = library(3);
    lib.save_catalogue_search(ids[0], &details(true, "Warp", "2001-02-03"))
        .unwrap();
    lib.save_catalogue_search(ids[1], &details(false, "Warp", "2001"))
        .unwrap();
    lib.save_catalogue_search(ids[2], &details(true, "", ""))
        .unwrap();
    let rows = lib.catalogue_rows().unwrap();
    assert_eq!(rows[&ids[0]].tried, Tried::Ok);
    assert_eq!(rows[&ids[1]].tried, Tried::Unsure);
    assert_eq!(rows[&ids[2]].tried, Tried::NoLabel);
    assert!(catalogue_settles(rows.get(&ids[0])));
    assert!(
        !catalogue_settles(rows.get(&ids[1])),
        "a guess fills nothing"
    );
    assert!(!catalogue_settles(rows.get(&ids[2])), "nothing to fill");
    assert_eq!(catalogue_infos(&rows).len(), 2);

    assert!(lib.accept_catalogue_guess(ids[1]).unwrap());
    assert!(
        !lib.accept_catalogue_guess(ids[1]).unwrap(),
        "no guess left"
    );
    assert!(catalogue_settles(
        lib.catalogue_rows().unwrap().get(&ids[1])
    ));

    lib.save_catalogue_search(ids[2], &details(false, "X", "1999"))
        .unwrap();
    lib.reject_catalogue_guess(ids[2]).unwrap();
    let rows = lib.catalogue_rows().unwrap();
    assert_eq!(rows[&ids[2]].tried, Tried::Rejected);
    assert!(rows[&ids[2]].details.is_some(), "the guess stays, unused");
    assert!(rows[&ids[2]].guess().is_none());
}

#[test]
fn a_miss_after_a_sure_search_keeps_what_it_found() {
    let (mut lib, ids) = library(1);
    lib.save_catalogue_search(ids[0], &details(true, "Warp", "2001"))
        .unwrap();
    lib.note_catalogue_tried(ids[0], Tried::NoMatch).unwrap();
    assert!(catalogue_settles(
        lib.catalogue_rows().unwrap().get(&ids[0])
    ));
}

#[test]
fn the_review_lists_doubts_and_guesses_the_database_did_not_match() {
    let mut lookups = HashMap::new();
    lookups.insert(1, stored(1, Answer::Review));
    lookups.insert(2, stored(2, Answer::Matched));
    let guess = |id| CatalogueRow {
        track_id: id,
        tried: Tried::Unsure,
        details: Some(details(false, "", "")),
        tried_at: 0.0,
    };
    let rows: HashMap<i64, CatalogueRow> = [(2, guess(2)), (3, guess(3))].into();
    let mut ids: Vec<i64> = review_ids(&lookups, &rows).into_iter().collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 3]);
    assert_eq!(matched_records(&lookups)[&2].release_id, 7);
    assert_eq!(counts(&lookups)[&Answer::Review], 1);
}

#[test]
fn a_library_an_earlier_version_kept_still_reads() {
    let dir = std::env::temp_dir().join(format!("fades-retag-earlier-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("library.sqlite");
    let ids = {
        let mut lib = Library::open(&path).unwrap();
        let files = (0..2)
            .map(|i| (format!("/music/{i}.mp3").into(), FileFacts::default()))
            .collect();
        let ids: Vec<i64> = lib
            .add_read_files(files)
            .unwrap()
            .into_iter()
            .map(Option::unwrap)
            .collect();
        // As an earlier version wrote it: the table's and the answer's old names, the
        // details' old id field.
        lib.conn
            .execute_batch(&format!(
                "ALTER TABLE retag_catalogue RENAME TO {EARLIER_TABLE};
                 INSERT INTO {EARLIER_TABLE} (track_id, status, details, tried_at) VALUES
                 ({0}, 'ok', '{{\"spotify_id\": \"abc\", \"label\": \"Warp\", \"sure\": true}}', 1.0);
                 INSERT INTO retag_lookups (track_id, status) VALUES ({0}, '{EARLIER_CATALOGUE}'),
                 ({1}, 'a-name-nobody-knows');",
                ids[0], ids[1]
            ))
            .unwrap();
        ids
    };
    let lib = Library::open(&path).unwrap();
    let rows = lib.catalogue_rows().unwrap();
    let details = rows[&ids[0]].details.as_ref().unwrap();
    assert_eq!(
        (details.id.as_str(), details.label.as_str()),
        ("abc", "Warp")
    );
    assert!(catalogue_settles(rows.get(&ids[0])));
    let lookups = lib.lookups().unwrap();
    assert_eq!(lookups[&ids[0]].answer, Answer::Catalogue);
    assert_eq!(lookups[&ids[1]].answer, Answer::Error, "unknown: retried");
    drop(lib);
    let _ = std::fs::remove_dir_all(&dir);
}

fn filed(artist: &str, title: &str, path: &str) -> TrackRow {
    TrackRow {
        path: path.into(),
        ..track(1, artist, title)
    }
}

fn names(row: &TrackRow) -> Option<(String, String)> {
    query_of(row).map(|q| (q.artist, q.title))
}

#[test]
fn a_tagged_track_is_searched_by_its_tags_not_its_file_name() {
    let row = filed(
        "Tag Artist",
        "Tag Title",
        "/music/File Artist - File Title.mp3",
    );
    assert_eq!(names(&row), Some(("Tag Artist".into(), "Tag Title".into())));
}

#[test]
fn an_empty_artist_or_title_comes_from_the_file_name() {
    let both = filed("", " ", "/music/Aphex Twin - Xtal.mp3");
    assert_eq!(names(&both), Some(("Aphex Twin".into(), "Xtal".into())));
    let artist = filed("", "Own Title", "/music/Aphex Twin - Xtal.mp3");
    assert_eq!(
        names(&artist),
        Some(("Aphex Twin".into(), "Own Title".into()))
    );
    let title = filed("Own Artist", "", "/music/Aphex Twin - Xtal.flac#2");
    assert_eq!(names(&title), Some(("Own Artist".into(), "Xtal".into())));
}

#[test]
fn a_file_name_without_an_artist_still_skips_the_track() {
    assert_eq!(names(&filed("", "Xtal", "/music/untitled.wav")), None);
    assert_eq!(
        names(&filed("", "", "relative/A - B.mp3")),
        None,
        "not a local file"
    );
    assert_eq!(names(&filed("", "Xtal", "")), None);
}

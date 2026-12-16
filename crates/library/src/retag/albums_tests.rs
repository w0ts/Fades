use serde_json::{Value, json};

use super::*;

/// Answers from fixed searches and releases; records what was asked.
#[derive(Default)]
struct Fake {
    searches: Vec<(Search, Vec<Value>)>,
    releases: Vec<(i64, Value)>,
    asked: Vec<String>,
}

impl Catalog for Fake {
    fn search(&mut self, search: &Search) -> Result<Vec<Value>, CatalogError> {
        self.asked.push(format!("search {:?}", search.fields()));
        Ok(self
            .searches
            .iter()
            .find(|(s, _)| s == search)
            .map_or_default(|(_, r)| r.clone()))
    }

    fn release(&mut self, id: i64) -> Result<Value, CatalogError> {
        self.asked.push(format!("release {id}"));
        self.releases
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, r)| r.clone())
            .ok_or(CatalogError::Failed {
                status: 404,
                message: "not found".into(),
            })
    }
}

fn file(id: i64, artist: &str, title: &str, album: &str, folder: &str) -> (i64, Query) {
    (
        id,
        Query::new(artist, title)
            .with_album(album)
            .with_folder(folder),
    )
}

fn ids(tracks: &[(i64, Query)]) -> Vec<i64> {
    tracks.iter().map(|(id, _)| *id).collect()
}

/// Four files of one album in /Music/Lumen, and one loose file.
fn lumen() -> Vec<(i64, Query)> {
    vec![
        file(1, "Lumen Ash", "Straight", "Shoulder", "/Music/Lumen"),
        file(9, "Aero", "Loose", "", "/Music"),
        file(2, "Lumen Ash", "Come Again", "Shoulder", "/Music/Lumen"),
        file(3, "Lumen Ash", "Night Ride", "Shoulder", "/Music/Lumen"),
        file(4, "Lumen Ash", "Below", "shoulder", "/Music/Lumen"),
    ]
}

fn shoulder_release() -> Value {
    json!({"id": 7, "year": 2019, "title": "Shoulder", "artists": [{"name": "Lumen Ash"}],
        "tracklist": [
            {"position": "A1", "title": "Straight", "duration": ""},
            {"position": "A2", "title": "Come Again", "duration": ""},
            {"position": "B1", "title": "Night Ride", "duration": ""},
            {"position": "B2", "title": "Night Ride (Dub)", "duration": ""}]})
}

fn result(id: i64, title: &str) -> Value {
    json!({"id": id, "title": title, "year": "2019", "format": ["Vinyl"], "country": "UK"})
}

#[test]
fn a_folder_of_three_files_sharing_an_album_is_an_album() {
    let (albums, alone) = album_folders(lumen());
    assert_eq!(ids(&alone), [9]);
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0].album, "Shoulder");
    assert_eq!(albums[0].artist, "Lumen Ash");
    assert_eq!(ids(&albums[0].tracks), [1, 2, 3, 4], "in the order given");
}

#[test]
fn two_files_or_no_shared_album_stay_alone() {
    let two = vec![
        file(1, "A", "One", "Shoulder", "/M/x"),
        file(2, "A", "Two", "Shoulder", "/M/x"),
    ];
    assert_eq!(ids(&album_folders(two).1), [1, 2]);
    let mixed = vec![
        file(1, "A", "One", "Shoulder", "/M/x"),
        file(2, "A", "Two", "Knee", "/M/x"),
        file(3, "A", "Three", "", "/M/x"),
    ];
    assert_eq!(ids(&album_folders(mixed).1), [1, 2, 3], "under two thirds");
    let no_folder = vec![
        file(1, "A", "One", "Shoulder", ""),
        file(2, "A", "Two", "Shoulder", ""),
        file(3, "A", "Three", "Shoulder", ""),
    ];
    assert_eq!(ids(&album_folders(no_folder).1), [1, 2, 3]);
}

#[test]
fn a_compilation_folder_has_no_artist() {
    let comp = vec![
        file(1, "A", "One", "Night Moves", "/M/c"),
        file(2, "B", "Two", "Night Moves", "/M/c"),
        file(3, "C", "Three", "Night Moves", "/M/c"),
    ];
    assert_eq!(album_folders(comp).0[0].artist, "");
    let various = vec![
        file(1, "Various Artists", "One", "Night Moves", "/M/c"),
        file(2, "Various", "Two", "Night Moves", "/M/c"),
        file(3, "Various", "Three", "Night Moves", "/M/c"),
    ];
    assert_eq!(album_folders(various).0[0].artist, "");
}

#[test]
fn each_file_takes_its_own_row_and_a_plain_title_before_a_version() {
    let (albums, _) = album_folders(lumen());
    let held = assign(&shoulder_release(), &albums[0].tracks);
    let rows: Vec<(i64, &str)> = held
        .iter()
        .map(|(id, m)| (*id, m.position.as_str()))
        .collect();
    assert_eq!(rows.len(), 3, "Below is not on it: {rows:?}");
    assert!(
        rows.contains(&(3, "B1")),
        "the plain Night Ride, not its dub"
    );
    assert!(rows.contains(&(1, "A1")));
    assert!(rows.contains(&(2, "A2")));
}

#[test]
fn a_release_holding_two_thirds_settles_them_and_is_offered_for_the_rest() {
    let mut fake = Fake {
        searches: vec![(
            Search::album("Lumen Ash", "Shoulder"),
            vec![result(7, "Lumen Ash - Shoulder")],
        )],
        releases: vec![(7, shoulder_release())],
        ..Fake::default()
    };
    let (mut albums, _) = album_folders(lumen());
    let got = look_up_album(&mut fake, albums.remove(0), Region::Europe).unwrap();
    assert_eq!(got.matched.len(), 3);
    for (_, lookup) in &got.matched {
        assert_eq!(lookup.status, Status::Matched);
        assert!(lookup.found.as_ref().unwrap().details.verified);
    }
    assert_eq!(ids(&got.left), [4], "Below goes on alone");
    assert_eq!(got.release.unwrap().release_id, 7);
    assert_eq!(
        fake.asked.len(),
        2,
        "one search, one release: {:?}",
        fake.asked
    );
}

#[test]
fn a_release_holding_too_few_settles_nothing() {
    let mut fake = Fake {
        searches: vec![(
            Search::album("Lumen Ash", "Shoulder"),
            vec![result(8, "Lumen Ash - Shoulder")],
        )],
        releases: vec![(
            8,
            json!({"id": 8, "artists": [{"name": "Lumen Ash"}],
                "tracklist": [{"position": "1", "title": "Straight"}]}),
        )],
        ..Fake::default()
    };
    let (mut albums, _) = album_folders(lumen());
    let got = look_up_album(&mut fake, albums.remove(0), Region::Europe).unwrap();
    assert_eq!(got.matched, []);
    assert_eq!(ids(&got.left), [1, 2, 3, 4]);
    assert_eq!(got.release, None);
}

#[test]
fn no_release_under_the_artist_is_searched_by_its_title_alone() {
    let mut fake = Fake {
        searches: vec![(
            Search::album("", "Shoulder"),
            vec![result(7, "Various - Shoulder")],
        )],
        releases: vec![(7, shoulder_release())],
        ..Fake::default()
    };
    let (mut albums, _) = album_folders(lumen());
    let got = look_up_album(&mut fake, albums.remove(0), Region::Europe).unwrap();
    assert_eq!(got.matched.len(), 3);
}

#[test]
fn the_album_comes_first_in_a_left_files_review() {
    let album = Candidate {
        release_id: 7,
        ..Candidate::default()
    };
    let other = Candidate {
        release_id: 3,
        ..Candidate::default()
    };
    let review = Lookup {
        status: Status::Review,
        confidence: None,
        found: None,
        candidates: vec![other.clone(), album.clone()],
        error: String::new(),
    };
    let got = with_album_first(review, &album);
    assert_eq!(got.candidates, [album.clone(), other]);
    let none = Lookup {
        status: Status::NotFound,
        candidates: Vec::new(),
        ..got.clone()
    };
    let got = with_album_first(none, &album);
    assert_eq!(got.status, Status::Review);
    assert_eq!(got.candidates, std::slice::from_ref(&album));
    let matched = Lookup {
        status: Status::Matched,
        ..got.clone()
    };
    assert_eq!(with_album_first(matched.clone(), &album), matched);
}

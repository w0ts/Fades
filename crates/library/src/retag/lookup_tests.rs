use serde_json::{Value, json};

use super::*;

/// Answers from fixed searches and releases; records what was asked.
#[derive(Default)]
struct Fake {
    searches: Vec<(Search, Vec<Value>)>,
    releases: Vec<(i64, Value)>,
    fail: Option<u16>,
    asked: Vec<String>,
}

impl Catalog for Fake {
    fn search(&mut self, search: &Search) -> Result<Vec<Value>, CatalogError> {
        self.asked.push(format!("search {:?}", search.fields()));
        if let Some(status) = self.fail {
            return Err(CatalogError::Failed {
                status,
                message: "refused".into(),
            });
        }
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

fn pressing(id: i64, format: &str, country: &str) -> Value {
    json!({"id": id, "master_id": 9, "title": "Aero - Shoulder EP", "year": "2019",
           "format": [format], "country": country, "label": ["Ridge Lines (2)"], "catno": "RL 4",
           "genre": ["Electronic"], "style": ["Techno"]})
}

#[test]
fn one_record_in_every_strong_result_needs_no_release() {
    let mut fake = Fake {
        searches: vec![(
            Search::by_artist("Aero", "Come Again"),
            vec![pressing(1, "Vinyl", "Germany"), pressing(2, "File", "UK")],
        )],
        ..Fake::default()
    };
    let query = Query::new("Aero", "Come Again (Original Mix)");
    let got = lookup(&mut fake, &query, false, Region::Europe).unwrap();
    assert_eq!(got.status, Status::Matched);
    assert_eq!(fake.asked.len(), 1, "one request");
    let found = got.found.unwrap();
    assert_eq!(found.record.release_id, 2, "the digital pressing");
    assert_eq!(found.record.label, "Ridge Lines");
    assert!(!found.details.verified);
}

#[test]
fn exact_dates_always_read_the_release() {
    let release = json!({"id": 1, "year": 2019, "released": "2019-05-03",
        "artists": [{"name": "Aero"}],
        "tracklist": [{"position": "A1", "title": "Come Again", "duration": "6:40"}]});
    let mut fake = Fake {
        searches: vec![(
            Search::by_artist("Aero", "Come Again"),
            vec![pressing(1, "File", "UK")],
        )],
        releases: vec![(1, release)],
        ..Fake::default()
    };
    let query = Query::new("Aero", "Come Again").with_seconds(Some(400.0));
    let got = lookup(&mut fake, &query, true, Region::Europe).unwrap();
    let found = got.found.unwrap();
    assert_eq!(found.record.released, "2019-05-03");
    assert_eq!(found.details.position, "A1");
    assert!(found.details.verified);
}

#[test]
fn a_refused_token_is_an_error_and_a_bad_request_is_not_found() {
    let query = Query::new("Aero", "Come Again");
    for (status, want) in [
        (401, Status::Error),
        (429, Status::Error),
        (500, Status::Error),
        (0, Status::Error),
        (400, Status::NotFound),
    ] {
        let mut fake = Fake {
            fail: Some(status),
            ..Fake::default()
        };
        let got = lookup(&mut fake, &query, false, Region::Europe).unwrap();
        assert_eq!(
            (got.status, got.error.as_str()),
            (want, "refused"),
            "{status}"
        );
    }
}

#[test]
fn a_stop_is_passed_on() {
    struct Stopping;
    impl Catalog for Stopping {
        fn search(&mut self, _: &Search) -> Result<Vec<Value>, CatalogError> {
            Err(CatalogError::Stopped)
        }
        fn release(&mut self, _: i64) -> Result<Value, CatalogError> {
            Err(CatalogError::Stopped)
        }
    }
    let got = lookup(&mut Stopping, &Query::new("A", "B"), false, Region::Any);
    assert_eq!(got, Err(Stopped));
}

#[test]
fn a_picked_release_is_kept_as_picked() {
    let release = json!({"id": 5, "year": 2001, "artists": [{"name": "Aero"}],
        "tracklist": [{"position": "2", "title": "Come Again"}]});
    let mut fake = Fake {
        releases: vec![(5, release)],
        ..Fake::default()
    };
    let chosen = Candidate {
        release_id: 5,
        ..Candidate::default()
    };
    let got = accept(&mut fake, &Query::new("Aero", "Come Again"), &chosen, None).unwrap();
    let found = got.found.unwrap();
    assert!(found.details.picked);
    assert_eq!(found.record.original_year, Some(2001));
    assert_eq!(got.candidates, [chosen]);
}

#[test]
fn the_track_the_user_picks_on_a_release_is_the_one_kept() {
    let release = json!({"id": 5, "artists": [{"name": "Aero"}],
        "tracklist": [{"position": "1", "title": "Come Again", "duration": "4:04"},
                      {"position": "4", "title": "Come Again (Instrumental)", "duration": "4:43"}]});
    let mut fake = Fake {
        releases: vec![(5, release)],
        ..Fake::default()
    };
    let chosen = Candidate {
        release_id: 5,
        ..Candidate::default()
    };
    let query = Query::new("Aero", "Come Again");
    let got = accept(&mut fake, &query, &chosen, Some("4")).unwrap();
    let details = got.found.unwrap().details;
    assert_eq!(details.position, "4");
    assert_eq!(details.track_title, "Come Again (Instrumental)");
}

#[test]
fn a_compilation_is_plausible_only_through_the_album() {
    let comp = Candidate {
        title: "Various - Night Moves".into(),
        ..Candidate::default()
    };
    let query = Query::new("Aero", "Come Again");
    assert!(!plausible(&query, &comp));
    assert!(plausible(&query.clone().with_album("Night Moves"), &comp));
    let single = Candidate {
        title: "Lumen Ash - Come Again".into(),
        ..Candidate::default()
    };
    assert!(!plausible(&query, &single));
}

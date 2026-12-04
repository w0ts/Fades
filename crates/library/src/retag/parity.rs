//! Expected values for synthetic inputs (`testdata/expected.json`), checked against
//! the reference behaviour: matching, ranking, scoring and the whole lookup.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::discogs::{Candidate, Found, Search};
use super::lookup::{Catalog, CatalogError, Status, lookup};
use super::regions::Region;
use super::release::{Query, parse_duration, rank_candidates, score_release};
use super::{seq, text};

#[path = "parity_tags.rs"]
mod tags;

pub(super) fn expected() -> Value {
    serde_json::from_str(include_str!("testdata/expected.json")).expect("valid test data")
}

/// Equal, with numbers within 1e-12.
pub(super) fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-12
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

pub(super) fn s(v: &Value) -> &str {
    v.as_str().expect("text")
}

pub(super) fn rows<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().expect("rows")
}

fn query(q: &Value) -> Query {
    Query::new(s(&q[0]), s(&q[1]))
        .with_album(s(&q[2]))
        .with_seconds(q[3].as_f64())
}

#[test]
fn similarity_of_strings() {
    let data = expected();
    for row in rows(&data, "ratio") {
        assert!(
            same(&json!(seq::ratio(s(&row[0]), s(&row[1]))), &row[2]),
            "{row}"
        );
    }
    for row in rows(&data, "similarity") {
        assert!(
            same(&json!(text::similarity(s(&row[0]), s(&row[1]))), &row[2]),
            "{row}"
        );
    }
    for row in rows(&data, "title_similarity") {
        let got = text::title_similarity(s(&row[0]), s(&row[1]));
        assert!(same(&json!(got), &row[2]), "{row}: {got}");
    }
    for row in rows(&data, "artist_score") {
        let got = text::artist_score(s(&row[0]), s(&row[1]));
        assert!(same(&json!(got), &row[2]), "{row}: {got}");
    }
}

#[test]
fn folded_titles_and_artists() {
    let data = expected();
    for (key, fold) in [
        ("norm_title", text::norm_title as fn(&str) -> String),
        ("search_title", text::search_title),
        ("norm_artist", text::norm_artist),
    ] {
        for row in rows(&data, key) {
            assert_eq!(fold(s(&row[0])), s(&row[1]), "{key}: {row}");
        }
    }
}

#[test]
fn ranking_and_scoring() {
    let data = expected();
    let results = rows(&data, "rank_results");
    for case in rows(&data, "rank") {
        let region = Region::from_key(s(&case["region"]));
        let got: Vec<Value> = rank_candidates(&query(&case["query"]), results, region)
            .iter()
            .map(|(score, r)| json!([r["id"], score]))
            .collect();
        assert!(same(&json!(got), &case["order"]), "{case}: {got:?}");
    }
    for case in rows(&data, "score_release") {
        let m = score_release(&query(&case["query"]), &data["release"]);
        let got = json!({"confidence": m.confidence, "artist": m.artist, "title": m.title,
            "duration": m.duration, "position": m.position, "track_title": m.track_title,
            "accepted": m.accepted(), "query": case["query"]});
        assert!(same(&got, case), "{case}: {got}");
    }
    for row in rows(&data, "parse_duration") {
        assert!(same(&json!(parse_duration(s(&row[0]))), &row[1]), "{row}");
    }
}

/// The test data's catalogue: searches keyed by their given fields.
struct Fake<'a> {
    case: &'a Value,
    calls: Vec<Value>,
}

fn fields_of(search: &Search) -> BTreeMap<String, String> {
    search
        .fields()
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn parse_key(key: &str) -> BTreeMap<String, String> {
    serde_json::from_str(key).expect("search key")
}

impl Fake<'_> {
    fn fail(&self, kind: &str) -> Result<(), CatalogError> {
        let fail = &self.case["fail"];
        if fail[0].as_str() == Some(kind) {
            return Err(CatalogError::Failed {
                status: fail[1].as_u64().unwrap() as u16,
                message: "boom".into(),
            });
        }
        Ok(())
    }
}

impl Catalog for Fake<'_> {
    fn search(&mut self, search: &Search) -> Result<Vec<Value>, CatalogError> {
        let fields = fields_of(search);
        self.calls.push(json!(["search", fields]));
        self.fail("search")?;
        let searches = self.case["searches"].as_object().unwrap();
        Ok(searches
            .iter()
            .find(|(k, _)| parse_key(k) == fields)
            .map_or_default(|(_, v)| v.as_array().unwrap().clone()))
    }

    fn release(&mut self, id: i64) -> Result<Value, CatalogError> {
        self.calls.push(json!(["release", id.to_string()]));
        self.fail("release")?;
        Ok(self.case["releases"][id.to_string()].clone())
    }
}

fn candidate_json(c: &Candidate) -> Value {
    json!({"release_id": c.release_id, "title": c.title, "year": c.year, "label": c.label,
        "catno": c.catno, "format": c.format, "score": c.score, "country": c.country,
        "master_id": c.master_id})
}

fn found_json(f: &Found) -> Map<String, Value> {
    let (r, d) = (&f.record, &f.details);
    let value = json!({"release_id": r.release_id, "genres": r.genres, "styles": r.styles,
        "label": r.label, "catno": r.catno, "country": r.country, "released": r.released,
        "year": r.year, "original_year": r.original_year, "origin": [],
        "master_id": d.master_id, "title": d.title, "formats": d.formats,
        "position": d.position, "track_title": d.track_title, "rating": d.rating,
        "votes": d.votes, "have": d.have, "want": d.want, "cover": d.cover, "uri": d.uri,
        "verified": d.verified, "picked": d.picked});
    value.as_object().unwrap().clone()
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Matched => "matched",
        Status::Review => "review",
        Status::NotFound => "none",
        Status::Error => "error",
    }
}

#[test]
fn whole_lookups() {
    let data = expected();
    for (name, case) in data["lookup"].as_object().unwrap() {
        let mut fake = Fake {
            case,
            calls: Vec::new(),
        };
        let exact = case["exact"].as_bool().unwrap();
        let got = lookup(&mut fake, &query(&case["query"]), exact, Region::Europe).unwrap();
        let calls: Vec<Value> = rows(case, "calls")
            .iter()
            .map(|c| match s(&c[0]) {
                "search" => json!(["search", parse_key(s(&c[1]))]),
                _ => c.clone(),
            })
            .collect();
        assert_eq!(fake.calls, calls, "{name}: requests");
        assert_eq!(status_name(got.status), s(&case["status"]), "{name}");
        assert!(
            same(&json!(got.confidence), &case["confidence"]),
            "{name}: {got:?}"
        );
        assert_eq!(got.error, s(&case["error"]), "{name}");
        let candidates: Vec<Value> = got.candidates.iter().map(candidate_json).collect();
        assert!(
            same(&json!(candidates), &case["candidates"]),
            "{name}: {candidates:?}"
        );
        match (&got.found, case["record"].as_object()) {
            (None, None) => {}
            (Some(found), Some(want)) => {
                let mine = found_json(found);
                for (key, value) in want {
                    assert!(
                        same(&mine[key], value),
                        "{name}.{key}: {} vs {value}",
                        mine[key]
                    );
                }
                if !want.contains_key("verified") {
                    assert!(!found.details.verified, "{name}");
                }
            }
            other => panic!("{name}: {other:?}"),
        }
    }
}

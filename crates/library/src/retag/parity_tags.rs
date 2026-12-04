//! Expected values for synthetic inputs: fields, dates, merging, labels, credits
//! and the catalogue search.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{expected, rows, s, same};
use crate::retag::credits::{names, remix_of, share, song_title, split_credit};
use crate::retag::fields::{Attr, Mapping, Record, planned_changes, release_date};
use crate::retag::labels::{canonical_label, clean_label, label_of};
use crate::retag::sources::{GenreOrder, SpotifyInfo, merge};
use crate::retag::spotify::{SpotifyCatalog, SpotifyError, cores, search_track, who};

fn known() -> HashSet<String> {
    HashSet::new()
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_owned()).collect()
}

fn record(name: &str) -> Option<Record> {
    let r =
        |id, genres: &[&str], styles: &[&str], label: &str, catno: &str, country: &str| Record {
            release_id: id,
            genres: strings(genres),
            styles: strings(styles),
            label: label.into(),
            catno: catno.into(),
            country: country.into(),
            ..Record::default()
        };
    let dated = |rec: Record, released: &str, year, original| Record {
        released: released.into(),
        year,
        original_year: original,
        ..rec
    };
    Some(match name {
        "full" => dated(
            r(
                1,
                &["Electronic", "Pop"],
                &["Deep House", "Minimal"],
                "Planet Rhythm Records",
                "PRRUK 108",
                "UK",
            ),
            "2024-11-15",
            Some(2024),
            Some(2024),
        ),
        "reissue" => dated(
            r(2, &["Electronic"], &[], "", "", ""),
            "2016",
            Some(2016),
            Some(1994),
        ),
        "first" => dated(
            r(3, &[], &["Techno"], "L", "C1", ""),
            "1994-05-02",
            Some(1994),
            Some(1994),
        ),
        "D" => dated(
            r(
                1,
                &["Electronic"],
                &["Techno"],
                "Planet Rhythm",
                "PRR 1",
                "UK",
            ),
            "2019-04-12",
            Some(2019),
            Some(2019),
        ),
        "D_NOLABEL" => dated(
            r(1, &["Electronic"], &["Techno"], "", "", ""),
            "2019",
            Some(2019),
            None,
        ),
        "D_EMPTY" => r(5, &[], &[], "", "", ""),
        _ => return None,
    })
}

fn info(name: &str) -> Option<SpotifyInfo> {
    let i = |date: &str, label: &str, genres: &[&str]| SpotifyInfo {
        album: "Album".into(),
        release_date: date.into(),
        label: label.into(),
        genres: strings(genres),
    };
    Some(match name {
        "S" => i("2021-06-01", "Ninja Tune", &["big beat"]),
        "S_BARE" => i("2021-06-01", "Ninja Tune", &[]),
        "S_ODD" => i("20x1", "", &[]),
        _ => return None,
    })
}

fn attr_name(attr: Attr) -> &'static str {
    match attr {
        Attr::Genres => "genres",
        Attr::Styles => "styles",
        Attr::Label => "label",
        Attr::Catno => "catno",
        Attr::Country => "country",
        Attr::Year => "year",
    }
}

#[test]
fn dates_and_planned_changes() {
    let data = expected();
    for row in rows(&data, "dates") {
        assert_eq!(
            release_date(s(&row[0]), row[1].as_i64()),
            s(&row[2]),
            "{row}"
        );
    }
    let currents = rows(&data, "planned_currents");
    let mappings = rows(&data, "planned_mappings");
    for case in rows(&data, "planned") {
        let rec = record(s(&case["record"])).unwrap();
        let current = &currents[case["current"].as_u64().unwrap() as usize];
        let stored = &mappings[case["mapping"].as_u64().unwrap() as usize];
        let mapping = Mapping::read(|k| stored[k].as_str().map(str::to_owned));
        let now =
            |f: crate::retag::fields::Field| current[f.key()].as_str().unwrap_or("").to_owned();
        let got: Vec<Value> =
            planned_changes(&rec, now, &mapping, case["replace"].as_bool().unwrap())
                .iter()
                .map(|c| json!([c.field.key(), c.old, c.new, c.provider.name()]))
                .collect();
        assert_eq!(json!(got), case["changes"], "{case}");
    }
}

#[test]
fn merging_sources() {
    let data = expected();
    for case in rows(&data, "merge") {
        let order = GenreOrder::from_key(s(&case["order"]));
        let got = merge(
            record(s(&case["d"])).as_ref(),
            info(s(&case["s"])).as_ref(),
            order,
        );
        let got = got.map(|r| {
            let origin: Vec<Value> = r
                .origin
                .iter()
                .map(|(a, p)| json!([attr_name(*a), p.name()]))
                .collect();
            json!({"release_id": r.release_id, "genres": r.genres, "styles": r.styles,
                "label": r.label, "catno": r.catno, "country": r.country, "released": r.released,
                "year": r.year, "original_year": r.original_year, "origin": origin})
        });
        assert!(same(&json!(got), &case["record"]), "{case}: {got:?}");
    }
}

#[test]
fn labels() {
    let data = expected();
    for row in rows(&data, "clean_label") {
        assert_eq!(clean_label(s(&row[0])), s(&row[1]), "{row}");
    }
    for row in rows(&data, "canonical_label") {
        assert_eq!(canonical_label(s(&row[0])), s(&row[1]), "{row}");
    }
    for row in rows(&data, "label_of") {
        assert_eq!(label_of(row[0].as_array().unwrap()), s(&row[1]), "{row}");
    }
}

#[test]
fn credits_and_songs() {
    let data = expected();
    let k = known();
    for row in rows(&data, "song_title") {
        assert_eq!(song_title(s(&row[0]), s(&row[1]), &k), s(&row[2]), "{row}");
    }
    for row in rows(&data, "remix_of") {
        assert_eq!(remix_of(s(&row[0])), s(&row[1]), "{row}");
    }
    for row in rows(&data, "names") {
        let credit = s(&row[0]);
        assert_eq!(
            json!(names(credit, "Song (feat. Zed Ka)", &k, false)),
            row[1],
            "{row}"
        );
        assert_eq!(json!(names(credit, "", &k, true)), row[2], "{row}");
        assert_eq!(json!(split_credit(credit)), row[3], "{row}");
    }
    for row in rows(&data, "share") {
        assert_eq!(json!(share(s(&row[0]), s(&row[1]), &k)), row[2], "{row}");
    }
    for row in rows(&data, "who") {
        let (artist, title, path) = (s(&row[0]), s(&row[1]), s(&row[2]));
        assert_eq!(json!(who(artist, title, path)), row[3], "{row}");
        assert_eq!(json!(cores(title, artist, &k)), row[4], "{row}");
    }
}

/// The test data's answers: every item for "*", else those under a word the
/// query contains.
struct Answers<'a> {
    answers: &'a Value,
    asked: Vec<String>,
}

impl SpotifyCatalog for Answers<'_> {
    fn search(&mut self, q: &str) -> Result<Value, SpotifyError> {
        self.asked.push(q.to_owned());
        let answers = self.answers.as_object().unwrap();
        let items = answers.get("*").cloned().unwrap_or_else(|| {
            let lower = q.to_lowercase();
            answers
                .iter()
                .find(|(word, _)| lower.contains(word.as_str()))
                .map_or_else(|| json!([]), |(_, items)| items.clone())
        });
        Ok(json!({"tracks": {"items": items}}))
    }
    fn track(&mut self, _: &str) -> Result<Value, SpotifyError> {
        unreachable!("searches only")
    }
    fn album(&mut self, _: &str) -> Result<Value, SpotifyError> {
        unreachable!("searches only")
    }
}

#[test]
fn catalogue_searches() {
    let data = expected();
    for (name, case) in data["spotify_search"].as_object().unwrap() {
        let args = &case["args"];
        let mut answers = Answers {
            answers: &case["answers"],
            asked: Vec::new(),
        };
        let seconds = args[3].as_f64().unwrap();
        let got = search_track(
            &mut answers,
            s(&args[1]),
            s(&args[2]),
            seconds,
            "",
            &known(),
        )
        .unwrap();
        assert_eq!(json!(answers.asked), case["asked"], "{name}");
        let got = got.map(|m| {
            json!({"uri": m.uri, "artist": m.artist, "title": m.title,
                "duration_s": m.duration_s, "sure": m.sure})
        });
        assert!(same(&json!(got), &case["match"]), "{name}: {got:?}");
    }
}

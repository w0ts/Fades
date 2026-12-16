//! Reading the release database's answers: search results and releases into
//! [`Found`] records and review [`Candidate`]s, and the search requests to send.

use serde_json::Value;

use super::fields::Record;
use super::json;
use super::release::{ReleaseMatch, original_year, round3, tracks};
use super::text::{DB_NUMBER, listed_title};

/// One release search: the non-empty fields are sent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Search {
    pub artist: String,
    pub release_title: String,
    pub track: String,
    /// Free text.
    pub q: String,
}

/// Releases per search page asked for (the first page only).
pub const PER_PAGE: &str = "50";

impl Search {
    pub fn by_artist(artist: &str, track: &str) -> Self {
        Self {
            artist: artist.to_owned(),
            track: track.to_owned(),
            ..Self::default()
        }
    }

    pub fn on_album(album: &str, track: &str) -> Self {
        Self {
            release_title: album.to_owned(),
            track: track.to_owned(),
            ..Self::default()
        }
    }

    /// A release by its title, and its artist when the album has one.
    pub fn album(artist: &str, album: &str) -> Self {
        Self {
            artist: artist.to_owned(),
            release_title: album.to_owned(),
            ..Self::default()
        }
    }

    pub fn free_text(q: &str) -> Self {
        Self {
            q: q.to_owned(),
            ..Self::default()
        }
    }

    /// The given fields by name, without the paging and type.
    pub fn fields(&self) -> Vec<(&'static str, &str)> {
        [
            ("artist", self.artist.as_str()),
            ("release_title", self.release_title.as_str()),
            ("track", self.track.as_str()),
            ("q", self.q.as_str()),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .collect()
    }

    /// The query parameters of the request: the given fields, releases only, one page.
    pub fn params(&self) -> Vec<(&'static str, &str)> {
        let mut params = self.fields();
        params.push(("type", "release"));
        params.push(("per_page", PER_PAGE));
        params
    }
}

/// A release offered for review: enough to recognise it in a list.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Candidate {
    pub release_id: i64,
    /// "Artist - Release".
    pub title: String,
    pub year: Option<i64>,
    pub label: String,
    pub catno: String,
    pub format: String,
    pub score: f64,
    pub country: String,
    pub master_id: Option<i64>,
}

/// "none" is the database's empty catalogue number.
fn catno(raw: String) -> String {
    if raw.to_lowercase() == "none" {
        String::new()
    } else {
        raw
    }
}

/// The first `n` items of a list, as text.
fn first_strings(value: &Value, key: &str, n: usize) -> Vec<String> {
    json::strings(value, key).into_iter().take(n).collect()
}

pub fn candidate(score: f64, result: &Value) -> Candidate {
    Candidate {
        release_id: json::int(result, "id").unwrap_or(0),
        title: json::text(result, "title"),
        year: json::int(result, "year"),
        label: json::strings(result, "label")
            .into_iter()
            .next()
            .unwrap_or_default(),
        catno: catno(json::text(result, "catno")),
        format: first_strings(result, "format", 3).join(", "),
        score: round3(score),
        country: json::text(result, "country"),
        master_id: json::int(result, "master_id"),
    }
}

/// What a match keeps besides the fillable values, for showing it.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Details {
    pub master_id: Option<i64>,
    pub title: String,
    pub formats: Vec<String>,
    /// The track's place on the release; "" when no tracklist was read.
    pub position: String,
    pub track_title: String,
    pub rating: Option<f64>,
    pub votes: Option<i64>,
    pub have: Option<i64>,
    pub want: Option<i64>,
    pub cover: String,
    pub uri: String,
    /// The track was found on the tracklist (not decided by the search alone).
    pub verified: bool,
    /// The user picked this release from the review list.
    pub picked: bool,
}

/// An accepted release: its values and its details.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Found {
    pub record: Record,
    pub details: Details,
}

/// A release that was fetched, with the track found on it (if any).
pub fn from_release(release: &Value, results: &[Value], found: Option<&ReleaseMatch>) -> Found {
    let labels = json::list(release, "labels");
    let label = labels.first().unwrap_or(&Value::Null);
    let year = json::int(release, "year").filter(|y| *y != 0);
    let master_id = json::int(release, "master_id");
    let community = json::object(release, "community");
    let rating = json::object(community, "rating");
    let cover = json::list(release, "images")
        .first()
        .map_or_else(String::new, |image| {
            let small = json::text(image, "uri150");
            if small.is_empty() {
                json::text(image, "uri")
            } else {
                small
            }
        });
    let record = Record {
        release_id: json::int(release, "id").unwrap_or(0),
        genres: json::strings(release, "genres"),
        styles: json::strings(release, "styles"),
        label: DB_NUMBER
            .replace_all(&json::text(label, "name"), "")
            .into_owned(),
        catno: catno(json::text(label, "catno")),
        country: json::text(release, "country"),
        released: json::text(release, "released"),
        year,
        original_year: original_year(year, master_id, results),
        origin: Vec::new(),
    };
    let details = Details {
        master_id,
        title: json::text(release, "title"),
        formats: json::list(release, "formats")
            .iter()
            .map(|f| json::text(f, "name"))
            .collect(),
        position: found.map_or_else(String::new, |m| m.position.clone()),
        track_title: found.map_or_else(String::new, |m| m.track_title.clone()),
        rating: json::float(rating, "average"),
        votes: json::int(rating, "count"),
        have: json::int(community, "have"),
        want: json::int(community, "want"),
        cover,
        uri: json::text(release, "uri"),
        verified: false,
        picked: false,
    };
    Found { record, details }
}

/// A match decided by the search alone: the date is the year only, and it is not
/// verified (no tracklist was read).
pub fn from_search(result: &Value, results: &[Value]) -> Found {
    let year = json::int(result, "year");
    let master_id = json::int(result, "master_id");
    let listed = json::text(result, "title");
    let record = Record {
        release_id: json::int(result, "id").unwrap_or(0),
        genres: json::strings(result, "genre"),
        styles: json::strings(result, "style"),
        label: json::strings(result, "label")
            .first()
            .map_or_else(String::new, |l| DB_NUMBER.replace_all(l, "").into_owned()),
        catno: catno(json::text(result, "catno")),
        country: json::text(result, "country"),
        released: year
            .filter(|y| *y != 0)
            .map_or_else(String::new, |y| y.to_string()),
        year,
        original_year: original_year(year, master_id, results),
        origin: Vec::new(),
    };
    let title = listed_title(&listed);
    let details = Details {
        master_id,
        title: if title.is_empty() {
            listed.clone()
        } else {
            title.to_owned()
        },
        formats: first_strings(result, "format", 3),
        cover: json::text(result, "thumb"),
        uri: json::text(result, "uri"),
        ..Details::default()
    };
    Found { record, details }
}

/// One row of a release's tracklist for the review, the matching row marked:
/// what tells one pressing or compilation from another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TracklistRow {
    pub position: String,
    /// The track's own artists; "" when they are the release's.
    pub artists: String,
    pub title: String,
    pub duration: String,
    pub is_match: bool,
}

pub fn tracklist(found: &ReleaseMatch, release: &Value) -> Vec<TracklistRow> {
    tracks(release)
        .map(|track| {
            let position = json::text(track, "position");
            TracklistRow {
                is_match: !found.position.is_empty() && position == found.position,
                position,
                artists: json::list(track, "artists")
                    .iter()
                    .map(|a| json::text(a, "name"))
                    .collect::<Vec<_>>()
                    .join(", "),
                title: json::text(track, "title"),
                duration: json::text(track, "duration"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_search_sends_only_what_is_given() {
        let s = Search::by_artist("Aero", "Come Again");
        assert_eq!(
            s.params(),
            [
                ("artist", "Aero"),
                ("track", "Come Again"),
                ("type", "release"),
                ("per_page", "50")
            ]
        );
        assert_eq!(Search::free_text("x").fields(), [("q", "x")]);
    }

    #[test]
    fn a_candidate_keeps_what_tells_it_apart() {
        let r = json!({"id": 7, "title": "Aero - EP", "year": "2019", "label": ["L", "M"],
                       "catno": "None", "format": ["File", "MP3", "EP", "Album"], "country": "UK"});
        let c = candidate(0.123_456, &r);
        assert_eq!(
            (c.release_id, c.year, c.label.as_str()),
            (7, Some(2019), "L")
        );
        assert_eq!((c.catno.as_str(), c.format.as_str()), ("", "File, MP3, EP"));
        assert_eq!(c.score, 0.123);
    }

    #[test]
    fn the_matching_row_is_marked() {
        let release = json!({"tracklist": [
            {"type_": "heading", "title": "Side A"},
            {"position": "A1", "title": "One", "duration": "5:00"},
            {"position": "A2", "title": "Two", "artists": [{"name": "Guest"}]}]});
        let found = ReleaseMatch {
            position: "A2".into(),
            ..ReleaseMatch::default()
        };
        let rows = tracklist(&found, &release);
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].is_match && rows[1].is_match);
        assert_eq!(rows[1].artists, "Guest");
    }
}

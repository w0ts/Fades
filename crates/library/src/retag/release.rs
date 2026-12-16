//! Which release a track is on, and how sure the match is.
//!
//! The release database describes releases; a track is found by a search for its
//! artist and title, then confirmed on a release's tracklist:
//!
//! 1. [`rank_candidates`] orders the search results by how well their artist (and
//!    the album, when the track has one) agree with the track.
//! 2. [`score_release`] finds the track on a release's tracklist (title, then
//!    length) and gives the match one confidence in 0-1.
//!
//! The original year comes free: the earliest year among the search results on the
//! same master release ([`original_year`]).

use serde_json::Value;

use super::json;
use super::regions::{Region, release_preference};
use super::text::{
    adds_version, artist_score, listed_artist, listed_title, norm_artist, norm_title, similarity,
    title_similarity,
};

/// At or above: accepted without asking. Below: kept for review.
pub const ACCEPT_AT: f64 = 0.85;
/// A candidate is worth reviewing only if its release artist is at least this close.
pub const PLAUSIBLE_ARTIST: f64 = 0.6;
/// Artist and title must each clear this on their own: a perfect title by the
/// wrong artist is a cover, not a match.
pub const PART_FLOOR: f64 = 0.75;

/// What is known of the track to look up.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Query {
    pub artist: String,
    pub title: String,
    pub album: String,
    /// The track's length, for the tracklist check.
    pub seconds: Option<f64>,
    /// The folder the file is in: the files of one album folder are looked up
    /// together ([`super::albums`]). Empty when unknown.
    pub folder: String,
}

impl Query {
    pub fn new(artist: &str, title: &str) -> Self {
        Self {
            artist: artist.to_owned(),
            title: title.to_owned(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_album(self, album: &str) -> Self {
        Self {
            album: album.to_owned(),
            ..self
        }
    }

    #[must_use]
    pub fn with_seconds(self, seconds: Option<f64>) -> Self {
        Self { seconds, ..self }
    }

    #[must_use]
    pub fn with_folder(self, folder: &str) -> Self {
        Self {
            folder: folder.to_owned(),
            ..self
        }
    }
}

/// 0-1: how well a search result's release artist is the track's artist. A
/// compilation ("Various") never is.
pub fn result_artist_score(query: &Query, result: &Value) -> f64 {
    let listed = json::text(result, "title");
    let artist = listed_artist(&listed);
    if norm_artist(artist) == "various" {
        return 0.0;
    }
    artist_score(&query.artist, artist)
}

/// `x` rounded to 3 decimals, the nearest decimal of its exact value.
pub(crate) fn round3(x: f64) -> f64 {
    format!("{x:.3}").parse().unwrap_or(x)
}

/// Search results, best first, each with a 0-1 pre-score from the result alone.
///
/// A compilation ranks below the artist's own release of the same track: its year
/// and label describe the compilation, not the record. Pressings of one record
/// score alike; among equals, the preferred one comes first.
pub fn rank_candidates<'a>(
    query: &Query,
    results: &'a [Value],
    region: Region,
) -> Vec<(f64, &'a Value)> {
    let mut ranked: Vec<(f64, &Value)> = results
        .iter()
        .map(|result| {
            let listed = json::text(result, "title");
            let artist = listed_artist(&listed);
            let mut score = if norm_artist(artist) == "various" {
                0.5
            } else {
                artist_score(&query.artist, artist)
            };
            if !query.album.is_empty() {
                let album = similarity(
                    &norm_title(&query.album),
                    &norm_title(listed_title(&listed)),
                );
                score = 0.8 * score + 0.2 * album;
            }
            (score, result)
        })
        .collect();
    ranked.sort_by(|(sa, ra), (sb, rb)| {
        round3(*sb)
            .total_cmp(&round3(*sa))
            .then_with(|| release_preference(ra, region).cmp(&release_preference(rb, region)))
    });
    ranked
}

/// The earliest year among the search results on the same master release.
pub fn original_year(
    release_year: Option<i64>,
    master_id: Option<i64>,
    results: &[Value],
) -> Option<i64> {
    let mut years: Vec<i64> = release_year.filter(|y| *y != 0).into_iter().collect();
    if let Some(master) = master_id.filter(|m| *m != 0) {
        for result in results {
            let same = result.get("master_id").and_then(Value::as_f64) == Some(master as f64);
            if let Some(year) = json::int(result, "year").filter(|y| *y > 0)
                && same
            {
                years.push(year);
            }
        }
    }
    years.into_iter().min()
}

/// A tracklist length, "5:32" or "1:02:10", in seconds.
pub fn parse_duration(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.len() < 2
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mut seconds: u64 = 0;
    for part in parts {
        seconds = seconds.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    Some(seconds as f64)
}

/// 1 within 5 s, 0 beyond 30 s; 0.5 (no evidence) when either length is unknown.
fn duration_score(ours: Option<f64>, theirs: Option<f64>) -> f64 {
    match (ours.filter(|s| *s != 0.0), theirs.filter(|s| *s != 0.0)) {
        (Some(ours), Some(theirs)) => {
            let off = (ours - theirs).abs();
            if off <= 5.0 {
                1.0
            } else {
                (1.0 - (off - 5.0) / 25.0).max(0.0)
            }
        }
        _ => 0.5,
    }
}

/// The track found on a release, and how sure.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReleaseMatch {
    pub confidence: f64,
    pub artist: f64,
    pub title: f64,
    pub duration: f64,
    /// The track's place on the release, "A2"; "" when none was close.
    pub position: String,
    pub track_title: String,
}

impl ReleaseMatch {
    pub fn accepted(&self) -> bool {
        self.confidence >= ACCEPT_AT && self.artist >= PART_FLOOR && self.title >= PART_FLOOR
    }
}

/// Real tracks of a tracklist: headings and index entries left out.
pub(crate) fn tracks(release: &Value) -> impl Iterator<Item = &Value> {
    json::list(release, "tracklist")
        .iter()
        .filter(|t| match t.get("type_") {
            None => true,
            Some(kind) => kind.as_str() == Some("track"),
        })
}

/// The track's own artists, else the release's, as one credit.
fn track_artists(track: &Value, release: &Value) -> String {
    let own = json::list(track, "artists");
    let names = if own.is_empty() {
        json::list(release, "artists")
    } else {
        own
    };
    names
        .iter()
        .map(|a| json::text(a, "name"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Find the query's track on `release`: among the tracks whose title is close, the
/// best-scoring one decides. None close: no match (confidence 0). The title decides
/// first: a 90-track compilation always has a track of the right length. A track
/// that names a version the query does not (an instrumental, a remix) comes after
/// every one that does not, whatever its length.
pub fn score_release(query: &Query, release: &Value) -> ReleaseMatch {
    let mut best: Option<(bool, ReleaseMatch)> = None;
    for track in tracks(release) {
        let Some(found) = track_match(query, release, track) else {
            continue;
        };
        let plain = !adds_version(&query.title, &found.track_title);
        let better = best.as_ref().is_none_or(|(best_plain, best)| {
            (plain, found.confidence) > (*best_plain, best.confidence)
        });
        if better {
            best = Some((plain, found));
        }
    }
    best.map_or_default(|(_, found)| found)
}

/// The query scored against the track at `position` on `release`, the one the
/// user says it is, however far its title: no such track, no match.
pub fn score_track_at(query: &Query, release: &Value, position: &str) -> ReleaseMatch {
    tracks(release)
        .find(|t| json::text(t, "position") == position)
        .map_or_default(|track| scored(query, release, track))
}

/// Every track of `release` whose title is close to the query's, each with
/// whether it names no version the query does not (see [`score_release`]).
pub fn close_tracks(query: &Query, release: &Value) -> Vec<(bool, ReleaseMatch)> {
    tracks(release)
        .filter_map(|track| track_match(query, release, track))
        .map(|found| (!adds_version(&query.title, &found.track_title), found))
        .collect()
}

/// The query scored against `track`, when its title is close.
fn track_match(query: &Query, release: &Value, track: &Value) -> Option<ReleaseMatch> {
    let found = scored(query, release, track);
    (found.title >= PART_FLOOR && found.confidence > 0.0).then_some(found)
}

fn scored(query: &Query, release: &Value, track: &Value) -> ReleaseMatch {
    let track_title = json::text(track, "title");
    let title = title_similarity(&query.title, &track_title);
    let artist = artist_score(&query.artist, &track_artists(track, release));
    let duration = duration_score(
        query.seconds,
        parse_duration(&json::text(track, "duration")),
    );
    ReleaseMatch {
        confidence: 0.4 * artist + 0.45 * title + 0.15 * duration,
        artist,
        title,
        duration,
        position: json::text(track, "position"),
        track_title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tracks: &Value, artist: &str) -> Value {
        json!({"artists": [{"name": artist}], "tracklist": tracks})
    }

    fn ids(ranked: &[(f64, &Value)]) -> Vec<i64> {
        ranked
            .iter()
            .map(|(_, r)| r["id"].as_i64().unwrap())
            .collect()
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("5:32"), Some(332.0));
        assert_eq!(parse_duration("1:02:10"), Some(3730.0));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("5'32"), None);
    }

    #[test]
    fn the_track_is_found_on_the_release() {
        let q = Query::new("Aero", "Come Again (Original Mix)").with_seconds(Some(401.0));
        let r = release(
            &json!([{"type_": "track", "position": "A1", "title": "Straight", "duration": "6:10"},
                   {"type_": "track", "position": "A2", "title": "Come Again", "duration": "6:43"}]),
            "Aero",
        );
        let m = score_release(&q, &r);
        assert_eq!(m.position, "A2");
        assert!(m.accepted());
    }

    #[test]
    fn the_wrong_artist_is_not_accepted_however_good_the_title() {
        let q = Query::new("Aero", "Come Again");
        let r = release(
            &json!([{"position": "1", "title": "Come Again"}]),
            "Madonna",
        );
        assert!(!score_release(&q, &r).accepted());
    }

    #[test]
    fn a_track_far_off_in_length_loses_confidence() {
        let q = Query::new("Aero", "Come Again").with_seconds(Some(400.0));
        let at = |d: &str| {
            let r = release(
                &json!([{"position": "1", "title": "Come Again", "duration": d}]),
                "Aero",
            );
            score_release(&q, &r).confidence
        };
        assert!(at("6:41") > at("3:00"));
    }

    #[test]
    fn headings_in_a_tracklist_are_not_tracks() {
        let q = Query::new("Aero", "Side A");
        let r = release(&json!([{"type_": "heading", "title": "Side A"}]), "Aero");
        assert_eq!(score_release(&q, &r).confidence, 0.0);
    }

    #[test]
    fn the_title_decides_before_the_length() {
        let q = Query::new("Datassette/Datashat", "Die Autos (2014)").with_seconds(Some(299.0));
        let r = json!({"artists": [{"name": "Datassette"}], "tracklist": [
            {"type_": "track", "position": "80", "title": "Packing Peanuts (2016)",
             "duration": "4:59", "artists": [{"name": "Datassette"}]},
            {"type_": "track", "position": "12", "title": "Die Autos",
             "duration": "6:10", "artists": [{"name": "Datashat"}]}]});
        assert_eq!(score_release(&q, &r).position, "12");
    }

    #[test]
    fn the_plain_title_beats_an_instrumental_of_the_right_length() {
        let r = release(
            &json!([{"position": "1", "title": "Try Again", "duration": "4:04"},
                   {"position": "4", "title": "Try Again (Instrumental)", "duration": "4:43"}]),
            "Aaliyah",
        );
        let q = Query::new("Aaliyah", "Try Again").with_seconds(Some(284.0));
        assert_eq!(score_release(&q, &r).position, "1");
        let q = Query::new("Aaliyah", "Try Again (Instrumental)").with_seconds(Some(284.0));
        assert_eq!(score_release(&q, &r).position, "4", "asked for by name");
    }

    #[test]
    fn an_instrumental_alone_still_matches() {
        let r = release(
            &json!([{"position": "4", "title": "Try Again (Instrumental)", "duration": "4:43"}]),
            "Aaliyah",
        );
        let q = Query::new("Aaliyah", "Try Again").with_seconds(Some(284.0));
        assert_eq!(score_release(&q, &r).position, "4");
    }

    #[test]
    fn the_track_the_user_picks_is_scored_whatever_its_title() {
        let r = release(
            &json!([{"position": "A1", "title": "Straight", "duration": "6:10"},
                   {"position": "A2", "title": "Come Again", "duration": "6:43"}]),
            "Aero",
        );
        let q = Query::new("Aero", "Come Again");
        let picked = score_track_at(&q, &r, "A1");
        assert_eq!(picked.position, "A1");
        assert_eq!(picked.track_title, "Straight");
        assert_eq!(score_track_at(&q, &r, "B9"), ReleaseMatch::default());
    }

    #[test]
    fn no_close_title_is_no_match() {
        let q = Query::new("Datassette", "Die Autos").with_seconds(Some(299.0));
        let r = release(
            &json!([{"position": "1", "title": "Packing Peanuts", "duration": "4:59"}]),
            "Datassette",
        );
        let m = score_release(&q, &r);
        assert!(m.position.is_empty() && !m.accepted());
    }

    #[test]
    fn the_artists_own_release_ranks_above_a_compilation() {
        let q = Query::new("Aero", "Come Again");
        let results = [
            json!({"id": 1, "title": "Various - Techno Hits 2024"}),
            json!({"id": 2, "title": "Aero - Straight From The Shoulder EP"}),
        ];
        assert_eq!(ids(&rank_candidates(&q, &results, Region::Europe)), [2, 1]);
    }

    #[test]
    fn among_equal_pressings_the_digital_one_ranks_first() {
        let q = Query::new("Aero", "Come Again");
        let results = [
            json!({"id": 1, "title": "Aero - EP", "format": ["Vinyl", "12\""]}),
            json!({"id": 2, "title": "Aero - EP", "format": ["CD"]}),
            json!({"id": 3, "title": "Aero - EP", "format": ["File", "MP3"]}),
        ];
        assert_eq!(
            ids(&rank_candidates(&q, &results, Region::Europe)),
            [3, 2, 1]
        );
    }

    #[test]
    fn a_better_match_still_beats_a_digital_one() {
        let q = Query::new("Aero", "Come Again");
        let results = [
            json!({"id": 1, "title": "Aero - EP", "format": ["Vinyl"]}),
            json!({"id": 2, "title": "Someone Else - EP", "format": ["File"]}),
        ];
        assert_eq!(ids(&rank_candidates(&q, &results, Region::Europe))[0], 1);
    }

    #[test]
    fn within_a_format_the_preferred_region_wins_then_worldwide() {
        let q = Query::new("Aero", "Come Again");
        let results = [
            json!({"id": 1, "title": "Aero - EP", "format": ["CD"], "country": "US"}),
            json!({"id": 2, "title": "Aero - EP", "format": ["CD"], "country": "Worldwide"}),
            json!({"id": 3, "title": "Aero - EP", "format": ["CD"], "country": "Germany"}),
        ];
        let order = |r| ids(&rank_candidates(&q, &results, r));
        assert_eq!(order(Region::Europe), [3, 2, 1]);
        assert_eq!(order(Region::NorthAmerica), [1, 2, 3]);
        assert_eq!(order(Region::Any), [1, 2, 3]);
    }

    #[test]
    fn the_original_year_is_the_earliest_on_the_same_master() {
        let results = [
            json!({"id": 1, "master_id": 9, "year": "2016"}),
            json!({"id": 2, "master_id": 9, "year": "1994"}),
            json!({"id": 3, "master_id": 7, "year": "1980"}),
            json!({"id": 4, "master_id": 9, "year": ""}),
        ];
        assert_eq!(original_year(Some(2016), Some(9), &results), Some(1994));
        assert_eq!(original_year(Some(2016), None, &results), Some(2016));
        assert_eq!(original_year(None, None, &[]), None);
    }
}

use std::collections::HashSet;

use serde_json::{Value, json};

use super::*;

/// Fixed answers: `search` returns items for queries containing a word (or all).
#[derive(Default)]
struct Fake {
    items: Vec<(&'static str, Value)>,
    asked: Vec<String>,
    track: Value,
    album: Value,
}

impl SpotifyCatalog for Fake {
    fn search(&mut self, q: &str) -> Result<Value, SpotifyError> {
        self.asked.push(q.to_owned());
        let hits: Vec<Value> = self
            .items
            .iter()
            .filter(|(word, _)| word.is_empty() || q.to_lowercase().contains(word))
            .map(|(_, item)| item.clone())
            .collect();
        Ok(json!({"tracks": {"items": hits}}))
    }
    fn track(&mut self, _: &str) -> Result<Value, SpotifyError> {
        self.asked.push("track".into());
        Ok(self.track.clone())
    }
    fn album(&mut self, _: &str) -> Result<Value, SpotifyError> {
        self.asked.push("album".into());
        Ok(self.album.clone())
    }
}

fn item(id: &str, name: &str, artists: &[&str], ms: u64) -> Value {
    let artists: Vec<Value> = artists.iter().map(|a| json!({ "name": a })).collect();
    json!({"uri": format!("spotify:track:{id}"), "name": name, "duration_ms": ms, "artists": artists})
}

fn none() -> HashSet<String> {
    HashSet::new()
}

#[test]
fn the_sure_match_wins_over_the_first() {
    let mut fake = Fake {
        items: vec![
            ("", item("0", "Mommy (Radio Edit)", &["BRN"], 200_000)),
            ("", item("1", "Mommy", &["BRN"], 492_000)),
        ],
        ..Fake::default()
    };
    let found = search_track(&mut fake, "BRN", "Mommy (Original Mix)", 492.0, "", &none())
        .unwrap()
        .unwrap();
    assert_eq!(found.uri, "spotify:track:1");
    assert!(found.sure);
}

#[test]
fn nothing_found_is_none() {
    let mut fake = Fake::default();
    assert_eq!(
        search_track(&mut fake, "A", "T", 100.0, "", &none()),
        Ok(None)
    );
}

#[test]
fn an_artist_named_in_the_title_is_searched_when_the_credit_is_wrong() {
    let asbestos = item(
        "asb",
        "Asbestos - Sleeparchive Remix",
        &["Regis", "Sleeparchive"],
        347_000,
    );
    let mut fake = Fake {
        items: vec![("regis", asbestos)],
        ..Fake::default()
    };
    let title = "Regis - Asbestos (Sleeparchive Remix)";
    let found = search_track(&mut fake, "Piotr Blacha", title, 349.0, "", &none())
        .unwrap()
        .unwrap();
    assert!(found.sure && found.uri == "spotify:track:asb");
    assert!(fake.asked.len() <= MAX_QUERIES);
}

#[test]
fn another_song_is_not_found_rather_than_offered() {
    let stranger = item("x", "New Vision/Beatrice", &["Coconut Dalí"], 363_000);
    let mut fake = Fake {
        items: vec![("", stranger)],
        ..Fake::default()
    };
    let got = search_track(
        &mut fake,
        "Beatrice M./Jan Loup",
        "Shallow",
        240.0,
        "",
        &none(),
    );
    assert_eq!(got, Ok(None));
}

#[test]
fn a_tracks_details_come_with_isrc_and_the_label_from_the_p_line() {
    let mut fake = Fake {
        items: vec![("", item("0", "Mommy", &["BRN"], 492_000))],
        track: json!({"track_number": 2, "external_ids": {"isrc": "GBKPL2100123"},
            "album": {"id": "alb", "name": "Mommy EP", "release_date": "2021-03-05"}}),
        album: json!({"copyrights": [{"text": "© 2021 X", "type": "C"},
                                     {"text": "℗ 2021 Typeless", "type": "P"}]}),
        ..Fake::default()
    };
    let got = lookup_track(&mut fake, "BRN", "Mommy", 492.0, &none()).unwrap();
    let want = TrackDetails {
        spotify_id: "0".into(),
        artist: "BRN".into(),
        title: "Mommy".into(),
        album: "Mommy EP".into(),
        release_date: "2021-03-05".into(),
        track_number: Some(2),
        duration_s: 492.0,
        label: "Typeless".into(),
        isrc: "GBKPL2100123".into(),
        sure: true,
        ..TrackDetails::default()
    };
    assert_eq!(got, Some(want));
    assert_eq!(fake.asked.len(), 3, "one search, the track, the album");
}

#[test]
fn a_long_wait_means_the_quota_is_used_up() {
    let wait = |s| SpotifyError::Failed {
        status: 429,
        message: String::new(),
        retry_after_s: s,
    };
    assert!(wait(85_560.0).quota_used_up());
    assert!(!wait(12.0).quota_used_up());
    assert!(!SpotifyError::Stopped.quota_used_up());
}

#[test]
fn searches_try_each_likely_artist() {
    let q = queries(
        "A, B",
        "Song (Extended Mix)",
        "/music/C - Song.mp3",
        &none(),
    );
    assert_eq!(
        q,
        [
            "track:\"song\" artist:\"A\"",
            "track:\"song\" artist:\"B\"",
            "track:\"song\" artist:\"C\"",
            "A song",
            "B song"
        ]
    );
    assert_eq!(queries("", "", "", &none()), ["track:\"\""]);
}

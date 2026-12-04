use std::sync::atomic::AtomicUsize;

use super::*;
use crate::retag::client::{Request, Response};
use crate::retag::limiter::FakeClock;
use crate::retag::store::Tried;

/// Answers by address, and counts the requests.
struct Router {
    answer: fn(&Request) -> Response,
    sent: AtomicUsize,
}

impl Transport for Router {
    fn send(&self, request: &Request) -> Result<Response, String> {
        self.sent.fetch_add(1, Ordering::Relaxed);
        Ok((self.answer)(request))
    }
}

fn answer(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body: body.to_owned(),
    }
}

fn nothing_anywhere(r: &Request) -> Response {
    if r.url.contains("accounts.spotify.com") {
        answer(200, r#"{"access_token": "T"}"#)
    } else if r.url.contains("api.spotify.com") {
        answer(200, r#"{"tracks": {"items": []}}"#)
    } else {
        answer(200, r#"{"results": []}"#)
    }
}

fn refused(_: &Request) -> Response {
    answer(401, "")
}

/// The database knows nothing; the catalogue knows "Artist — Song" for sure.
fn catalogue_knows(r: &Request) -> Response {
    let url = r.url.as_str();
    if url.contains("accounts.spotify.com") {
        answer(200, r#"{"access_token": "T"}"#)
    } else if url.contains("/search?") && url.contains("spotify") {
        answer(
            200,
            r#"{"tracks": {"items": [{"uri": "spotify:track:abc", "name": "Song",
                "duration_ms": 300000, "artists": [{"name": "Artist"}]}]}}"#,
        )
    } else if url.contains("/tracks/abc") {
        answer(
            200,
            r#"{"album": {"id": "al", "name": "Album", "release_date": "2001-02-03"},
                "track_number": 2, "external_ids": {"isrc": "GB123"}}"#,
        )
    } else if url.contains("/albums/al") {
        answer(200, r#"{"label": "Warp Records", "copyrights": []}"#)
    } else {
        answer(200, r#"{"results": []}"#)
    }
}

fn quota_gone(r: &Request) -> Response {
    if r.url.contains("accounts.spotify.com") {
        answer(200, r#"{"access_token": "T"}"#)
    } else if r.url.contains("api.spotify.com") {
        Response {
            status: 429,
            headers: vec![("Retry-After".into(), "85560".into())],
            body: String::new(),
        }
    } else {
        answer(200, r#"{"results": []}"#)
    }
}

fn setup(answer: fn(&Request) -> Response, spotify: bool) -> (Setup, Arc<Router>) {
    let router = Arc::new(Router {
        answer,
        sent: AtomicUsize::new(0),
    });
    let setup = Setup {
        token: String::new(),
        exact: false,
        region: Region::Europe,
        spotify_key: spotify.then(|| ("id".to_owned(), "secret".to_owned())),
        spotify_again: false,
        user_agent: "Fades/test".into(),
        known: HashSet::new(),
        spotify_rows: HashMap::new(),
        transport: router.clone(),
        clock: Arc::new(FakeClock::default()),
    };
    (setup, router)
}

fn todo(n: usize) -> Vec<(i64, Query)> {
    (0..n)
        .map(|i| {
            let query = Query::new("Artist", "Song").with_seconds(Some(300.0));
            (i64::try_from(i).unwrap() + 1, query)
        })
        .collect()
}

fn events(todo: Vec<(i64, Query)>, setup: Setup) -> Vec<Event> {
    let (tx, rx) = mpsc::channel();
    run(todo, setup, Arc::default(), tx);
    rx.into_iter().collect()
}

fn finished(events: &[Event]) -> Outcome {
    match events.last() {
        Some(Event::Finished(outcome)) => outcome.clone(),
        other => panic!("ends with {other:?}"),
    }
}

#[test]
fn every_answer_is_sent_as_it_comes() {
    let (setup, _router) = setup(nothing_anywhere, false);
    let events = events(todo(6), setup);
    let looked = events
        .iter()
        .filter(|e| matches!(e, Event::Looked(s) if s.answer == Answer::NotFound))
        .count();
    assert_eq!(looked, 6);
    assert_eq!(finished(&events).answers[&Answer::NotFound], 6);
    assert!(events.contains(&Event::Progress {
        done: 6,
        total: 6,
        what: String::new()
    }));
}

#[test]
fn failures_in_a_row_stop_the_run() {
    let (setup, _router) = setup(refused, false);
    let events = events(todo(30), setup);
    let looked = events
        .iter()
        .filter(|e| matches!(e, Event::Looked(_)))
        .count();
    assert!((MAX_ERRORS_IN_A_ROW..30).contains(&looked), "{looked}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Failed(m) if m.contains("keep failing")))
    );
    assert!(finished(&events).stopped);
}

#[test]
fn the_catalogue_is_asked_about_what_the_database_missed() {
    let (setup, _router) = setup(catalogue_knows, true);
    let events = events(todo(2), setup);
    let found: Vec<&TrackDetails> = events
        .iter()
        .filter_map(|e| match e {
            Event::Spotify {
                details: Some(d), ..
            } => Some(&**d),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 2);
    assert!(found[0].sure, "{:?}", found[0]);
    assert_eq!(
        (found[0].label.as_str(), found[0].release_date.as_str()),
        ("Warp Records", "2001-02-03")
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Settled(_))),
        "not found is not a review"
    );
}

#[test]
fn without_a_key_the_catalogue_is_left_alone() {
    let (setup, router) = setup(catalogue_knows, false);
    let events = events(todo(1), setup);
    assert!(!events.iter().any(|e| matches!(e, Event::Spotify { .. })));
    assert!(router.sent.load(Ordering::Relaxed) >= 1);
}

#[test]
fn a_used_up_quota_leaves_the_rest_for_the_next_run() {
    let (setup, _router) = setup(quota_gone, true);
    let outcome = finished(&events(todo(6), setup));
    assert!(outcome.spotify_left >= 1, "{outcome:?}");
    assert!(!outcome.stopped);
}

#[test]
fn tracks_tried_before_are_not_asked_again() {
    let (mut setup, _router) = setup(catalogue_knows, true);
    setup.spotify_rows.insert(
        1,
        SpotifyRow {
            track_id: 1,
            tried: Tried::NoMatch,
            details: None,
            tried_at: 0.0,
        },
    );
    let events = events(todo(1), setup);
    assert!(!events.iter().any(|e| matches!(e, Event::Spotify { .. })));
}

#[test]
fn a_sure_match_with_a_date_or_label_settles_a_review() {
    let sure = TrackDetails {
        label: "Warp".into(),
        sure: true,
        ..TrackDetails::default()
    };
    assert!(settles_after(
        &Asked::Found(Some(Box::new(sure.clone()))),
        None
    ));
    let guess = TrackDetails {
        sure: false,
        ..sure.clone()
    };
    assert!(!settles_after(&Asked::Found(Some(Box::new(guess))), None));
    let before = SpotifyRow {
        track_id: 1,
        tried: Tried::Ok,
        details: Some(sure),
        tried_at: 0.0,
    };
    assert!(
        settles_after(&Asked::Found(None), Some(&before)),
        "kept from before"
    );
    assert!(settles_after(&Asked::No, Some(&before)));
    assert!(!settles_after(&Asked::Failed, None));
}

#[test]
fn stop_ends_the_run_quietly() {
    let (setup, _router) = setup(nothing_anywhere, true);
    let (tx, rx) = mpsc::channel();
    run(todo(8), setup, Arc::new(AtomicBool::new(true)), tx);
    let events: Vec<Event> = rx.into_iter().collect();
    assert!(!events.iter().any(|e| matches!(e, Event::Looked(_))));
    assert!(finished(&events).stopped);
}

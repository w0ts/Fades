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

fn nothing_anywhere(_: &Request) -> Response {
    answer(200, r#"{"results": []}"#)
}

fn refused(_: &Request) -> Response {
    answer(401, "")
}

/// A catalogue that knows every track for sure, or says its allowance is gone.
struct Fake {
    used_up: bool,
}

impl TrackCatalogue for Fake {
    fn name(&self) -> String {
        "Elsewhere".into()
    }
    fn ready(&self) -> bool {
        true
    }
    fn per_run(&self) -> usize {
        100
    }
    fn session(&self, _: RunContext) -> Box<dyn CatalogueSession> {
        Box::new(FakeSession(self.used_up))
    }
}

struct FakeSession(bool);

impl CatalogueSession for FakeSession {
    fn find(
        &self,
        query: &Query,
        _: &HashSet<String>,
    ) -> Result<Option<TrackDetails>, CatalogueError> {
        if self.0 {
            return Err(CatalogueError::UsedUp("allowance used up".into()));
        }
        Ok(Some(TrackDetails {
            id: "abc".into(),
            artist: query.artist.clone(),
            title: query.title.clone(),
            release_date: "2001-02-03".into(),
            label: "Warp Records".into(),
            sure: true,
            ..TrackDetails::default()
        }))
    }
}

fn catalogue(used_up: bool) -> Arc<dyn TrackCatalogue> {
    Arc::new(Fake { used_up })
}

fn setup(
    answer: fn(&Request) -> Response,
    catalogue: Option<Arc<dyn TrackCatalogue>>,
) -> (Setup, Arc<Router>) {
    let router = Arc::new(Router {
        answer,
        sent: AtomicUsize::new(0),
    });
    let setup = Setup {
        token: String::new(),
        exact: false,
        region: Region::Europe,
        catalogue,
        catalogue_again: false,
        user_agent: "Fades/test".into(),
        known: HashSet::new(),
        catalogue_rows: HashMap::new(),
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

/// One album: its search by title finds release 7, which holds its three songs.
fn one_album(request: &Request) -> Response {
    if request.url.contains("/releases/7") {
        return answer(
            200,
            r#"{"id": 7, "title": "Shoulder", "year": 2019, "artists": [{"name": "Artist"}],
                "tracklist": [{"position": "A1", "title": "One"},
                              {"position": "A2", "title": "Two"},
                              {"position": "B1", "title": "Three"}]}"#,
        );
    }
    if request.url.contains("release_title=Shoulder") {
        return answer(
            200,
            r#"{"results": [{"id": 7, "title": "Artist - Shoulder", "year": "2019"}]}"#,
        );
    }
    answer(200, r#"{"results": []}"#)
}

#[test]
fn an_album_folder_is_settled_by_one_release() {
    let (setup, router) = setup(one_album, None);
    let album = ["One", "Two", "Three"].iter().zip(1..).map(|(title, id)| {
        let query = Query::new("Artist", title)
            .with_album("Shoulder")
            .with_folder("/Music/Shoulder");
        (id, query)
    });
    let events = events(album.collect(), setup);
    assert_eq!(finished(&events).answers[&Answer::Matched], 3);
    assert_eq!(
        router.sent.load(Ordering::Relaxed),
        2,
        "one search, one release"
    );
}

#[test]
fn every_answer_is_sent_as_it_comes() {
    let (setup, _router) = setup(nothing_anywhere, None);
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
    let (setup, _router) = setup(refused, None);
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
    let (setup, _router) = setup(nothing_anywhere, Some(catalogue(false)));
    let events = events(todo(2), setup);
    let found: Vec<&TrackDetails> = events
        .iter()
        .filter_map(|e| match e {
            Event::Catalogue {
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
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Progress { what, .. } if what.starts_with("Elsewhere · "))),
        "the progress names the catalogue"
    );
}

#[test]
fn without_a_catalogue_the_database_alone_is_asked() {
    let (setup, router) = setup(nothing_anywhere, None);
    let events = events(todo(1), setup);
    assert!(!events.iter().any(|e| matches!(e, Event::Catalogue { .. })));
    assert!(router.sent.load(Ordering::Relaxed) >= 1);
}

#[test]
fn a_used_up_quota_leaves_the_rest_for_the_next_run() {
    let (setup, _router) = setup(nothing_anywhere, Some(catalogue(true)));
    let outcome = finished(&events(todo(6), setup));
    assert!(outcome.catalogue_left >= 1, "{outcome:?}");
    assert!(!outcome.stopped);
}

#[test]
fn tracks_tried_before_are_not_asked_again() {
    let (mut setup, _router) = setup(nothing_anywhere, Some(catalogue(false)));
    setup.catalogue_rows.insert(
        1,
        CatalogueRow {
            track_id: 1,
            tried: Tried::NoMatch,
            details: None,
            tried_at: 0.0,
        },
    );
    let events = events(todo(1), setup);
    assert!(!events.iter().any(|e| matches!(e, Event::Catalogue { .. })));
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
    let before = CatalogueRow {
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
    let (setup, _router) = setup(nothing_anywhere, Some(catalogue(false)));
    let (tx, rx) = mpsc::channel();
    run(todo(8), setup, Arc::new(AtomicBool::new(true)), tx);
    let events: Vec<Event> = rx.into_iter().collect();
    assert!(!events.iter().any(|e| matches!(e, Event::Looked(_))));
    assert!(finished(&events).stopped);
}

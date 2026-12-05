//! A lookup run: the release database first, then the streaming catalogue for the
//! tracks the database could not settle.
//!
//! Several threads, one allowance: every thread draws on the same [`Limiter`], so
//! the allowance is used to the full while each waits on the network, and never
//! exceeded. Each answer is sent as it comes ([`Event`]) and the caller keeps it, so
//! a stopped run loses nothing and the next one carries on. Five failed lookups in a
//! row stop the run: the service is down, the network gone or the token revoked.
//!
//! The catalogue is asked about at most [`SPOTIFY_TRACKS_PER_RUN`] tracks a run, at
//! [`SPOTIFY_REQUESTS_PER_MIN`]; a 429 asking for more than
//! [`super::spotify::QUOTA_STOP_S`] means the quota is used up, and the rest of the
//! run leaves the catalogue alone. A doubtful track the catalogue is sure of leaves
//! the review ([`Answer::Spotify`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use super::client::{DiscogsClient, Transport};
use super::limiter::{Clock, Limiter};
use super::lookup::{Status, lookup};
use super::regions::Region;
use super::release::Query;
use super::sources::SpotifyInfo;
use super::spotify::{SpotifyError, TrackDetails, lookup_track};
use super::spotify_client::{Shared, SpotifyClient, TokenCache};
use super::store::{Answer, SpotifyRow, Stored, should_ask_spotify, spotify_settles};

/// Lookups in flight at once; the limiter, not this, sets the pace.
pub const THREADS: usize = 4;
/// Failed lookups in a row after which the run gives up.
pub const MAX_ERRORS_IN_A_ROW: usize = 5;
pub const SPOTIFY_REQUESTS_PER_MIN: u32 = 100;
pub const SPOTIFY_WAIT_429_S: f64 = 60.0;
/// Tracks one run asks the catalogue about; the rest wait for the next run.
pub const SPOTIFY_TRACKS_PER_RUN: usize = 100;

/// What a run tells its caller, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// `what`: "Artist — Title", or "" when the run is through.
    Progress {
        done: usize,
        total: usize,
        what: String,
    },
    /// A database answer, to keep.
    Looked(Box<Stored>),
    /// What the catalogue's search found (`None`: nothing), to keep.
    Spotify {
        track_id: i64,
        details: Option<Box<TrackDetails>>,
    },
    /// The catalogue settled a doubtful track: its answer becomes
    /// [`Answer::Spotify`].
    Settled(i64),
    /// Something the user should read.
    Failed(String),
    Finished(Outcome),
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    pub answers: HashMap<Answer, usize>,
    /// Tracks the catalogue still owes an answer (limit or quota).
    pub spotify_left: usize,
    pub stopped: bool,
}

/// What a run needs besides its tracks.
#[derive(Clone)]
pub struct Setup {
    pub token: String,
    pub exact: bool,
    pub region: Region,
    /// The developer app's client id and secret, when set.
    pub spotify_key: Option<(String, String)>,
    /// The user asked for these tracks again: the search retries its misses too.
    pub spotify_again: bool,
    pub user_agent: String,
    /// Artist keys known to stand alone ([`super::credits::known_artists`]).
    pub known: HashSet<String>,
    /// The catalogue's answers when the run starts.
    pub spotify_rows: HashMap<i64, SpotifyRow>,
    pub transport: Arc<dyn Transport>,
    pub clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("exact", &self.exact)
            .field("region", &self.region)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn label(q: &Query) -> String {
    format!("{} — {}", q.artist, q.title)
}

/// What the catalogue was asked, for one track.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    /// Not asked: nothing to find, tried before, or no allowance left.
    No,
    Found(Option<Box<TrackDetails>>),
    /// The request failed; what was found before stays.
    Failed,
}

/// Whether the catalogue settles a doubtful track after `asked`: a sure match that
/// gives a label or a date, this run's or (when this run found nothing new) the
/// one kept before.
pub fn settles_after(asked: &Asked, before: Option<&SpotifyRow>) -> bool {
    match asked {
        Asked::Found(Some(details)) => {
            SpotifyInfo::from_details(details).is_some_and(|i| i.settles())
        }
        Asked::Found(None) | Asked::No | Asked::Failed => spotify_settles(before),
    }
}

struct Run {
    setup: Setup,
    stop: Arc<AtomicBool>,
    events: Sender<Event>,
}

impl Run {
    fn send(&self, event: Event) {
        // The caller gone (the window closed): nothing to tell, the run stops.
        if self.events.send(event).is_err() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Run the lookups of `todo` and report through `events`; returns when the run
/// is through or stopped.
pub fn run(todo: Vec<(i64, Query)>, setup: Setup, stop: Arc<AtomicBool>, events: Sender<Event>) {
    let run = Run {
        setup,
        stop,
        events,
    };
    let total = todo.len();
    let mut outcome = Outcome::default();
    let (unsettled, done) = discogs_phase(&run, todo, &mut outcome);
    if run.setup.spotify_key.is_some() && !unsettled.is_empty() && !run.stopped() {
        spotify_phase(&run, unsettled, &mut outcome);
    }
    outcome.stopped = run.stopped();
    run.send(Event::Progress {
        done,
        total,
        what: String::new(),
    });
    run.send(Event::Finished(outcome));
}

type Unsettled = Vec<(i64, Query, Status)>;

fn discogs_phase(run: &Run, todo: Vec<(i64, Query)>, outcome: &mut Outcome) -> (Unsettled, usize) {
    let total = todo.len();
    let setup = &run.setup;
    let limiter = Arc::new(Limiter::new(
        DiscogsClient::per_minute_for(&setup.token),
        Arc::clone(&setup.clock),
    ));
    let queue = Mutex::new(VecDeque::from(todo));
    let (tx, rx) = mpsc::channel();
    let mut unsettled = Vec::new();
    let mut done = 0;
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            let tx = tx.clone();
            let (queue, limiter) = (&queue, Arc::clone(&limiter));
            scope.spawn(move || {
                let mut client = DiscogsClient::new(
                    &setup.token,
                    &setup.user_agent,
                    Arc::clone(&setup.transport),
                    limiter,
                    Arc::clone(&run.stop),
                );
                while !run.stopped() {
                    let Some((id, query)) = lock(queue).pop_front() else {
                        break;
                    };
                    let found = lookup(&mut client, &query, setup.exact, setup.region).ok();
                    if tx.send((id, query, found)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut errors_in_a_row = 0;
        let mut gave_up = false;
        for (id, query, found) in rx {
            // After giving up, answers already on their way are dropped, not
            // saved: those tracks are tried again by the next run.
            let Some(found) = found.filter(|_| !gave_up) else {
                continue; // stopped while waiting its turn
            };
            done += 1;
            let stored = Stored::from_lookup(id, &found, super::store::now());
            *outcome.answers.entry(stored.answer).or_insert(0) += 1;
            run.send(Event::Looked(Box::new(stored)));
            run.send(Event::Progress {
                done,
                total,
                what: label(&query),
            });
            if matches!(found.status, Status::Review | Status::NotFound) {
                unsettled.push((id, query, found.status));
            }
            if found.status != Status::Error {
                errors_in_a_row = 0;
                continue;
            }
            errors_in_a_row += 1;
            if errors_in_a_row >= MAX_ERRORS_IN_A_ROW && !run.stopped() {
                run.send(Event::Failed(format!(
                    "Discogs lookups keep failing ({}); stopped.",
                    found.error
                )));
                run.stop.store(true, Ordering::Relaxed);
                gave_up = true;
            }
        }
    });
    (unsettled, done)
}

/// The catalogue's side of a run, shared by its threads.
struct Catalogue<'a> {
    run: &'a Run,
    shared: Shared,
    /// Set when the quota is used up: every thread stops asking.
    off: AtomicBool,
    asked: AtomicUsize,
    left: AtomicUsize,
}

impl Catalogue<'_> {
    fn ask(&self, id: i64, query: &Query) -> Asked {
        let setup = &self.run.setup;
        if !should_ask_spotify(setup.spotify_rows.get(&id), setup.spotify_again) {
            return Asked::No;
        }
        let over = self.off.load(Ordering::Relaxed)
            || self.asked.fetch_add(1, Ordering::Relaxed) >= SPOTIFY_TRACKS_PER_RUN;
        if over {
            self.left.fetch_add(1, Ordering::Relaxed);
            return Asked::No;
        }
        let Some((client_id, secret)) = &setup.spotify_key else {
            return Asked::No;
        };
        let mut client = SpotifyClient::new(client_id, secret, self.shared.clone());
        let seconds = query.seconds.unwrap_or(0.0);
        match lookup_track(
            &mut client,
            &query.artist,
            &query.title,
            seconds,
            &setup.known,
        ) {
            Ok(details) => Asked::Found(details.map(Box::new)),
            Err(SpotifyError::Stopped) => Asked::Failed,
            Err(e @ SpotifyError::Failed { .. }) => {
                self.failed(&e);
                Asked::Failed
            }
        }
    }

    fn failed(&self, e: &SpotifyError) {
        let SpotifyError::Failed {
            status: 429,
            retry_after_s,
            ..
        } = e
        else {
            return;
        };
        let wait = if *retry_after_s > 0.0 {
            *retry_after_s
        } else {
            SPOTIFY_WAIT_429_S
        };
        if e.quota_used_up() {
            self.off.store(true, Ordering::Relaxed);
        } else if let Some(pacer) = &self.shared.pacer {
            pacer.pause(wait);
        }
    }
}

fn spotify_phase(run: &Run, unsettled: Unsettled, outcome: &mut Outcome) {
    let setup = &run.setup;
    let total = unsettled.len();
    let catalogue = Catalogue {
        run,
        shared: Shared {
            user_agent: setup.user_agent.clone(),
            transport: Arc::clone(&setup.transport),
            clock: Arc::clone(&setup.clock),
            token: TokenCache::default(),
            pacer: Some(Arc::new(Limiter::new(
                SPOTIFY_REQUESTS_PER_MIN,
                Arc::clone(&setup.clock),
            ))),
            stop: Arc::clone(&run.stop),
        },
        off: AtomicBool::new(false),
        asked: AtomicUsize::new(0),
        left: AtomicUsize::new(0),
    };
    let queue = Mutex::new(VecDeque::from(unsettled));
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            let tx = tx.clone();
            let (queue, catalogue) = (&queue, &catalogue);
            scope.spawn(move || {
                while !run.stopped() {
                    let Some((id, query, status)) = lock(queue).pop_front() else {
                        break;
                    };
                    let asked = catalogue.ask(id, &query);
                    if tx.send((id, query, status, asked)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (done, (id, query, status, asked)) in rx.into_iter().enumerate() {
            if let Asked::Found(details) = &asked {
                run.send(Event::Spotify {
                    track_id: id,
                    details: details.clone(),
                });
            }
            if status == Status::Review && settles_after(&asked, setup.spotify_rows.get(&id)) {
                run.send(Event::Settled(id));
                let review = outcome.answers.entry(Answer::Review).or_insert(0);
                *review = review.saturating_sub(1);
                *outcome.answers.entry(Answer::Spotify).or_insert(0) += 1;
            }
            run.send(Event::Progress {
                done: done + 1,
                total,
                what: format!("Spotify · {}", label(&query)),
            });
        }
    });
    outcome.spotify_left = catalogue.left.load(Ordering::Relaxed);
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

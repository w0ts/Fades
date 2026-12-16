//! A lookup run: the release database first, then the add-on's catalogue
//! ([`super::catalogue`]), when there is one, for the tracks the database could
//! not settle.
//!
//! Several threads, one allowance: every thread draws on the same [`Limiter`], so
//! the allowance is used to the full while each waits on the network, and never
//! exceeded. Each answer is sent as it comes ([`Event`]) and the caller keeps it, so
//! a stopped run loses nothing and the next one carries on. Five failed lookups in a
//! row stop the run: the service is down, the network gone or the token revoked.
//!
//! The catalogue is asked about at most its [`TrackCatalogue::per_run`] tracks a
//! run, at its own pace; once it says its allowance is used up
//! ([`CatalogueError::UsedUp`]), the rest of the run leaves it alone. A doubtful
//! track the catalogue is sure of leaves the review ([`Answer::Catalogue`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use super::albums::{AlbumFolder, album_folders, look_up_album, with_album_first};
use super::catalogue::{
    CatalogueError, CatalogueSession, RunContext, TrackCatalogue, TrackDetails,
};
use super::client::{DiscogsClient, Transport};
use super::discogs::Candidate;
use super::limiter::{Clock, Limiter};
use super::lookup::{Lookup, Status, lookup};
use super::regions::Region;
use super::release::Query;
use super::sources::CatalogueInfo;
use super::store::{Answer, CatalogueRow, Stored, catalogue_settles, should_ask_catalogue};

/// Lookups in flight at once; the limiter, not this, sets the pace.
pub const THREADS: usize = 4;
/// Failed lookups in a row after which the run gives up.
pub const MAX_ERRORS_IN_A_ROW: usize = 5;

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
    Catalogue {
        track_id: i64,
        details: Option<Box<TrackDetails>>,
    },
    /// The catalogue settled a doubtful track: its answer becomes
    /// [`Answer::Catalogue`].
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
    pub catalogue_left: usize,
    pub stopped: bool,
}

/// What a run needs besides its tracks.
#[derive(Clone)]
pub struct Setup {
    pub token: String,
    pub exact: bool,
    pub region: Region,
    /// The add-on's catalogue, when there is one and it is ready.
    pub catalogue: Option<Arc<dyn TrackCatalogue>>,
    /// The user asked for these tracks again: the catalogue retries its misses too.
    pub catalogue_again: bool,
    pub user_agent: String,
    /// Artist keys known to stand alone ([`super::credits::known_artists`]).
    pub known: HashSet<String>,
    /// The catalogue's answers when the run starts.
    pub catalogue_rows: HashMap<i64, CatalogueRow>,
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
pub fn settles_after(asked: &Asked, before: Option<&CatalogueRow>) -> bool {
    match asked {
        Asked::Found(Some(details)) => {
            CatalogueInfo::from_details(details).is_some_and(|i| i.settles())
        }
        Asked::Found(None) | Asked::No | Asked::Failed => catalogue_settles(before),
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
    if let Some(catalogue) = run.setup.catalogue.clone()
        && !unsettled.is_empty()
        && !run.stopped()
    {
        catalogue_phase(&run, &*catalogue, unsettled, &mut outcome);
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

/// What a thread of the database phase takes next: an album folder, or one
/// file (with its folder's release, to offer first, when it is a file the
/// album's release did not hold).
enum Work {
    Album(AlbumFolder),
    Track(i64, Box<Query>, Option<Candidate>),
}

/// The album folders first: what their releases do not hold joins the queue.
fn work_of(todo: Vec<(i64, Query)>) -> VecDeque<Work> {
    let (albums, alone) = album_folders(todo);
    albums
        .into_iter()
        .map(Work::Album)
        .chain(
            alone
                .into_iter()
                .map(|(id, q)| Work::Track(id, Box::new(q), None)),
        )
        .collect()
}

/// Does `work` with `client`: its answers go to `tx` (false: the caller is
/// gone), the files an album left join `queue`.
fn do_work(
    client: &mut DiscogsClient,
    setup: &Setup,
    work: Work,
    queue: &Mutex<VecDeque<Work>>,
    tx: &mpsc::Sender<(i64, Query, Option<Lookup>)>,
) -> bool {
    match work {
        Work::Track(id, query, album) => {
            let found = lookup(client, &query, setup.exact, setup.region)
                .ok()
                .map(|found| match &album {
                    Some(album) => with_album_first(found, album),
                    None => found,
                });
            tx.send((id, *query, found)).is_ok()
        }
        Work::Album(folder) => {
            let queries: HashMap<i64, Query> = folder.tracks.iter().cloned().collect();
            let Ok(got) = look_up_album(client, folder.clone(), setup.region) else {
                // Stopped or failed: its files are looked up one by one.
                let mut queue = lock(queue);
                queue.extend(
                    folder
                        .tracks
                        .into_iter()
                        .map(|(id, q)| Work::Track(id, Box::new(q), None)),
                );
                return true;
            };
            lock(queue).extend(
                got.left
                    .into_iter()
                    .map(|(id, q)| Work::Track(id, Box::new(q), got.release.clone())),
            );
            got.matched.into_iter().all(|(id, found)| {
                let query = queries.get(&id).cloned().unwrap_or_default();
                tx.send((id, query, Some(found))).is_ok()
            })
        }
    }
}

fn discogs_phase(run: &Run, todo: Vec<(i64, Query)>, outcome: &mut Outcome) -> (Unsettled, usize) {
    let total = todo.len();
    let setup = &run.setup;
    let limiter = Arc::new(Limiter::new(
        DiscogsClient::per_minute_for(&setup.token),
        Arc::clone(&setup.clock),
    ));
    let queue = Mutex::new(work_of(todo));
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
                    let Some(work) = lock(queue).pop_front() else {
                        break;
                    };
                    if !do_work(&mut client, setup, work, queue, &tx) {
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
    session: Box<dyn CatalogueSession>,
    per_run: usize,
    /// Set when its allowance is used up: every thread stops asking.
    off: AtomicBool,
    asked: AtomicUsize,
    left: AtomicUsize,
}

impl Catalogue<'_> {
    fn ask(&self, id: i64, query: &Query) -> Asked {
        let setup = &self.run.setup;
        if !should_ask_catalogue(setup.catalogue_rows.get(&id), setup.catalogue_again) {
            return Asked::No;
        }
        let over = self.off.load(Ordering::Relaxed)
            || self.asked.fetch_add(1, Ordering::Relaxed) >= self.per_run;
        if over {
            self.left.fetch_add(1, Ordering::Relaxed);
            return Asked::No;
        }
        match self.session.find(query, &setup.known) {
            Ok(details) => Asked::Found(details.map(Box::new)),
            Err(CatalogueError::UsedUp(_)) => {
                self.off.store(true, Ordering::Relaxed);
                self.left.fetch_add(1, Ordering::Relaxed);
                Asked::Failed
            }
            Err(CatalogueError::Stopped | CatalogueError::Failed(_)) => Asked::Failed,
        }
    }
}

fn catalogue_phase(
    run: &Run,
    source: &dyn TrackCatalogue,
    unsettled: Unsettled,
    outcome: &mut Outcome,
) {
    let setup = &run.setup;
    let total = unsettled.len();
    let name = source.name();
    let catalogue = Catalogue {
        run,
        session: source.session(RunContext {
            transport: Arc::clone(&setup.transport),
            clock: Arc::clone(&setup.clock),
            user_agent: setup.user_agent.clone(),
            stop: Arc::clone(&run.stop),
        }),
        per_run: source.per_run(),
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
                run.send(Event::Catalogue {
                    track_id: id,
                    details: details.clone(),
                });
            }
            if status == Status::Review && settles_after(&asked, setup.catalogue_rows.get(&id)) {
                run.send(Event::Settled(id));
                let review = outcome.answers.entry(Answer::Review).or_insert(0);
                *review = review.saturating_sub(1);
                *outcome.answers.entry(Answer::Catalogue).or_insert(0) += 1;
            }
            run.send(Event::Progress {
                done: done + 1,
                total,
                what: format!("{name} · {}", label(&query)),
            });
        }
    });
    outcome.catalogue_left = catalogue.left.load(Ordering::Relaxed);
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

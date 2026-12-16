//! The receiving side of an accepted offer (Fades Share): pulls what a person
//! shared into the read-only `remote_*` tables, then brings its audio over.
//! Both run on a worker thread of their own, never on the screen's.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::SystemTime;

use fades_library::Library;
use fades_wifisync::{
    Client, Fingerprint, Identity, Peer, Pins, Progress, ProgressFn, PullOptions, StopFlag,
};

use super::LibrarySource;
use super::rules::{self, Failure};

/// What the screen shows of the last pairing or pull.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Idle,
    /// Taking what the person with this name shared.
    Pulling(String),
    Done(Done),
    /// Bringing the audio of the kept playlists of the computer with this name.
    Fetching(String),
    Fetched(Fetched),
    Failed(Failure),
}

/// What an audio transfer brought, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fetched {
    pub name: String,
    pub received: usize,
    /// Tracks that turned out to be here already.
    pub skipped: usize,
    pub failed: Vec<fades_wifisync::Failed>,
    pub bytes: u64,
    pub attempts: u32,
    pub at: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Done {
    pub name: String,
    pub rows: usize,
    pub tracks: usize,
    pub attempts: u32,
    /// Seconds since the epoch, as the screen's "last pull".
    pub at: SystemTime,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TabletState {
    pub phase: Phase,
    pub progress: Option<Progress>,
    /// Rows stored so far per table, in this pull.
    pub rows: std::collections::BTreeMap<String, usize>,
    /// Counts the pulls that finished: the library list follows it.
    pub pulled: u64,
    /// How far the audio transfer is, while one runs.
    pub audio: Option<fades_wifisync::AudioProgress>,
    /// Counts the audio transfers that ended, whatever way: tracks may have
    /// been added to the library.
    pub fetched: u64,
    /// The tracks of the last audio transfer, file by file.
    pub transfers: crate::transfer_list::TransferList,
}

pub(crate) type Shared = Arc<Mutex<TabletState>>;

pub(super) fn lock(shared: &Shared) -> MutexGuard<'_, TabletState> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Everything a pairing or a pull needs, taken on the screen's thread.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub identity: Identity,
    /// The computers this device trusts (shared with the store).
    pub computers: Pins,
    /// This device's name, shown to the computer.
    pub name: String,
    pub library: LibrarySource,
    pub ios: bool,
    /// Which of `computers` are people that share playlists with this
    /// device (fingerprints, hex), not computers of its owner.
    pub givers: BTreeSet<String>,
    /// Set when this job takes an offer someone made (send and accept): the
    /// one-time token every connection presents first.
    pub token: Option<String>,
    /// This job is the last of the offer: when it ends, the sender is told
    /// how it went. (A job that fails always tells.)
    pub ends_offer: bool,
}

impl Job {
    /// A client for this job's connections: it presents the offer's token, if any.
    pub fn client(&self, stop: StopFlag) -> Client {
        let client = Client::new(
            self.identity.clone(),
            self.computers.clone(),
            &self.name,
            stop,
        );
        match &self.token {
            Some(token) => client.with_token(token),
            None => client,
        }
    }

    /// Whether the peer is a giver: someone who sent this device something.
    pub fn is_giver(&self, peer: &Fingerprint) -> bool {
        self.givers.contains(&peer.to_hex())
    }

    /// Tells the sender how the offer ended, when this job is what ends it.
    pub(super) fn tell_sender(&self, peer: &Peer, client: &Client, failure: Option<&str>) {
        let Some(token) = &self.token else {
            return;
        };
        let result = match failure {
            Some(why) => client.answer(peer, token, "failed", why),
            None if self.ends_offer => client.answer(peer, token, "done", ""),
            None => return,
        };
        if let Err(e) = result {
            log::debug!("wifi sync: the sender was not told: {e}");
        }
    }
}

/// Runs `f` on the library: a connection of its own, or the shared one (tests).
pub(super) fn with_library<T>(
    source: &LibrarySource,
    f: impl FnOnce(&mut Library) -> fades_wifisync::Result<T>,
) -> fades_wifisync::Result<T> {
    match source {
        LibrarySource::File(path) => f(&mut Library::open(path)?),
        LibrarySource::Shared(library) => {
            f(&mut library.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Tablet {
    shared: Shared,
    job: Option<(JoinHandle<()>, StopFlag)>,
}

impl Tablet {
    pub fn state(&self) -> TabletState {
        lock(&self.shared).clone()
    }

    /// Whether a pull or an audio copy is running.
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|(t, _)| !t.is_finished())
    }

    /// Cleans up a finished worker.
    pub fn tick(&mut self) {
        if let Some((thread, _)) = self.job.take_if(|job| job.0.is_finished()) {
            let _ = thread.join();
        }
    }

    /// Stops what runs and waits for it.
    pub fn shutdown(&mut self) {
        if let Some((thread, stop)) = self.job.take() {
            stop.stop();
            let _ = thread.join();
        }
    }

    /// Pulls what the peer shared (the job carries the offer's token).
    pub fn pull(&mut self, job: Job, peer: Peer) -> Result<(), String> {
        if self.busy() {
            return Err("A sync is running already.".to_owned());
        }
        let stop = StopFlag::new();
        let (shared, flag) = (Arc::clone(&self.shared), stop.clone());
        {
            let mut state = lock(&self.shared);
            state.progress = None;
            state.audio = None;
            state.transfers = crate::transfer_list::TransferList::default();
            state.rows.clear();
            state.phase = Phase::Pulling(String::new());
        }
        let thread = std::thread::Builder::new()
            .name("wifisync-pull".into())
            .spawn(move || run(&shared, &job, &peer, &flag))
            .map_err(|e| e.to_string())?;
        self.job = Some((thread, stop));
        Ok(())
    }

    /// Brings the audio of the planned tracks over from the peer.
    pub fn fetch(&mut self, job: super::fetch::FetchJob, peer: Peer) -> Result<(), String> {
        if self.busy() {
            return Err("A sync is running already.".to_owned());
        }
        let stop = StopFlag::new();
        let (shared, flag) = (Arc::clone(&self.shared), stop.clone());
        {
            let mut state = lock(&self.shared);
            state.audio = None;
            state.transfers = super::fetch::planned(&job.items);
            state.phase = Phase::Fetching(job.name.clone());
        }
        let thread = std::thread::Builder::new()
            .name("wifisync-audio".into())
            .spawn(move || super::fetch::run(&shared, &job, &peer, &flag))
            .map_err(|e| e.to_string())?;
        self.job = Some((thread, stop));
        Ok(())
    }
}

impl Drop for Tablet {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(shared: &Shared, job: &Job, peer: &Peer, stop: &StopFlag) {
    let client = job.client(stop.clone());
    let fail = |error: &fades_wifisync::Error| {
        log::warn!("wifi sync: {error}");
        let failure = rules::describe(error, job.ios);
        job.tell_sender(peer, &client, Some(&failure.message));
        lock(shared).phase = Phase::Failed(failure);
    };
    let name = job
        .computers
        .list()
        .into_iter()
        .find(|(f, _)| *f == peer.fingerprint)
        .map_or_default(|(_, n)| n);
    // What the peer is to this device (a computer, or a person who shares
    // playlists) is written with the first rows of the pull, so the library
    // never lists a giver as a computer.
    let giver = job.is_giver(&peer.fingerprint);
    let device = peer.fingerprint.to_hex();
    lock(shared).phase = Phase::Pulling(name.clone());
    let told = Arc::clone(shared);
    let options = PullOptions {
        // A pull cut in the middle (or the app closed) goes on from where it
        // stopped; a finished one starts over, as a full snapshot.
        resume_incomplete: true,
        giver,
        progress: ProgressFn::new(move |p| {
            let mut state = lock(&told);
            state.rows.insert(p.table.clone(), p.table_rows);
            state.progress = Some(p.clone());
        }),
        ..PullOptions::default()
    };
    let pulled = with_library(&job.library, |lib| {
        let report = client.pull(peer, lib, &options)?;
        // A person shared these playlists with their audio: all of them
        // are the ones to copy (the "Copy audio" button brings them).
        if giver {
            lib.remote_keep_all(&device)?;
        }
        Ok(report)
    });
    match pulled {
        Ok(report) => {
            job.tell_sender(peer, &client, None);
            let rows: usize = report.stored.values().sum();
            let tracks = report.stored.get("tracks").copied().unwrap_or(0);
            let mut state = lock(shared);
            state.pulled += 1;
            state.phase = Phase::Done(Done {
                name,
                rows,
                tracks,
                attempts: report.attempts,
                at: SystemTime::now(),
            });
        }
        Err(e) => fail(&e),
    }
}

//! A Digitone II's sound and sync through the Wishes daemon (dn2d), as the
//! Wishes app and plugin reach it: Fades runs dn2d on a thread of its own
//! (`dn2d::embedded`, which drives the DN2 over USB, or through the maker's
//! driver when that holds it), connects to it as a client named "Fades",
//! and reads the box's ring and writes the master clock's segments in
//! dn2d's shared memory.
//!
//! One program per box: when another program's dn2d already runs, Fades
//! never joins it; it asks who holds the DN2 (`Busy::Held`, for the deck to
//! say) and tries again later.
//!
//! The adapters (`Dn2dFrames`, `Dn2dSync`) are built on the session's
//! thread and handed to the engine's deck; on the audio thread they only
//! load and store atomics. The deck is freed through the engine's garbage
//! queue, so the shared memory is never unmapped on the audio thread.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use dn2d::daemon::DaemonError;
use dn2d::embedded::{self, Handle};
use dn2d::hostsync::{self, SyncShm};
use dn2d::{Client, ClientEvent, ClientOptions, Config, Holders, RingReader, Shm, StreamOptions};
use fades_dn2::follow::{Report, Segment, SyncSink};
use fades_dn2::ring::FrameSource;
use fades_dn2::usb::transfer;

/// The name Fades gives dn2d: what another program is told holds the DN2.
pub const CLIENT_NAME: &str = "Fades";
/// How long the question "who holds the DN2" may take.
const ASK_TIMEOUT: Duration = Duration::from_secs(1);
/// How long connecting to Fades' own dn2d may take (it listens before
/// `embedded::start` returns).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The most dn2d takes as its allowance for late deliveries, ms.
const MAX_JITTER_MS: f64 = 500.0;

const _: () = assert!(
    dn2d::shm::CHANNELS == fades_dn2::ring::CHANNELS
        && dn2d::shm::CAPACITY == fades_dn2::ring::CAPACITY
        && dn2d::shm::MARGIN == fades_dn2::ring::MARGIN,
    "dn2d's ring has the layout the deck reads"
);

/// dn2d's stream for the box's settings: its USB transfer size and, as
/// the allowance for late deliveries, the deck's safety buffer.
pub fn stream_options(blocks: usize, safety_ms: f32) -> StreamOptions {
    let jitter = if safety_ms.is_finite() {
        f64::from(safety_ms).clamp(0.0, MAX_JITTER_MS)
    } else {
        StreamOptions::default().jitter_ms
    };
    StreamOptions {
        transfer_blocks: transfer::allowed(blocks),
        jitter_ms: jitter,
    }
}

/// The settings Fades' own dn2d runs with: the usual place (so the Wishes
/// app finds it, and is told Fades holds the DN2), never exiting by
/// itself, `stream`, the master clock's tempo, phase, start and stop sent
/// to the DN2 (`host_sync`), and its recall as the deck's snapshots need it
/// (`recall_dn2d::recall_allow`).
pub fn host_config(stream: StreamOptions) -> Config {
    let usual = embedded::host_config();
    Config {
        stream,
        sync: host_sync(dn2d::follow::Allow::current()),
        recall: super::recall_dn2d::recall_allow(usual.recall),
        ..usual
    }
}

/// How Fades' dn2d syncs the DN2, given Wishes' own switch (`asked`:
/// `$DN2_SYNC` or Wishes' `sync` file): the song always, and the pulse that
/// measures the round trip only when the switch asks for it. Fades never
/// switches its sync off.
pub fn host_sync(asked: dn2d::follow::Allow) -> dn2d::follow::Allow {
    use dn2d::follow::Allow;
    if asked == Allow::SongAndPulse {
        Allow::SongAndPulse
    } else {
        Allow::Song
    }
}

/// The folder of Fades' own dn2d (its socket, and the files of its
/// recall).
pub fn dn2d_dir() -> std::path::PathBuf {
    dn2d::paths::default_dir()
}

/// Why Fades' dn2d did not start because another one runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Busy {
    /// This program holds the DN2: the deck says so and waits.
    Held(String),
    /// Another dn2d runs that nobody holds (starting, or ending by itself):
    /// try again in a moment. The detail is for the log.
    Wait(String),
}

/// What an answer to "who holds the DN2" means for Fades. Fades never
/// joins another dn2d, so anything but a holder's name is a wait.
pub fn busy(answer: Result<Holders, String>) -> Busy {
    match answer {
        Ok(Holders::Held(holder)) => Busy::Held(holder),
        Ok(Holders::NoDn2d) => Busy::Wait("a dn2d holds the lock but does not answer".into()),
        Ok(Holders::Clients(clients)) => Busy::Wait(format!(
            "a dn2d nobody holds runs (clients: {})",
            clients.join(", ")
        )),
        Err(e) => Busy::Wait(e),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    Busy(Busy),
    Failed(String),
}

/// The box's ring as it runs now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring {
    /// Changes whenever the deck must be built again: another dn2d (its
    /// shared memory), or another burst.
    pub key: String,
    /// The frames the stream delivers at once (`Shm::stream_params`).
    pub burst: u32,
}

/// The box's frames for the engine's deck: dn2d's ring.
pub struct Dn2dFrames(RingReader);

impl FrameSource for Dn2dFrames {
    fn available(&self) -> u64 {
        self.0.available()
    }

    fn position(&self) -> u64 {
        self.0.position()
    }

    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        self.0.read_all(out, max)
    }

    fn skip(&mut self, frames: u64) -> u64 {
        self.0.skip(frames)
    }

    fn overruns(&self) -> u64 {
        self.0.overruns
    }
}

/// Where the engine's deck tells dn2d the master clock: dn2d's sync
/// memory. Tight starts set its reach word: dn2d tells the DN2 each start
/// that much ahead (the deck counts the lead in its latency). A new dn2d's
/// memory starts at 0: the deck built on it is tuned again, which writes
/// the reach again.
pub struct Dn2dSync {
    shm: SyncShm,
}

/// The segment dn2d gets for the deck's `s`.
fn segment(s: &Segment) -> hostsync::Segment {
    hostsync::Segment {
        frame: s.frame,
        beats: s.beats,
        beats_per_frame: s.beats_per_frame,
        tempo120: s.tempo120,
        run: s.run,
        start_beat: s.start_beat,
        bar_beats: s.bar_beats,
    }
}

impl SyncSink for Dn2dSync {
    fn push(&self, s: &Segment) {
        self.shm.push(&segment(s));
    }

    fn report(&self) -> Report {
        let r = self.shm.report();
        Report {
            allowed: r.allowed,
            round_trip: r.round_trip,
            measured: r.measured,
            playing: r.playing,
            late_starts: r.late_starts,
        }
    }

    fn set_reach(&self, frames: u32) {
        self.shm.set_reach(frames);
    }
}

/// Fades' own dn2d and its connection to it. Dropping it lets the DN2 go:
/// the connection first, then dn2d (its audio, USB, socket and lock).
pub struct Dn2dLink {
    client: Option<Client>,
    events: Option<Receiver<ClientEvent>>,
    handle: Option<Handle>,
    /// The shared memory of the connection's dn2d, mapped once
    /// (generation, ring).
    shm: Option<(u64, Arc<Shm>)>,
    /// Why the connection ended, once it did.
    lost: Option<String>,
}

impl std::fmt::Debug for Dn2dLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dn2dLink")
            .field("lost", &self.lost)
            .finish_non_exhaustive()
    }
}

impl Dn2dLink {
    /// Starts Fades' dn2d with `cfg` on the User's DN2 and connects to it.
    pub fn start(cfg: Config) -> Result<Self, StartError> {
        Self::launch(cfg, embedded::start)
    }

    /// As `start`, with `start` running dn2d (the tests: a fake DN2).
    pub fn launch(
        cfg: Config,
        start: impl FnOnce(Config) -> Result<Handle, DaemonError>,
    ) -> Result<Self, StartError> {
        let dir = cfg.dir.clone();
        let handle = match start(cfg) {
            Ok(handle) => handle,
            Err(DaemonError::AlreadyRunning(_)) => {
                return Err(StartError::Busy(busy(dn2d::holders(
                    &dir,
                    CLIENT_NAME,
                    ASK_TIMEOUT,
                ))));
            }
            Err(e) => return Err(StartError::Failed(e.to_string())),
        };
        let client = connect(&dir).map_err(StartError::Failed)?;
        let events = client.take_events();
        client.set_audio(true).map_err(StartError::Failed)?;
        Ok(Self {
            client: Some(client),
            events,
            handle: Some(handle),
            shm: None,
            lost: None,
        })
    }

    /// Why the box's sound stopped for good, if it did: the connection
    /// ended or dn2d stopped. Reads the connection's news.
    pub fn failure(&mut self) -> Option<String> {
        if let Some(events) = &self.events {
            for event in events.try_iter() {
                match event {
                    ClientEvent::Lost(why) => self.lost = Some(why),
                    ClientEvent::Audio {
                        error: Some(e),
                        streaming: false,
                    } => log::info!("Overbridge (dn2d): {e}"),
                    ClientEvent::Reconnected => self.shm = None,
                    _ => {}
                }
            }
        }
        if self.lost.is_none() && !self.handle.as_ref().is_some_and(Handle::is_running) {
            self.lost = Some("dn2d stopped".into());
        }
        if self.lost.is_none() && !self.client.as_ref().is_some_and(Client::is_connected) {
            self.lost = Some("the connection to dn2d ended".into());
        }
        self.lost.clone()
    }

    /// The DN2's name, while dn2d has it.
    pub fn device(&self) -> Option<String> {
        self.client.as_ref()?.device()
    }

    fn mapped(&mut self) -> Result<Arc<Shm>, String> {
        let client = self.client.as_ref().ok_or("no connection to dn2d")?;
        let generation = client.generation();
        if let Some((g, shm)) = &self.shm
            && *g == generation
        {
            return Ok(Arc::clone(shm));
        }
        let shm = Shm::open(&client.shm_name())?;
        self.shm = Some((generation, Arc::clone(&shm)));
        Ok(shm)
    }

    /// The ring once the box's sound streams and dn2d says its burst;
    /// `None` until then.
    pub fn ring(&mut self) -> Result<Option<Ring>, String> {
        let shm = self.mapped()?;
        let burst = shm.stream_params().transfer_frames;
        if !shm.streaming() || burst == 0 {
            return Ok(None);
        }
        let generation = self.shm.as_ref().map_or(0, |(g, _)| *g);
        Ok(Some(Ring {
            key: format!("{}#{generation}#{burst}", shm.name()),
            burst,
        }))
    }

    /// A reader of the ring, from its newest frame.
    pub fn frames(&mut self) -> Result<Dn2dFrames, String> {
        Ok(Dn2dFrames(RingReader::new(self.mapped()?)))
    }

    /// The sync memory of the ring.
    pub fn sync(&mut self) -> Result<Dn2dSync, String> {
        let shm = self.mapped()?;
        SyncShm::open(&shm.name()).map(|shm| Dn2dSync { shm })
    }

    /// How many times dn2d started the box's stream, for the log.
    pub fn stream_starts(&mut self) -> Option<u32> {
        self.mapped().ok().map(|shm| shm.starts())
    }

    /// dn2d's USB counters (lost blocks, late deliveries, the longest
    /// gap), its status line for them, waiting `wait` at most.
    pub fn usb_status(&self, wait: Duration) -> Option<String> {
        let text = self.client.as_ref()?.status(wait).ok()?;
        text.lines()
            .find(|l| l.starts_with("usb:"))
            .map(str::to_string)
    }

    /// Lets the DN2 go and waits until dn2d is gone (the app's quit).
    pub fn finish(mut self) {
        self.let_go();
    }

    fn let_go(&mut self) {
        self.events = None;
        // Our connection ends before dn2d does, so it never sees its own
        // host as a client to wait for.
        drop(self.client.take());
        self.shm = None;
        if let Some(handle) = self.handle.take()
            && let Err(e) = handle.stop()
        {
            log::warn!("Overbridge (dn2d) stop: {e}");
        }
    }
}

impl Drop for Dn2dLink {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// The box's own name in what dn2d says the DN2 is (`Dn2dLink::device`),
/// if it is there: over USB dn2d says the box's product name (the model's),
/// through the maker's driver the model's followed by the link in brackets;
/// neither is a name the User gave the box, and then there is none.
pub fn own_name(device: &str, model: &str) -> Option<String> {
    let device = device.trim();
    let model = model.trim();
    let described = device
        .strip_prefix(model)
        .is_some_and(|rest| rest.starts_with(" ("));
    if described {
        return None;
    }
    super::remembered::own_name(device, model)
}

fn connect(dir: &Path) -> Result<Client, String> {
    Client::connect(ClientOptions {
        dir: dir.to_path_buf(),
        name: CLIENT_NAME.into(),
        // Fades starts no dn2d binary: it runs its own on a thread, and
        // starts it again itself when it ended.
        spawn: None,
        connect_timeout: CONNECT_TIMEOUT,
        reconnect: false,
    })
}

#[cfg(test)]
#[path = "dn2d_link_tests.rs"]
mod tests;

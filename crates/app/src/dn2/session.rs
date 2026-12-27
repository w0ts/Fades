//! One Overbridge deck's worker: a thread that keeps a Wishes DN2 in its
//! Overbridge mode, opens the deck's box, and builds the engine's deck on
//! the ring its stream writes, again whenever the box comes back, the
//! stream stops, the output changes or the USB transfer size does (the
//! stream opens again with it). A Digitone II is opened through the Wishes
//! daemon Fades runs (`Dn2dLink`), any other box over USB by Fades itself
//! (`BoxStream`, macOS only), an FM-1 as an audio input (`BoxInput`):
//! `super::path_for`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use fades_dn2::follow::SyncSink;
#[cfg(target_os = "macos")]
use fades_dn2::shm::{RingReader, Shm};
use fades_dn2::usb::{BoxId, fm1_on_usb};
#[cfg(target_os = "macos")]
use fades_dn2::usb::{BoxStream, OpenError, boxes_on_usb};
use fades_engine::box_input::BoxInput;
use fades_engine::dn2_deck::Dn2Deck;
use fades_engine::dn2_watch::Dn2Watch;

use super::dn2d_link::{self, Busy, Dn2dLink, StartError};
use super::fm1_line::Fm1Line;
use super::fm1_matrix::Matrix;
use super::fm1_snapshot::Fm1Snapshot;
use super::port::{KeeperPort, LiveTap};
use super::snapshot_job::{self, Told};
use super::watch_log::{Seen, WatchLog};
use super::{Link, Path, Routing, path_for};
use crate::i18n::tr;

/// The most frames one render asks of the deck.
const MAX_BLOCK: usize = 4096;
const STEP: Duration = Duration::from_millis(50);
/// While a snapshot goes over an FM-1's port, a question at a time.
const SNAPSHOT_STEP: Duration = Duration::from_millis(4);
/// How often a box not on USB yet is looked for.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// How long dn2d's status is waited for, for the log.
const STATUS_WAIT: Duration = Duration::from_millis(200);
/// How long after a failed open or a stopped stream the box is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(3);
/// How long an FM-1's MIDI port is waited for beside its audio.
const PORT_WAIT: Duration = Duration::from_secs(3);
const PORT_AGAIN: Duration = Duration::from_millis(500);
/// How often the port is looked for once the deck plays without it.
const PORT_LATER: Duration = Duration::from_secs(10);
/// An audio input that brings nothing for this long has stopped.
const INPUT_SILENT: Duration = Duration::from_secs(2);

pub enum Event {
    Link(Link),
    /// The box's name, once its audio is open.
    Name(String),
    /// The box's own name as it told it (the model's when it was given
    /// none): `remembered::own_name` decides what shows.
    DeviceName(String),
    /// Whether the box runs Wishes, once it answered.
    Wishes(bool),
    /// Where an FM-1's sources are routed.
    Routed(Routing),
    /// What the box runs, for its snapshots (`None` while it is asked).
    Facts(Option<crate::snapshots::Facts>),
    /// How an FM-1's snapshot work goes.
    Told(Told),
    /// A deck for the engine, on the stream's current ring.
    Deck(Box<Dn2Deck>),
    /// The box or its stream is gone: the channel falls silent.
    NoDeck,
}

enum Ask {
    /// Build a deck for this output (rate, usual block).
    Deck(u32, u32),
    /// Stream with this many blocks per USB transfer and this safety
    /// buffer (ms). The box is opened only once they are known.
    Stream(usize, f32),
    /// Where an FM-1's sources go.
    Matrix(Matrix),
    /// An FM-1's snapshot is saved or loaded.
    Snapshot(Box<snapshot_job::Ask>),
}

#[derive(Debug)]
pub struct Session {
    stop: Arc<AtomicBool>,
    asks: Sender<Ask>,
    events: Receiver<Event>,
    /// The DN2's MIDI port, for the rest of Fades.
    tap: Arc<LiveTap>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link(l) => write!(f, "Link({l:?})"),
            Self::Name(n) => write!(f, "Name({n})"),
            Self::DeviceName(n) => write!(f, "DeviceName({n})"),
            Self::Wishes(on) => write!(f, "Wishes({on})"),
            Self::Routed(on) => write!(f, "Routed({on:?})"),
            Self::Facts(facts) => write!(f, "Facts({facts:?})"),
            Self::Told(told) => write!(f, "Told({told:?})"),
            Self::Deck(_) => f.write_str("Deck"),
            Self::NoDeck => f.write_str("NoDeck"),
        }
    }
}

impl Session {
    /// A session for the box `chosen` (`None`: no box yet, nothing opens).
    pub fn start(chosen: Option<BoxId>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (ask_tx, ask_rx) = channel();
        let (event_tx, event_rx) = channel();
        let stopping = Arc::clone(&stop);
        let tap = Arc::new(LiveTap::default());
        let shared = Arc::clone(&tap);
        let thread = std::thread::Builder::new()
            .name("dn2-session".into())
            .spawn(move || Worker::new(chosen, ask_rx, event_tx, shared).run(&stopping))
            .map_err(|e| log::warn!("Overbridge session: {e}"))
            .ok();
        Self {
            stop,
            asks: ask_tx,
            events: event_rx,
            tap,
            thread,
        }
    }

    /// The DN2's MIDI port as the rest of Fades shares it.
    pub fn line(&self) -> Arc<LiveTap> {
        Arc::clone(&self.tap)
    }

    /// The output changed (or is first known): a deck for it.
    pub fn want_deck(&mut self, rate: u32, block: u32) {
        if self.asks.send(Ask::Deck(rate, block)).is_err() {
            log::warn!("Overbridge session ended");
        }
    }

    /// The deck's USB transfer size (blocks) and safety buffer (ms): an
    /// open stream opens again with a new transfer size.
    pub fn set_stream(&mut self, blocks: usize, safety_ms: f32) {
        if self.asks.send(Ask::Stream(blocks, safety_ms)).is_err() {
            log::warn!("Overbridge session ended");
        }
    }

    /// An FM-1's routes: they change while it plays.
    pub fn set_matrix(&mut self, routes: Matrix) {
        if self.asks.send(Ask::Matrix(routes)).is_err() {
            log::warn!("Overbridge session ended");
        }
    }

    /// Saves or loads an FM-1's snapshot; `Event::Told` says how it goes.
    pub fn snapshot(&mut self, ask: snapshot_job::Ask) {
        if self.asks.send(Ask::Snapshot(Box::new(ask))).is_err() {
            log::warn!("Overbridge session ended");
        }
    }

    pub fn events(&mut self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Ends the session and waits until the box's audio is closed and a
    /// DN2 is back in its own mode (the keeper gives up after a few
    /// seconds): for the app's quit, after which no thread is left to do
    /// it.
    pub fn finish(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("Overbridge session ended in a panic");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The worker closes the box's audio and sends a DN2 back to its own
        // mode on the way out; it finishes by itself, the app does not wait
        // for it.
        drop(self.thread.take());
    }
}

/// What the deck shows when the box's audio does not open, in plain words.
#[cfg(target_os = "macos")]
fn trouble(error: &OpenError) -> Link {
    match error {
        OpenError::NotOnUsb => Link::Starting(tr("Waiting for the box…").to_string()),
        OpenError::DriverHolds(_) => Link::Trouble(
            tr("The box's maker's driver holds its audio. Turn the \"Overbridge Engine\" driver extension off in System Settings (General > Login Items & Extensions > Driver Extensions), then plug the box in again.")
                .to_string(),
        ),
        OpenError::Unsupported(_) => {
            Link::Trouble(tr("Fades cannot play this box's sound yet.").to_string())
        }
        OpenError::Failed(_) => {
            Link::Trouble(tr("The box's sound cannot be opened.").to_string())
        }
    }
}

/// What the deck shows while its box is not on USB in its Overbridge mode.
fn waiting(chosen: &BoxId) -> Link {
    Link::Starting(if chosen.is_digitone_ii() {
        tr("Waiting for the Digitone II in its Overbridge USB mode…").to_string()
    } else {
        tr("Waiting for the box…").to_string()
    })
}

/// The deck's box, open.
enum Opened {
    #[cfg(target_os = "macos")]
    Usb(Box<BoxStream>),
    Dn2d(Box<Dn2dLink>),
    Input(Box<OpenInput>),
}

/// An FM-1's audio input, and when it last brought something.
struct OpenInput {
    /// Its MIDI port; none while it cannot be opened.
    line: Option<Fm1Line>,
    label: String,
    /// Without the port until then the deck plays without a clock.
    line_until: Instant,
    line_next: Instant,
    /// The deck was built with the port's clock.
    clocked: bool,
    /// What the deck was told about its routes.
    routing: Routing,
    input: BoxInput,
    arrived: u64,
    since: Instant,
}

impl OpenInput {
    /// Opens the box's MIDI port when it is there and lets it be set up;
    /// true once the deck can be built.
    fn prepare(&mut self, routes: Matrix, now: Instant) -> bool {
        if self.line.is_none() && now >= self.line_next {
            self.line_next = now
                + if now < self.line_until {
                    PORT_AGAIN
                } else {
                    PORT_LATER
                };
            match Fm1Line::open(&self.label, self.input.arrivals(), routes) {
                Ok(line) => self.line = Some(line),
                Err(e) => log::info!("FM-1: {e}"),
            }
        }
        match &mut self.line {
            Some(line) => {
                line.set_routes(routes);
                line.step();
                self.input.set_gain(line.setup().gain());
                line.setup().is_ready()
            }
            None => now >= self.line_until,
        }
    }

    fn failure(&mut self, now: Instant) -> Option<String> {
        if self.input.is_lost() {
            return Some("its audio input is gone".to_owned());
        }
        let arrived = self.input.arrived();
        if arrived != self.arrived {
            self.arrived = arrived;
            self.since = now;
        }
        (now.saturating_duration_since(self.since) > INPUT_SILENT)
            .then(|| "its audio input brings nothing".to_owned())
    }
}

impl Opened {
    /// Why its sound stopped, once it did.
    fn failure(&mut self) -> Option<String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Usb(stream) => stream.failure(),
            Self::Dn2d(link) => link.failure(),
            Self::Input(input) => input.failure(Instant::now()),
        }
    }
}

struct Worker {
    asks: Receiver<Ask>,
    events: Sender<Event>,
    keeper: KeeperPort,
    chosen: Option<BoxId>,
    stream: Option<Opened>,
    /// When the box is looked for or opened next.
    next_try: Instant,
    output: Option<(u32, u32)>,
    /// The ring the last deck was built on.
    built: Option<String>,
    link: Link,
    /// What the deck was told about Wishes.
    wishes: bool,
    /// What the deck was told the box runs.
    facts: Option<crate::snapshots::Facts>,
    /// Blocks per USB transfer; nothing opens until it is known.
    transfer: Option<usize>,
    /// The safety buffer (ms): dn2d's allowance for late deliveries when
    /// it starts next.
    safety_ms: f32,
    /// Where an FM-1's sources go.
    routes: Matrix,
    /// An FM-1's snapshot work under way.
    snapshot: Option<Fm1Snapshot>,
    /// The built deck's counters and a reader of what its stream reports,
    /// for the log.
    watch: Option<Arc<Dn2Watch>>,
    report: Option<Box<dyn SyncSink + Send>>,
    watch_log: WatchLog,
    phase_log: super::phase_log::PhaseLog,
}

/// Whether a stream open with `current` blocks per transfer (`None`: none
/// asked yet) opens again for the size `asked`.
fn reopens(current: Option<usize>, asked: usize) -> bool {
    current.is_some_and(|c| c != asked)
}

impl Worker {
    fn new(
        chosen: Option<BoxId>,
        asks: Receiver<Ask>,
        events: Sender<Event>,
        tap: Arc<LiveTap>,
    ) -> Self {
        let keeper = if chosen.as_ref().is_none_or(BoxId::is_digitone_ii) {
            KeeperPort::new(tap)
        } else {
            KeeperPort::without_port()
        };
        Self {
            asks,
            events,
            keeper,
            chosen,
            stream: None,
            next_try: Instant::now(),
            output: None,
            built: None,
            link: Link::Off,
            wishes: false,
            facts: None,
            transfer: None,
            safety_ms: fades_dn2::audio::SAFETY_MS,
            routes: Matrix::default(),
            snapshot: None,
            watch: None,
            report: None,
            watch_log: WatchLog::default(),
            phase_log: super::phase_log::PhaseLog::default(),
        }
    }

    fn run(mut self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            self.step();
            std::thread::sleep(if self.snapshot.is_some() {
                SNAPSHOT_STEP
            } else {
                STEP
            });
        }
        // The box's interfaces go back (Fades' dn2d stops and lets the DN2
        // go) before a DN2 is asked back to its own mode.
        match self.stream.take() {
            Some(Opened::Dn2d(link)) => link.finish(),
            #[cfg(target_os = "macos")]
            Some(Opened::Usb(stream)) => drop(stream),
            Some(Opened::Input(input)) => drop(input),
            None => {}
        }
        self.keeper.quit();
        log::info!("Overbridge: left, keeper {:?}", self.keeper.state());
    }

    fn tell(&mut self, link: Link) {
        if link != self.link {
            self.link = link.clone();
            self.emit(Event::Link(link));
        }
    }

    fn emit(&self, event: Event) {
        if self.events.send(event).is_err() {
            log::debug!("Overbridge event after the deck ended");
        }
    }

    fn step(&mut self) {
        let asks: Vec<Ask> = self.asks.try_iter().collect();
        for ask in asks {
            match ask {
                Ask::Deck(rate, block) => {
                    self.output = Some((rate, block));
                    self.built = None;
                }
                Ask::Matrix(routes) => self.routes = routes,
                Ask::Snapshot(ask) => self.start_snapshot(*ask),
                Ask::Stream(blocks, safety_ms) => {
                    self.safety_ms = safety_ms;
                    self.set_transfer(blocks);
                }
            }
        }
        self.keeper.step();
        if let Some(name) = self.keeper.take_name() {
            self.emit(Event::DeviceName(name));
        }
        if self.keeper.wishes() != self.wishes {
            self.wishes = !self.wishes;
            self.emit(Event::Wishes(self.wishes));
        }
        let facts = self.known_facts();
        if facts != self.facts {
            self.facts.clone_from(&facts);
            self.emit(Event::Facts(facts));
        }
        if !self.keeper.ready() {
            self.tell(Link::Starting(self.keeper.message()));
            return;
        }
        self.watch_stream();
        if self.stream.is_none() {
            self.open();
        }
        self.build_deck();
        self.step_snapshot();
        self.log_watch();
    }

    fn fm1_line(&mut self) -> Option<&mut Fm1Line> {
        match &mut self.stream {
            Some(Opened::Input(open)) => open.line.as_mut(),
            _ => None,
        }
    }

    /// What the box runs, for its snapshots: an FM-1 once it said that it
    /// has them.
    fn known_facts(&mut self) -> Option<crate::snapshots::Facts> {
        if self.chosen.as_ref().is_some_and(BoxId::is_fm1) {
            let line = self.fm1_line()?;
            return line.setup().has_snapshots().then(Default::default);
        }
        self.keeper.facts()
    }

    fn start_snapshot(&mut self, ask: snapshot_job::Ask) {
        let started = match self.fm1_line() {
            Some(line) => Fm1Snapshot::start(ask, line),
            None => Err(super::fm1_snapshot::gone()),
        };
        match started {
            Ok(snapshot) => self.snapshot = Some(snapshot),
            Err(told) => self.emit(Event::Told(told)),
        }
    }

    fn step_snapshot(&mut self) {
        let Some(mut snapshot) = self.snapshot.take() else {
            return;
        };
        let told = snapshot.step(self.fm1_line());
        for told in told {
            self.emit(Event::Told(told));
        }
        if !snapshot.is_done() {
            self.snapshot = Some(snapshot);
        }
    }

    /// At most once a second: what the deck counted and what its stream
    /// reported, in the log when it changed.
    fn log_watch(&mut self) {
        let (Some(watch), Some((rate, _))) = (&self.watch, self.output) else {
            return;
        };
        let now = Instant::now();
        if !self.watch_log.due(now) {
            return;
        }
        let starts = match &mut self.stream {
            Some(Opened::Dn2d(link)) => link.stream_starts(),
            _ => None,
        };
        let seen = Seen {
            counts: watch.counts(),
            report: self.report.as_ref().map(|r| r.report()),
            starts,
        };
        if let Some(line) = self.phase_log.look(now, &seen) {
            log::info!("{line}");
        }
        let lines = self.watch_log.look(now, &seen, f64::from(rate));
        for line in &lines {
            if line.warn {
                log::warn!("{}", line.text);
            } else {
                log::info!("{}", line.text);
            }
        }
        // dn2d's own USB counters at that moment, beside a warning
        if lines.iter().any(|l| l.warn)
            && let Some(Opened::Dn2d(link)) = &self.stream
            && let Some(usb) = link.usb_status(STATUS_WAIT)
        {
            log::warn!("Overbridge (dn2d): {usb}");
        }
    }

    /// The deck about to go to the engine counts for the log.
    fn watched(&mut self, deck: Dn2Deck, report: Option<Box<dyn SyncSink + Send>>) -> Dn2Deck {
        let watch = Arc::new(Dn2Watch::default());
        self.watch = Some(Arc::clone(&watch));
        self.report = report;
        self.watch_log.new_deck();
        self.phase_log.new_deck();
        deck.with_watch(watch)
    }

    /// A new transfer size: an open stream is closed and the box opened
    /// again at once with it (a short silence).
    fn set_transfer(&mut self, blocks: usize) {
        let reopen = reopens(self.transfer, blocks);
        self.transfer = Some(blocks);
        if !reopen || self.stream.is_none() {
            return;
        }
        log::info!("Overbridge: opening again with {blocks} blocks per transfer");
        self.stream = None;
        self.built = None;
        self.emit(Event::NoDeck);
        self.next_try = Instant::now();
    }

    /// A stream that stopped (the box left, a USB error) is let go; the box
    /// is opened again a little later.
    fn watch_stream(&mut self) {
        let Some(why) = self.stream.as_mut().and_then(Opened::failure) else {
            return;
        };
        log::warn!("Overbridge stream: {why}");
        self.stream = None;
        self.built = None;
        self.emit(Event::NoDeck);
        self.tell(Link::Trouble(tr("The box's sound stopped.").to_string()));
        self.next_try = Instant::now() + TRY_AGAIN;
    }

    /// Opens the chosen box once it is on USB.
    fn open(&mut self) {
        let (Some(chosen), Some(blocks)) = (self.chosen.clone(), self.transfer) else {
            return;
        };
        let now = Instant::now();
        if now < self.next_try {
            return;
        }
        self.next_try = now + LOOK_AGAIN;
        match path_for(&chosen) {
            Path::Dn2d => self.open_dn2d(blocks, now),
            Path::Input => self.open_input(&chosen, now),
            Path::Usb => self.open_usb(&chosen, blocks, now),
        }
    }

    /// Opens an FM-1's audio input once it is on USB.
    fn open_input(&mut self, chosen: &BoxId, now: Instant) {
        let Some(plugged) = fm1_on_usb(chosen) else {
            self.tell(waiting(chosen));
            return;
        };
        self.tell(Link::Starting(tr("Opening the box's sound…").to_string()));
        match BoxInput::open(&plugged.id.serial, &plugged.label) {
            Ok(input) => {
                log::info!(
                    "FM-1: {} open, {} channels at {} Hz",
                    plugged.label,
                    input.channels(),
                    input.rate()
                );
                self.emit(Event::DeviceName(plugged.label.clone()));
                self.emit(Event::Name(plugged.id.name));
                self.stream = Some(Opened::Input(Box::new(OpenInput {
                    line: None,
                    label: plugged.label,
                    line_until: now + PORT_WAIT,
                    line_next: now,
                    clocked: false,
                    routing: Routing::OnBox,
                    input,
                    arrived: 0,
                    since: now,
                })));
                self.built = None;
            }
            Err(e) => {
                log::warn!("FM-1: {e}");
                self.next_try = now + TRY_AGAIN;
                self.tell(Link::Trouble(
                    tr("The box's sound cannot be opened.").to_string(),
                ));
            }
        }
    }

    /// Any other box than a Digitone II: never offered where Fades has no
    /// USB stream of its own (`super::plays_here`).
    #[cfg(not(target_os = "macos"))]
    fn open_usb(&mut self, chosen: &BoxId, _blocks: usize, _now: Instant) {
        log::warn!("Overbridge: {} has no stream on this system", chosen.name);
        self.tell(Link::Trouble(
            tr("Fades cannot play this box's sound yet.").to_string(),
        ));
    }

    /// Opens the box over Fades' own USB stream once it is on USB.
    #[cfg(target_os = "macos")]
    fn open_usb(&mut self, chosen: &BoxId, blocks: usize, now: Instant) {
        if !boxes_on_usb().iter().any(|b| chosen.matches(b)) {
            self.tell(waiting(chosen));
            return;
        }
        self.tell(Link::Starting(tr("Opening the box's sound…").to_string()));
        match BoxStream::open(chosen, blocks) {
            Ok(stream) => {
                log::info!(
                    "Overbridge: {} open on {}",
                    stream.served().id.name,
                    stream.shm_name()
                );
                self.emit(Event::Name(stream.served().id.name.clone()));
                self.stream = Some(Opened::Usb(Box::new(stream)));
                self.built = None;
            }
            Err(e) => {
                log::warn!("Overbridge: {}: {e}", chosen.name);
                let link = if e == OpenError::NotOnUsb {
                    waiting(chosen)
                } else {
                    self.next_try = now + TRY_AGAIN;
                    trouble(&e)
                };
                self.tell(link);
            }
        }
    }

    /// Starts Fades' dn2d for the DN2 (it finds the box itself). While
    /// another program holds the DN2 the deck says which, and it is tried
    /// again a little later; another program's dn2d is never joined.
    fn open_dn2d(&mut self, blocks: usize, now: Instant) {
        self.tell(Link::Starting(tr("Opening the box's sound…").to_string()));
        let options = dn2d_link::stream_options(blocks, self.safety_ms);
        match Dn2dLink::start(dn2d_link::host_config(options)) {
            Ok(link) => {
                log::info!("Overbridge: the DN2 through Fades' dn2d, {blocks} blocks per transfer");
                self.stream = Some(Opened::Dn2d(Box::new(link)));
                self.built = None;
            }
            Err(StartError::Busy(Busy::Held(holder))) => {
                log::info!("Overbridge: {holder} holds the DN2");
                self.next_try = now + TRY_AGAIN;
                self.tell(super::held_by(&holder));
            }
            Err(StartError::Busy(Busy::Wait(why))) => {
                log::info!("Overbridge (dn2d): {why}");
                self.next_try = now + TRY_AGAIN;
                self.tell(Link::Starting(
                    tr("Waiting for the box to be free…").to_string(),
                ));
            }
            Err(StartError::Failed(e)) => {
                log::warn!("Overbridge (dn2d): {e}");
                self.next_try = now + TRY_AGAIN;
                self.tell(Link::Trouble(
                    tr("The box's sound cannot be opened.").to_string(),
                ));
            }
        }
    }

    fn build_deck(&mut self) {
        let Some((rate, block)) = self.output else {
            return;
        };
        match &mut self.stream {
            #[cfg(target_os = "macos")]
            Some(Opened::Usb(_)) => self.build_usb_deck(rate, block),
            Some(Opened::Dn2d(_)) => self.build_dn2d_deck(rate, block),
            Some(Opened::Input(_)) => self.build_input_deck(rate, block),
            None => {}
        }
    }

    /// The deck on an FM-1's audio input, once it brought something (which
    /// says how much comes at once). The input's frames go to one deck: for
    /// another output it is opened again.
    fn build_input_deck(&mut self, rate: u32, block: u32) {
        let Some(Opened::Input(open)) = &mut self.stream else {
            return;
        };
        let ready = open.prepare(self.routes, Instant::now());
        let routing = match &open.line {
            Some(line) if line.setup().holds_routes() => Routing::InFades,
            _ => Routing::OnBox,
        };
        if routing != std::mem::replace(&mut open.routing, routing)
            && self.events.send(Event::Routed(routing)).is_err()
        {
            log::debug!("FM-1 event after the deck ended");
        }
        if self.built.is_some() {
            if ready && open.line.is_some() && !open.clocked {
                // The port came after the deck: again, with its clock.
                log::info!("FM-1: its MIDI port is there now, opening again");
                self.stream = None;
                self.built = None;
                self.next_try = Instant::now();
            }
            return;
        }
        // Its frames are taken once: another deck needs it opened again, not
        // in the middle of a snapshot.
        if !ready || (open.clocked && self.snapshot.is_some()) {
            return;
        }
        let Some(burst) = open.input.burst() else {
            return;
        };
        let (own_rate, channels) = (open.input.rate(), open.input.channels());
        let Some(frames) = open.input.take_frames() else {
            self.stream = None;
            self.next_try = Instant::now();
            return;
        };
        let sync = open.line.as_mut().and_then(Fm1Line::take_follower);
        let report = open
            .line
            .as_ref()
            .map(|l| Box::new(l.reports()) as Box<dyn SyncSink + Send>);
        open.clocked = sync.is_some();
        if sync.is_none() {
            log::warn!("FM-1: no MIDI port, it plays without the clock");
        }
        let deck = Dn2Deck::new(
            Box::new(frames),
            sync.map(|s| Box::new(s) as Box<dyn SyncSink + Send>),
            f64::from(rate),
            block as usize,
            MAX_BLOCK,
            first_run(),
        )
        .with_source_rate(f64::from(own_rate))
        .with_burst(burst);
        let deck = self.watched(deck, report);
        log::info!(
            "FM-1: deck built on {channels} channels at {own_rate} Hz for {rate} Hz, block {block}, burst {burst}"
        );
        self.built = Some(format!("input at {own_rate} Hz"));
        self.emit(Event::Deck(Box::new(deck)));
        self.link = Link::Playing;
    }

    /// The deck on the ring of Fades' dn2d, once the box's sound streams
    /// and dn2d says its burst; again when either changes.
    fn build_dn2d_deck(&mut self, rate: u32, block: u32) {
        let Some(Opened::Dn2d(link)) = &mut self.stream else {
            return;
        };
        let ring = match link.ring() {
            Ok(Some(ring)) => ring,
            Ok(None) => {
                let waiting_for = if link.device().is_some() {
                    Link::Starting(tr("Opening the box's sound…").to_string())
                } else {
                    self.chosen.as_ref().map_or(Link::Off, waiting)
                };
                if self.built.is_none() {
                    self.tell(waiting_for);
                }
                return;
            }
            Err(e) => {
                log::warn!("Overbridge (dn2d) ring: {e}");
                self.tell(Link::Trouble(
                    tr("The box's sound cannot be read.").to_string(),
                ));
                return;
            }
        };
        if self.built.as_deref() == Some(ring.key.as_str()) {
            self.tell(still_playing());
            return;
        }
        let name = link
            .device()
            .or_else(|| self.chosen.as_ref().map(|c| c.name.clone()))
            .unwrap_or_default();
        let sync = link
            .sync()
            .map_err(|e| log::warn!("Overbridge (dn2d) sync: {e}"))
            .ok();
        let report = link
            .sync()
            .ok()
            .map(|s| Box::new(s) as Box<dyn SyncSink + Send>);
        let frames = match link.frames() {
            Ok(frames) => frames,
            Err(e) => {
                log::warn!("Overbridge (dn2d) ring: {e}");
                self.tell(Link::Trouble(
                    tr("The box's sound cannot be read.").to_string(),
                ));
                return;
            }
        };
        let deck = Dn2Deck::new(
            Box::new(frames),
            sync.map(|s| Box::new(s) as Box<dyn SyncSink + Send>),
            f64::from(rate),
            block as usize,
            MAX_BLOCK,
            first_run(),
        )
        .with_burst(ring.burst)
        .with_cue_pair(self.keeper.cue_pair());
        let deck = self.watched(deck, report);
        log::info!(
            "Overbridge: deck built on dn2d's ring {} for {rate} Hz, block {block}, burst {}",
            ring.key,
            ring.burst
        );
        self.built = Some(ring.key);
        let model = self.chosen.as_ref().map_or("", |c| c.name.as_str());
        if let Some(own) = dn2d_link::own_name(&name, model) {
            self.emit(Event::DeviceName(own));
        }
        self.emit(Event::Name(name));
        self.emit(Event::Deck(Box::new(deck)));
        self.link = Link::Playing;
    }

    #[cfg(target_os = "macos")]
    fn build_usb_deck(&mut self, rate: u32, block: u32) {
        let Some(Opened::Usb(stream)) = &self.stream else {
            return;
        };
        let name = stream.shm_name().to_string();
        if self.built.as_deref() == Some(name.as_str()) {
            self.tell(still_playing());
            return;
        }
        let deck = Shm::open(&name).map(|shm| {
            Dn2Deck::new(
                Box::new(RingReader::new(shm)),
                None,
                f64::from(rate),
                block as usize,
                MAX_BLOCK,
                first_run(),
            )
        });
        match deck {
            Ok(deck) => {
                let deck = self.watched(deck, None);
                log::info!("Overbridge: deck built on ring {name} for {rate} Hz, block {block}");
                self.built = Some(name);
                self.emit(Event::Deck(Box::new(deck)));
                self.link = Link::Playing;
            }
            Err(e) => {
                log::warn!("Overbridge ring: {e}");
                self.tell(Link::Trouble(
                    tr("The box's sound cannot be read.").to_string(),
                ));
            }
        }
    }
}

/// What a deck still built on the same ring shows: it plays. A state said
/// meanwhile (the keeper asking the box again after its port came back) is
/// taken back, so it does not stay under a deck that plays (the User,
/// 2026-12-23).
fn still_playing() -> Link {
    Link::Playing
}

/// A number no earlier deck used for its runs: the time in milliseconds.
fn first_run() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deck_still_on_its_ring_shows_no_state_line() {
        assert_eq!(still_playing(), Link::Playing);
        let look = crate::dn2::Look {
            link: still_playing(),
            ..crate::dn2::Look::default()
        };
        assert_eq!(look.text(), "", "nothing under the buttons");
    }

    #[test]
    fn only_a_new_transfer_size_opens_the_stream_again() {
        assert!(!reopens(None, 24), "the first size opens it");
        assert!(!reopens(Some(24), 24));
        assert!(reopens(Some(24), 10));
        assert!(reopens(Some(10), 24));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_box_that_is_not_there_yet_is_waited_for_and_trouble_is_said_plainly() {
        assert_eq!(
            waiting(&BoxId::digitone_ii()),
            Link::Starting("Waiting for the Digitone II in its Overbridge USB mode…".to_string())
        );
        let syntakt = BoxId {
            usb_pid: 0x0b4a,
            ..BoxId::default()
        };
        assert_eq!(
            waiting(&syntakt),
            Link::Starting("Waiting for the box…".to_string())
        );
        assert!(matches!(trouble(&OpenError::NotOnUsb), Link::Starting(_)));
        let detail = "cannot claim USB interface 1: busy";
        for e in [
            OpenError::DriverHolds(detail.into()),
            OpenError::Unsupported(detail.into()),
            OpenError::Failed(detail.into()),
        ] {
            let Link::Trouble(text) = trouble(&e) else {
                panic!("{e:?} is trouble");
            };
            assert!(!text.contains(detail), "plain words, not the error: {text}");
        }
    }
}

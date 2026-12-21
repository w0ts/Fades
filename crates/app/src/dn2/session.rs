//! One DN2 deck's worker: a thread that keeps the DN2 in its Overbridge
//! mode, connects to the helper, asks for the audio, and builds the
//! engine's deck on the ring the helper shares, again whenever the helper
//! restarts, the DN2 comes back or the output changes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

use fades_dn2::client::{self, Client};
use fades_dn2::hostsync::SyncShm;
use fades_dn2::proto::Want;
use fades_dn2::shm::{RingReader, Shm};
use fades_engine::dn2_deck::Dn2Deck;

use super::port::KeeperPort;
use super::{Link, is_dn2_port, same_box};
use crate::i18n::tr;

/// The most frames one render asks of the deck.
const MAX_BLOCK: usize = 4096;
const STEP: Duration = Duration::from_millis(50);

pub enum Event {
    Link(Link),
    /// The box's name, as the helper gives it.
    Name(String),
    /// A deck for the engine, on the helper's current ring.
    Deck(Box<Dn2Deck>),
    /// The DN2 or the helper is gone: the channel falls silent.
    NoDeck,
}

enum Ask {
    /// Build a deck for this output (rate, usual block).
    Deck(u32, u32),
}

#[derive(Debug)]
pub struct Session {
    stop: Arc<AtomicBool>,
    asks: Sender<Ask>,
    events: Receiver<Event>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link(l) => write!(f, "Link({l:?})"),
            Self::Name(n) => write!(f, "Name({n})"),
            Self::Deck(_) => f.write_str("Deck"),
            Self::NoDeck => f.write_str("NoDeck"),
        }
    }
}

impl Session {
    /// A session for the box `chosen` (`None`: the only box, or the
    /// Digitone II).
    pub fn start(chosen: Option<String>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (ask_tx, ask_rx) = channel();
        let (event_tx, event_rx) = channel();
        let stopping = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("dn2-session".into())
            .spawn(move || Worker::new(chosen, ask_rx, event_tx).run(&stopping))
            .map_err(|e| log::warn!("DN2 session: {e}"))
            .ok();
        Self {
            stop,
            asks: ask_tx,
            events: event_rx,
            thread,
        }
    }

    /// The output changed (or is first known): a deck for it.
    pub fn want_deck(&mut self, rate: u32, block: u32) {
        if self.asks.send(Ask::Deck(rate, block)).is_err() {
            log::warn!("DN2 session ended");
        }
    }

    pub fn events(&mut self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Ends the session and waits until the DN2 is back in its own mode
    /// (the keeper gives up after a few seconds): for the app's quit, after
    /// which no thread is left to do it.
    pub fn finish(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("DN2 session ended in a panic");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The worker sends the DN2 back to its own mode on the way out; it
        // finishes by itself, the app does not wait for it.
        drop(self.thread.take());
    }
}

struct Worker {
    asks: Receiver<Ask>,
    events: Sender<Event>,
    keeper: KeeperPort,
    client: Option<(Client, Receiver<client::Event>)>,
    output: Option<(u32, u32)>,
    /// The helper's ring and DN2 the last deck was built on.
    built: Option<(u64, String)>,
    link: Link,
    /// The deck's box by name, and what the helper is asked for: none at
    /// first, then the box of that name in the helper's list.
    chosen: Option<String>,
    want: Want,
}

impl Worker {
    fn new(chosen: Option<String>, asks: Receiver<Ask>, events: Sender<Event>) -> Self {
        let keeper = if chosen.as_deref().is_none_or(is_dn2_port) {
            KeeperPort::new()
        } else {
            KeeperPort::without_port()
        };
        Self {
            chosen,
            want: Want::default(),
            asks,
            events,
            keeper,
            client: None,
            output: None,
            built: None,
            link: Link::Off,
        }
    }

    fn run(mut self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            self.step();
            std::thread::sleep(STEP);
        }
        if let Some((client, _)) = &self.client
            && let Err(e) = client.set_audio(false)
        {
            log::debug!("DN2 audio off: {e}");
        }
        self.client = None;
        self.keeper.quit();
        log::info!("DN2: left, keeper {:?}", self.keeper.state());
    }

    fn tell(&mut self, link: Link) {
        if link != self.link {
            self.link = link.clone();
            self.emit(Event::Link(link));
        }
    }

    fn emit(&self, event: Event) {
        if self.events.send(event).is_err() {
            log::debug!("DN2 event after the deck ended");
        }
    }

    fn step(&mut self) {
        for ask in self.asks.try_iter() {
            let Ask::Deck(rate, block) = ask;
            self.output = Some((rate, block));
            self.built = None;
        }
        self.keeper.step();
        if !self.keeper.ready() {
            self.tell(Link::Starting(self.keeper.message()));
            return;
        }
        if self.client.is_none() {
            self.connect();
        }
        if !self.served_the_chosen_box() {
            return;
        }
        self.follow_helper();
        self.build_deck();
    }

    fn connect(&mut self) {
        self.tell(Link::Starting(tr("Starting the DN2's audio…").to_string()));
        match Client::connect("Fades", self.want.clone()) {
            Ok((client, events)) => {
                if let Err(e) = client.set_audio(true) {
                    log::warn!("DN2 audio: {e}");
                }
                log::info!("DN2: helper connected, audio asked for");
                self.client = Some((client, events));
            }
            Err(e) => {
                log::warn!("DN2 helper: {e}");
                self.tell(Link::Trouble(
                    tr("The DN2's helper does not answer.").to_string(),
                ));
            }
        }
    }

    /// Whether the helper serves the deck's box; when it serves another,
    /// the client asks again for the chosen one by its id.
    fn served_the_chosen_box(&mut self) -> bool {
        let (Some(chosen), Some((client, _))) = (&self.chosen, &self.client) else {
            return self.client.is_some();
        };
        let served = client.served().id;
        if same_box(&served.name, chosen) {
            return true;
        }
        let Some(listed) = client
            .boxes()
            .into_iter()
            .find(|b| same_box(&b.name, chosen))
        else {
            self.tell(Link::Trouble(
                tr("The helper does not serve this box.").to_string(),
            ));
            return false;
        };
        let want = Want {
            usb_pid: listed.usb_pid,
            serial: listed.serial,
        };
        if want == self.want {
            return true;
        }
        log::info!("Overbridge: asking the helper for {chosen}");
        self.want = want;
        self.client = None;
        self.built = None;
        false
    }

    /// The helper's news: a restart or a DN2 that left drop the deck.
    fn follow_helper(&mut self) {
        let Some((_, events)) = &self.client else {
            return;
        };
        let news: Vec<client::Event> = events.try_iter().collect();
        for event in news {
            match event {
                client::Event::Reconnected | client::Event::Device(None) => {
                    self.built = None;
                    self.emit(Event::NoDeck);
                }
                client::Event::Lost(why) => {
                    log::warn!("DN2 helper: {why}");
                    self.client = None;
                    self.built = None;
                    self.emit(Event::NoDeck);
                    self.tell(Link::Trouble(
                        tr("The DN2's helper refused Fades.").to_string(),
                    ));
                    return;
                }
                client::Event::Audio { error: Some(e), .. } => log::warn!("DN2 audio: {e}"),
                client::Event::Device(Some(_))
                | client::Event::Audio { .. }
                | client::Event::Boxes(_) => {}
            }
        }
    }

    fn build_deck(&mut self) {
        let (Some((client, _)), Some((rate, block))) = (&self.client, self.output) else {
            return;
        };
        let Some(device) = client.device() else {
            self.tell(Link::Starting(tr("Waiting for the DN2…").to_string()));
            return;
        };
        let place = (client.generation(), device);
        if self.built.as_ref() == Some(&place) {
            return;
        }
        self.emit(Event::Name(client.served().id.name));
        let name = client.shm_name();
        let deck = Shm::open(&name).map(|shm| {
            let sync = SyncShm::open(&name)
                .map_err(|e| log::warn!("DN2 sync: {e}"))
                .ok();
            Dn2Deck::new(
                Box::new(RingReader::new(shm)),
                sync.map(|s| Box::new(s) as Box<dyn fades_dn2::follow::SyncSink + Send>),
                f64::from(rate),
                block as usize,
                MAX_BLOCK,
                first_run(),
            )
            .with_cue_pair(self.keeper.cue_pair())
        });
        match deck {
            Ok(deck) => {
                self.built = Some(place);
                log::info!("DN2: deck built on ring {name} for {rate} Hz, block {block}");
                self.emit(Event::Deck(Box::new(deck)));
                self.link = Link::Playing;
            }
            Err(e) => {
                log::warn!("DN2 ring: {e}");
                self.tell(Link::Trouble(
                    tr("The DN2's sound cannot be read.").to_string(),
                ));
            }
        }
    }
}

/// A number no earlier deck used for its runs: the time in milliseconds.
fn first_run() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u64)
}

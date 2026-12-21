//! The boxes plugged in (`Watch`: on USB, and a DN2's MIDI port), and the
//! Wishes keeper's requests and answers over the DN2's MIDI port
//! (`KeeperPort`), which keep the DN2 in its Overbridge mode while a deck
//! uses it. Whether the box runs Wishes is told by Wishes' own rule
//! (`firmware`) and the keeper is Wishes' own (`wishmidi::UsbModeKeeper`);
//! the port, the cue lease and the BUILDINFO question are Fades'.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use fades_dn2::usb::{BoxId, boxes_on_usb};
use fades_dn2::wishes::buildinfo::BuildInfoAsk;
use fades_dn2::wishes::cue_lease::CueLease;
use fades_dn2::wishes::frame;
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use wishmidi::usbmode::{CMD_USB_MODE, REPLY_TIMEOUT, UsbModeRequest};
use wishmidi::{KeeperConfig, KeeperState, UsbModeKeeper};

use super::firmware::{self, Detect, Firmware};
use super::name_ask::NameAsk;
use super::{OWN_USB, is_dn2_port, offered_boxes, plays_here};
use crate::i18n::tr;

const CLIENT: &str = "Fades DN2";
/// How often the watch looks at USB and the MIDI ports.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How often the keeper looks whether the port went or came back: it goes
/// for about 2.5 s while the DN2 changes its mode.
const KEEPER_LOOKS_EVERY: Duration = Duration::from_millis(400);

/// The Overbridge boxes plugged in that a deck may play here
/// (`plays_here`): looked at by a thread of its own, every two seconds.
/// Listing only: no box is opened.
#[derive(Debug)]
pub struct Watch {
    /// `None` until the first look.
    boxes: Arc<Mutex<Option<Vec<BoxId>>>>,
}

/// Whether a DN2's MIDI port is listed right now.
fn dn2_listed() -> bool {
    MidiOutput::new(CLIENT).is_ok_and(|out| {
        out.ports()
            .iter()
            .any(|p| out.port_name(p).is_ok_and(|n| is_dn2_port(&n)))
    })
}

impl Watch {
    pub fn start() -> Self {
        let boxes = Arc::new(Mutex::new(None));
        let shared = Arc::clone(&boxes);
        let spawned = std::thread::Builder::new()
            .name("dn2-watch".into())
            .spawn(move || {
                loop {
                    let here = boxes_on_usb()
                        .into_iter()
                        .filter(|b| plays_here(b, OWN_USB))
                        .collect();
                    let now = offered_boxes(here, dn2_listed());
                    *shared.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
                    std::thread::sleep(LOOK_EVERY);
                }
            });
        if let Err(e) = spawned {
            log::warn!("Overbridge watch: {e}");
        }
        Self { boxes }
    }

    /// The boxes plugged in; `None` until the watch has looked once.
    pub fn boxes(&self) -> Option<Vec<BoxId>> {
        self.boxes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The open connections to the DN2's port, both ways.
struct Open {
    out: MidiOutputConnection,
    _input: MidiInputConnection<Sender<Vec<u8>>>,
}

fn open(answers: &Sender<Vec<u8>>) -> Option<Open> {
    let out = MidiOutput::new(CLIENT).ok()?;
    let out_port = out
        .ports()
        .into_iter()
        .find(|p| out.port_name(p).is_ok_and(|n| is_dn2_port(&n)))?;
    let mut input = MidiInput::new(CLIENT).ok()?;
    input.ignore(Ignore::None);
    let in_port = input
        .ports()
        .into_iter()
        .find(|p| input.port_name(p).is_ok_and(|n| is_dn2_port(&n)))?;
    let input = input
        .connect(
            &in_port,
            "dn2-answers",
            |_, message, tx| {
                if message.first() == Some(&0xF0) && tx.send(message.to_vec()).is_err() {
                    log::debug!("DN2 answer after the keeper ended");
                }
            },
            answers.clone(),
        )
        .ok()?;
    let out = out.connect(&out_port, "dn2-requests").ok()?;
    Some(Open { out, _input: input })
}

/// The box's port: first `firmware::Detect` asks whether it runs Wishes; only then
/// the keeper (which holds a Wishes box in its Overbridge mode) and the cue
/// flag run. A box without Wishes is sent nothing more. Call `step` often
/// (every 50 ms or so).
pub struct KeeperPort {
    /// The box may run Wishes (a Digitone II): its port is used. Another
    /// box's never is.
    port: bool,
    detect: Detect,
    /// What a Wishes box runs (asked once the detection knows).
    build: BuildInfoAsk,
    /// The box's own name (asked once it is ready).
    name: NameAsk,
    /// The keeper was started or woken for the port as it is now open.
    woken: bool,
    keeper: UsbModeKeeper,
    lease: CueLease,
    /// Set while the DN2 confirms its cue pair carries the cued track.
    cue_pair: Arc<AtomicBool>,
    open: Option<Open>,
    tx: Sender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
    sent_at: Option<Instant>,
    started: bool,
    looked: Option<Instant>,
}

impl std::fmt::Debug for KeeperPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeeperPort")
            .field("state", self.keeper.state())
            .finish_non_exhaustive()
    }
}

impl KeeperPort {
    /// For a Digitone II, which may run Wishes.
    pub fn new() -> Self {
        Self::with_port(true)
    }

    /// For another box: nothing is sent to it, it is ready at once.
    pub fn without_port() -> Self {
        Self::with_port(false)
    }

    fn with_port(port: bool) -> Self {
        let (tx, rx) = channel();
        Self {
            port,
            detect: Detect::new(),
            build: BuildInfoAsk::default(),
            name: NameAsk::default(),
            woken: false,
            keeper: UsbModeKeeper::new(KeeperConfig::default(), Instant::now()),
            lease: CueLease::new(),
            cue_pair: Arc::new(AtomicBool::new(false)),
            open: None,
            tx,
            rx,
            sent_at: None,
            started: false,
            looked: None,
        }
    }

    pub fn state(&self) -> &KeeperState {
        self.keeper.state()
    }

    /// What the deck shows while the box is not ready.
    pub fn message(&self) -> String {
        if !self.port {
            return String::new();
        }
        match self.detect.firmware() {
            Firmware::Asking => tr("Asking the box…").to_string(),
            Firmware::Wishes => self.keeper.message(),
            Firmware::Stock => String::new(),
        }
    }

    /// The box can stream: a Wishes box held in its Overbridge mode, or a
    /// box without Wishes (the User set its USB mode on the box) whose port
    /// is there.
    pub fn ready(&self) -> bool {
        !self.port
            || self.open.is_some()
                && match self.detect.firmware() {
                    Firmware::Asking => false,
                    Firmware::Wishes => *self.keeper.state() == KeeperState::Running,
                    Firmware::Stock => true,
                }
    }

    /// The box answered that it runs Wishes.
    pub(super) fn wishes(&self) -> bool {
        self.detect.firmware() == Firmware::Wishes
    }

    /// What the box runs, once known (`None` while it is asked): a box
    /// without Wishes at once, a Wishes box once its BUILDINFO answered or
    /// did not in time.
    pub fn facts(&self) -> Option<crate::snapshots::Facts> {
        if !self.port {
            return Some(crate::snapshots::Facts::default());
        }
        firmware::facts(self.detect.firmware(), self.build.done(), self.build.info())
    }

    /// The flag the engine's deck reads: the cue pair is the cue.
    pub fn cue_pair(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cue_pair)
    }

    fn send_raw(&mut self, bytes: Option<Vec<u8>>) {
        if let (Some(bytes), Some(open)) = (bytes, &mut self.open)
            && let Err(e) = open.out.send(&bytes)
        {
            log::warn!("DN2 cue flag: {e}");
        }
    }

    fn send(&mut self, request: Option<UsbModeRequest>) {
        let Some(request) = request else {
            return;
        };
        let Some(open) = &mut self.open else {
            return;
        };
        if let Err(e) = open.out.send(request.bytes()) {
            log::warn!("DN2 keeper: {e}");
        }
        self.sent_at = Some(Instant::now());
    }

    fn look(&mut self, now: Instant) {
        match (self.open.is_some(), dn2_listed()) {
            (true, false) => {
                self.open = None;
                // It may come back with another firmware: ask again then.
                self.detect = Detect::new();
                self.build = BuildInfoAsk::default();
                self.name = NameAsk::default();
                self.woken = false;
                if self.started {
                    let r = self.keeper.on_port_gone(now);
                    self.send(r);
                }
            }
            (false, true) => {
                self.open = open(&self.tx);
                if self.open.is_some() {
                    log::info!("DN2: MIDI port open");
                }
            }
            _ => {}
        }
    }

    /// The port's comings and goings, the answers, the timeouts, the clock.
    pub fn step(&mut self) {
        if !self.port {
            return;
        }
        let now = Instant::now();
        if self.looked.is_none_or(|t| now - t >= KEEPER_LOOKS_EVERY) {
            self.looked = Some(now);
            self.look(now);
        }
        let messages = self.received(now);
        let messages = self.ask(now, messages);
        if !self.wishes() {
            self.cue_pair.store(false, Ordering::Relaxed);
            self.ask_name(now);
            return;
        }
        self.wake(now);
        for message in messages {
            if let Some(reply) = wishmidi::frame::decode_reply(&message) {
                if reply.cmd == CMD_USB_MODE {
                    self.sent_at = None;
                }
                let r = self.keeper.on_frame_reply(now, &reply);
                self.send(r);
                let reply = fades_reply(reply);
                let on = self.lease.on_reply(&reply);
                self.send_raw(on);
                self.build.on_reply(&reply);
            }
        }
        if self.open.is_some() {
            let question = self.build.tick(now);
            self.send_raw(question);
        }
        if self.keeper.waiting_for_reply() && self.sent_at.is_some_and(|t| now - t >= REPLY_TIMEOUT)
        {
            self.sent_at = None;
            let r = self.keeper.on_timeout(now);
            self.send(r);
        }
        let r = self.keeper.tick(now);
        self.send(r);
        let running = *self.keeper.state() == KeeperState::Running && self.open.is_some();
        if running {
            let status = self.lease.tick(now);
            self.send_raw(status);
        }
        let held = running && self.lease.held();
        if held != self.cue_pair.swap(held, Ordering::Relaxed) {
            log::info!("DN2: cue pair {}", if held { "held" } else { "not held" });
        }
        self.ask_name(now);
    }

    /// What came from the port since the last step, but the answer to the
    /// name's question, which the name's ask reads.
    fn received(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let messages: Vec<Vec<u8>> = self.rx.try_iter().collect();
        messages
            .into_iter()
            .filter(|m| !self.name.on_message(m, now))
            .collect()
    }

    /// Once the box is ready here, its own name is asked (bounded tries).
    fn ask_name(&mut self, now: Instant) {
        if self.ready() {
            let question = self.name.tick(now);
            self.send_raw(question);
        }
    }

    /// The box's own name as it told it, once.
    pub fn take_name(&mut self) -> Option<String> {
        self.name.take()
    }

    /// While the port is open and the detection still asks: its questions,
    /// and the answers, which only the detection reads until it knows (none
    /// are left for the others then).
    fn ask(&mut self, now: Instant, messages: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        if self.open.is_none() || self.detect.firmware() != Firmware::Asking {
            return messages;
        }
        for message in messages {
            if let Some(reply) = wishmidi::frame::decode_reply(&message) {
                self.detect.on_reply(&reply);
            }
        }
        let question = self.detect.tick(now);
        self.send_raw(question);
        match self.detect.firmware() {
            Firmware::Wishes => log::info!("DN2: the box runs Wishes"),
            Firmware::Stock => log::info!("DN2: the box runs stock firmware: no Wishes requests"),
            Firmware::Asking => {}
        }
        Vec::new()
    }

    /// A Wishes box whose port just opened: the keeper starts (the first
    /// time) or learns the port is back.
    fn wake(&mut self, now: Instant) {
        if self.woken || self.open.is_none() {
            return;
        }
        self.woken = true;
        let r = if self.started {
            self.keeper.on_port_back(now)
        } else {
            self.started = true;
            self.keeper.start(now)
        };
        self.send(r);
    }

    /// Asks a Wishes box back to its saved mode; keeps stepping until done
    /// or the keeper gives up. A box without Wishes is left as it is.
    pub fn quit(&mut self) {
        self.cue_pair.store(false, Ordering::Relaxed);
        if !self.started || !self.wishes() {
            return;
        }
        let end = self.lease.end();
        self.send_raw(end);
        let r = self.keeper.quit(Instant::now());
        self.send(r);
        let end = Instant::now() + Duration::from_secs(6);
        while !self.keeper.is_done() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            self.step();
        }
    }
}

/// A Wishes answer as Fades' own cue lease and BUILDINFO question read it.
fn fades_reply(reply: wishmidi::frame::Reply) -> frame::Reply {
    frame::Reply {
        seq: reply.seq,
        cmd: reply.cmd,
        status: reply.status,
        data: reply.data,
    }
}

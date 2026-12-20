//! The DN2's MIDI port: whether one is plugged in (`Watch`), and the Wishes
//! keeper's requests and answers over it (`KeeperPort`), which keep the
//! DN2 in its Overbridge mode while a deck uses it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use fades_dn2::wishes::cue_lease::CueLease;
use fades_dn2::wishes::frame;
use fades_dn2::wishes::keeper::{KeeperConfig, KeeperState, UsbModeKeeper};
use fades_dn2::wishes::usbmode::{CMD_USB_MODE, REPLY_TIMEOUT, UsbModeRequest};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

use super::is_dn2_port;

const CLIENT: &str = "Fades DN2";
/// How often the watch looks at the MIDI ports.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How often the keeper looks whether the port went or came back: it goes
/// for about 2.5 s while the DN2 changes its mode.
const KEEPER_LOOKS_EVERY: Duration = Duration::from_millis(400);

/// Whether a DN2's MIDI port is there: looked at by a thread of its own,
/// every two seconds.
#[derive(Debug)]
pub struct Watch {
    seen: Arc<AtomicBool>,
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
        let seen = Arc::new(AtomicBool::new(false));
        let shared = Arc::clone(&seen);
        let spawned = std::thread::Builder::new()
            .name("dn2-watch".into())
            .spawn(move || {
                loop {
                    shared.store(dn2_listed(), Ordering::Relaxed);
                    std::thread::sleep(LOOK_EVERY);
                }
            });
        if let Err(e) = spawned {
            log::warn!("DN2 watch: {e}");
        }
        Self { seen }
    }

    pub fn seen(&self) -> bool {
        self.seen.load(Ordering::Relaxed)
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

/// The keeper on the DN2's port, and the cue flag held while the DN2 is
/// in its Overbridge mode: call `step` often (every 50 ms or so).
pub struct KeeperPort {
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
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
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

    pub fn message(&self) -> String {
        self.keeper.message()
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
                let r = self.keeper.on_port_gone(now);
                self.send(r);
            }
            (false, true) => {
                self.open = open(&self.tx);
                if self.open.is_some() {
                    log::info!("DN2: MIDI port open");
                    let r = if self.started {
                        self.keeper.on_port_back(now)
                    } else {
                        self.started = true;
                        self.keeper.start(now)
                    };
                    self.send(r);
                }
            }
            _ => {}
        }
    }

    /// The port's comings and goings, the answers, the timeouts, the clock.
    pub fn step(&mut self) {
        let now = Instant::now();
        if self.looked.is_none_or(|t| now - t >= KEEPER_LOOKS_EVERY) {
            self.looked = Some(now);
            self.look(now);
        }
        while let Ok(message) = self.rx.try_recv() {
            if let Some(reply) = frame::decode_reply(&message) {
                if reply.cmd == CMD_USB_MODE {
                    self.sent_at = None;
                }
                let r = self.keeper.on_frame_reply(now, &reply);
                self.send(r);
                let on = self.lease.on_reply(&reply);
                self.send_raw(on);
            }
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
    }

    /// Asks the DN2 back to its saved mode; keeps stepping until done or
    /// the keeper gives up.
    pub fn quit(&mut self) {
        self.cue_pair.store(false, Ordering::Relaxed);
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

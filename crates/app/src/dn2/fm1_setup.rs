//! Sets an FM-1 up for its deck and keeps it so, by the messages its own
//! editor uses: what it runs is asked first, then its clock input is set to
//! USB and its USB channels are taken over with the deck's routes. Nothing
//! is stored on the box: the routes are a lease that ends by itself, and
//! the clock input goes back to what it was (`farewell`). One question at a
//! time; one that is never answered is given up.

use std::time::{Duration, Instant};

use super::fm1_matrix::{MASKS, Matrix};

const HEAD: [u8; 4] = [0xF0, 0x7D, 0x46, 0x4C];
const END: u8 = 0xF7;
const INFO: u8 = 1;
const GET: u8 = 2;
const SET: u8 = 3;
const DESC: u8 = 5;
const MATRIX: u8 = 113;
const GLOBAL: u8 = 1;
const ENUM: u8 = 8;
/// INFO's blocks that name what the firmware has.
const NAME_TAGS: [u8; 2] = [0x66, 0x67];
const MATRIX_NAME: &str = "opti_uamx_1";
/// Its open project can be read and written.
const SNAPSHOT_NAME: &str = "opti_openprj_1";
const OWN_NAMES: &str = "opti_";
const CLOCK_INPUT: &str = "SYNC";
const CLOCK_USB: &str = "USB";
const MATRIX_VERSION: u8 = 1;
/// How many channels a box may send: one per stem, or a pair.
const CHANNELS: [u8; 2] = [4, 8];
const NOT_HELD: u8 = 1;
/// What the box lowers its channels by while its routes are held, unless it
/// says another.
const PAD_DB: u8 = 12;

const ANSWER_WAIT: Duration = Duration::from_millis(300);
const TRIES: u32 = 3;
/// The routes' lease (x 100 ms), and how often it is renewed.
const LEASE: u8 = 50;
const KEEP_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Info,
    /// Which channels and routes the box has.
    Look,
    /// The deck's routes.
    Hold,
    /// How much the box lowers its channels while they are held.
    Pad,
    /// The clock input's parameter is looked for among the globals.
    Find(u16),
    Read,
    Write,
    Rest,
    Keep,
}

/// What INFO said the box is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Not answered yet.
    Unknown,
    /// Without routes to hold.
    Plain,
    /// It lets a computer hold its routes.
    Routed,
}

/// The clock input: its parameter, its value for USB, and what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClockInput {
    id: u16,
    usb: u16,
    was: Option<u16>,
}

#[derive(Debug)]
pub struct Setup {
    step: Step,
    sent: Option<Instant>,
    tries: u32,
    globals: u16,
    kind: Kind,
    held: bool,
    /// What INFO says the firmware has.
    names: String,
    /// How much it lowers its channels then, once asked.
    pad_db: Option<u8>,
    clock: Option<ClockInput>,
    routes: Matrix,
    /// The routes last sent.
    sent_routes: Option<Matrix>,
    channels: u8,
    /// The clock input was looked for.
    looked: bool,
    ready: bool,
}

/// Reads a message's bytes one after the other.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    /// Two bytes of seven bits, low first.
    fn wide(&mut self) -> Option<u16> {
        Some(u16::from(self.byte()?) | u16::from(self.byte()?) << 7)
    }

    fn text(&mut self) -> Option<String> {
        let end = self.0.iter().position(|b| *b == 0)?;
        let text = String::from_utf8_lossy(&self.0[..end]).into_owned();
        self.0 = &self.0[end + 1..];
        Some(text)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.0 = self.0.get(n..)?;
        Some(())
    }
}

/// What INFO says: how many globals, and the names of what is built in.
fn read_info(args: &[u8]) -> Option<(u16, String)> {
    let mut r = Reader(args);
    r.text()?;
    let engines = r.byte()?;
    r.wide()?;
    let globals = r.wide()?;
    r.byte()?;
    r.wide()?;
    for _ in 0..engines {
        r.text()?;
    }
    r.skip(2 + usize::from(engines))?;
    let mut names = String::new();
    while let (Some(tag), Some(len)) = (r.byte(), r.byte()) {
        let len = usize::from(len);
        let block = r.0.get(..len)?;
        if NAME_TAGS.contains(&tag) {
            names.push_str(&String::from_utf8_lossy(block));
            names.push(' ');
        }
        r.skip(len)?;
    }
    Some((globals, names))
}

/// The clock input's value for USB, when the described parameter is it. Its
/// own choice is not enough: that puts other clocks before USB.
fn usb_value(body: &[u8]) -> Option<u16> {
    let mut r = Reader(body);
    let format = r.byte()?;
    let (_least, most, _usual) = (r.wide()?, r.wide()?, r.wide()?);
    let label = r.text()?;
    r.text()?;
    if format != ENUM || label.trim() != CLOCK_INPUT {
        return None;
    }
    (0..=most.saturating_sub(ZERO))
        .map_while(|v| r.text().map(|name| (v, name)))
        .find(|(_, name)| name.trim() == CLOCK_USB)
        .map(|(v, _)| v)
}

/// A value of 0 as the box writes it.
const ZERO: u16 = 8192;

fn frame(cmd: u8, args: &[u8]) -> Vec<u8> {
    [&HEAD[..], &[cmd], args, &[END]].concat()
}

fn wide(v: u16) -> [u8; 2] {
    [(v & 0x7F) as u8, (v >> 7 & 0x7F) as u8]
}

fn set_global(id: u16, value: u16) -> Vec<u8> {
    let ([a, b], [lo, hi]) = (wide(id), wide(value + ZERO));
    frame(SET, &[GLOBAL, a, b, lo, hi])
}

impl Setup {
    pub fn new(routes: Matrix) -> Self {
        Self {
            step: Step::Info,
            sent: None,
            tries: 0,
            globals: 0,
            kind: Kind::Unknown,
            held: false,
            names: String::new(),
            pad_db: None,
            clock: None,
            routes,
            sent_routes: None,
            channels: CHANNELS[0],
            looked: false,
            ready: false,
        }
    }

    /// Everything that can be set is set.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// The box mixes the deck's routes.
    pub fn holds_routes(&self) -> bool {
        self.held
    }

    /// The box's open project can be kept and put back.
    pub fn has_snapshots(&self) -> bool {
        self.has(SNAPSHOT_NAME)
    }

    fn has(&self, name: &str) -> bool {
        self.names.split(' ').any(|n| n == name)
    }

    /// An answer is due: nothing else may be asked.
    pub fn is_waiting(&self) -> bool {
        self.step != Step::Rest && self.sent.is_some()
    }

    /// The box takes its clock from USB.
    pub fn follows_usb(&self) -> bool {
        self.clock.is_some()
    }

    /// The gain that takes back what the box lowered its channels by.
    pub fn gain(&self) -> f32 {
        if self.held {
            10.0f32.powf(f32::from(self.pad_db.unwrap_or(PAD_DB)) / 20.0)
        } else {
            1.0
        }
    }

    pub fn set_routes(&mut self, routes: Matrix) {
        self.routes = routes;
        if self.step == Step::Rest && self.routes_changed() {
            self.go(Step::Hold);
        }
    }

    fn routes_changed(&self) -> bool {
        self.held && self.sent_routes != Some(self.routes)
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.sent = None;
        self.tries = 0;
    }

    /// Done with the set-up: the lease is all that is left to do.
    fn rest(&mut self, now: Instant) {
        self.ready = true;
        if self.routes_changed() {
            self.go(Step::Hold);
            return;
        }
        self.go(Step::Rest);
        self.sent = Some(now);
    }

    /// After the routes are set, or given up: the clock input, unless it is
    /// known already.
    fn after_routes(&mut self, now: Instant) {
        // A build without live editing has no globals and answers nothing
        // about them.
        if self.looked || self.globals == 0 {
            self.rest(now);
        } else {
            self.looked = true;
            self.go(Step::Find(0));
        }
    }

    fn request(&self) -> Option<Vec<u8>> {
        Some(match self.step {
            Step::Info => frame(INFO, &[]),
            Step::Look | Step::Pad => frame(MATRIX, &[0]),
            Step::Hold => {
                let masks = self.routes.masks(self.channels);
                let masks = masks.iter().flat_map(|m| [m & 0x7F, m >> 7]);
                let args: Vec<u8> = [1, LEASE, MASKS as u8].into_iter().chain(masks).collect();
                frame(MATRIX, &args)
            }
            Step::Keep => frame(MATRIX, &[2, LEASE]),
            Step::Find(id) => {
                let [a, b] = wide(id);
                frame(DESC, &[GLOBAL, a, b])
            }
            Step::Read => {
                let [a, b] = wide(self.clock?.id);
                frame(GET, &[GLOBAL, a, b])
            }
            Step::Write => set_global(self.clock?.id, self.clock?.usb),
            Step::Rest => return None,
        })
    }

    /// Call often: the next message for the box, if one is due.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        let since = self.sent.map(|t| now.saturating_duration_since(t));
        if self.step == Step::Rest {
            if self.kind == Kind::Plain || since.is_none_or(|t| t < KEEP_EVERY) {
                return None;
            }
            self.go(match self.kind {
                Kind::Unknown => Step::Info,
                _ if self.held => Step::Keep,
                _ => Step::Hold,
            });
        } else if let Some(t) = since {
            if t < ANSWER_WAIT {
                return None;
            }
            if self.tries >= TRIES {
                self.give_up(now);
                return None;
            }
        }
        self.sent = Some(now);
        self.tries += 1;
        if self.step == Step::Hold {
            self.sent_routes = Some(self.routes);
        }
        self.request()
    }

    fn give_up(&mut self, now: Instant) {
        log::info!("FM-1: no answer to {:?}", self.step);
        match self.step {
            Step::Look => {
                self.kind = Kind::Plain;
                self.after_routes(now);
            }
            Step::Hold | Step::Pad => {
                self.pad_db = self.pad_db.or(Some(PAD_DB));
                self.held = self.step == Step::Pad;
                self.after_routes(now);
            }
            Step::Keep => {
                self.held = false;
                self.rest(now);
            }
            Step::Read => {
                self.clock = None;
                self.rest(now);
            }
            Step::Info | Step::Find(_) | Step::Write | Step::Rest => self.rest(now),
        }
    }

    /// A message from the box; anything but the answer waited for is
    /// passed over.
    pub fn on_message(&mut self, message: &[u8], now: Instant) {
        let Some(body) = message
            .strip_prefix(&HEAD)
            .and_then(|m| m.strip_suffix(&[END]))
        else {
            return;
        };
        let Some((cmd, args)) = body.split_first() else {
            return;
        };
        match (self.step, *cmd) {
            (Step::Info, INFO) => self.on_info(args, now),
            (Step::Look | Step::Pad | Step::Hold | Step::Keep, MATRIX) => self.on_matrix(args, now),
            (Step::Find(id), DESC) if args.starts_with(&addressed(id)) => {
                if let Some(usb) = usb_value(&args[3..]) {
                    self.clock = Some(ClockInput { id, usb, was: None });
                    self.go(Step::Read);
                } else if id + 1 < self.globals {
                    self.go(Step::Find(id + 1));
                } else {
                    self.rest(now);
                }
            }
            (Step::Read | Step::Write, GET | SET) => self.on_clock(*cmd, args, now),
            _ => {}
        }
    }

    fn on_info(&mut self, args: &[u8], now: Instant) {
        self.kind = Kind::Plain;
        let Some((globals, names)) = read_info(args) else {
            log::info!("FM-1: what it runs cannot be read");
            self.rest(now);
            return;
        };
        // Another firmware numbers its commands its own way: nothing more
        // is sent to it.
        if !names.split(' ').any(|n| n.starts_with(OWN_NAMES)) {
            self.rest(now);
            return;
        }
        self.globals = globals;
        self.names = names;
        if self.has(MATRIX_NAME) {
            self.kind = Kind::Routed;
            self.go(Step::Look);
        } else {
            self.after_routes(now);
        }
    }

    fn on_matrix(&mut self, args: &[u8], now: Instant) {
        let (op, rc) = (args.first().copied(), args.get(1).copied());
        match (self.step, op) {
            (Step::Look, Some(0)) => {
                let channels = args.get(3).filter(|c| CHANNELS.contains(c));
                if let (Some(&MATRIX_VERSION), Some(&channels)) = (args.get(2), channels) {
                    self.channels = channels;
                    self.go(Step::Hold);
                } else {
                    self.kind = Kind::Plain;
                    self.after_routes(now);
                }
            }
            (Step::Hold, Some(1)) => {
                self.held = rc == Some(0);
                if self.held && self.pad_db.is_none() {
                    self.go(Step::Pad);
                } else {
                    self.after_routes(now);
                }
            }
            (Step::Pad, Some(0)) => {
                self.pad_db = Some(args.get(7).copied().unwrap_or(PAD_DB));
                self.after_routes(now);
            }
            (Step::Keep, Some(2)) if rc == Some(NOT_HELD) => {
                self.held = false;
                self.go(Step::Hold);
            }
            (Step::Keep, Some(2)) => self.rest(now),
            _ => {}
        }
    }

    fn on_clock(&mut self, cmd: u8, args: &[u8], now: Instant) {
        let Some(clock) = self.clock.filter(|c| args.starts_with(&addressed(c.id))) else {
            return;
        };
        let value = Reader(&args[3..]).wide().map(|v| v.saturating_sub(ZERO));
        match (self.step, cmd) {
            (Step::Read, GET) if value == Some(clock.usb) => self.rest(now),
            (Step::Read, GET) => {
                self.clock = Some(ClockInput {
                    was: value,
                    ..clock
                });
                self.go(Step::Write);
            }
            (Step::Write, SET) => self.rest(now),
            _ => {}
        }
    }

    /// What puts the box back as it was, for when its deck leaves it.
    pub fn farewell(&self) -> Vec<Vec<u8>> {
        let routes = self.held.then(|| frame(MATRIX, &[3]));
        let clock = self
            .clock
            .and_then(|c| c.was.map(|was| set_global(c.id, was)));
        routes.into_iter().chain(clock).collect()
    }
}

fn addressed(id: u16) -> [u8; 3] {
    let [a, b] = wide(id);
    [GLOBAL, a, b]
}

#[cfg(test)]
#[path = "fm1_setup_tests.rs"]
mod tests;

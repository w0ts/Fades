//! The desktop's side: listens, pairs new devices, and streams the library
//! to paired ones. Blocking sockets on threads, ended by a [`StopFlag`].

use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_library::Library;
use fades_library::remote::Table;

use crate::audio::{self, CHUNK};
use crate::identity::{Fingerprint, Identity};
use crate::items::{self, ItemInfo, Items};
use crate::offers::{Inbox, Outgoing, RawOffer, Scope};
use crate::pairing::{PairingPayload, PairingSession, Secret};
use crate::pins::Pins;
use crate::stop::StopFlag;
use crate::tls::{self, Io};
use crate::wire::{
    Ctl, DEFAULT_BATCH_ROWS, MAX_BATCH_ROWS, MIN_PROTOCOL_VERSION, Message, PROTOCOL_VERSION,
    Revoked, negotiate, read_message, write_blob, write_message,
};
use crate::{Error, Result};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const ACCEPT_POLL: Duration = Duration::from_millis(25);

/// Asked before a library is given out to one of the owner's devices, and
/// again before every batch: `Some(reason)` refuses the sync with that text
/// (a deck is playing). What was offered (a track, a playlist, a table) is
/// never refused by it: see [`Pacer`].
#[derive(Clone)]
pub struct Gate(Arc<dyn Fn() -> Option<String> + Send + Sync>);

impl Gate {
    pub fn new(f: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    fn check(&self) -> Option<String> {
        (self.0)()
    }
}

/// Taken before a request of an offer is served and held until it ends
/// (the value it returns is dropped then): the app makes what it offered
/// wait its turn behind its own background work while a set plays.
#[derive(Clone)]
pub struct Pacer(Arc<dyn Fn() -> Box<dyn std::any::Any> + Send + Sync>);

impl Pacer {
    pub fn new(f: impl Fn() -> Box<dyn std::any::Any> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    fn take(&self) -> Box<dyn std::any::Any> {
        (self.0)()
    }
}

impl std::fmt::Debug for Pacer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pacer(..)")
    }
}

impl std::fmt::Debug for Gate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gate(..)")
    }
}

/// What the server has done so far, for a status line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// Connections open now.
    pub connections: usize,
    /// Libraries given out to the end.
    pub pulls_served: u64,
    /// Pulls refused by the gate (or cut by it while running).
    pub pulls_refused: u64,
    /// Devices paired since the server started.
    pub pairings: u64,
    /// When the last pull ended, and the name of the device that made it.
    pub last_pull: Option<(std::time::SystemTime, String)>,
}

#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// The name this device shows to the other side.
    pub name: String,
    /// Refuses a full sync of an owner's device while it returns a reason;
    /// `None` always allows.
    pub gate: Option<Gate>,
    /// Paces what is served of an offer; `None` serves it at once.
    pub pacer: Option<Pacer>,
    /// Where to listen; port 0 lets the system pick one (see `Server::addr`).
    pub bind: SocketAddr,
    /// Connections served at once; more are dropped at once.
    pub max_connections: usize,
    /// And from one address: a machine that opens connections and says nothing
    /// leaves room for the others.
    pub max_per_address: usize,
    /// A silent connection is closed after this long.
    pub idle: Duration,
    /// Whether the devices of this person may pair and read (the "Share this
    /// library" switch). Off: the server still answers offers, nothing else.
    pub devices: Arc<AtomicBool>,
    /// The offers this device made (send and accept): each is served to its
    /// receiver alone, by its one-time token.
    pub outgoing: Outgoing,
    /// The offers other people make to this device; off until Receive is on.
    pub inbox: Inbox,
    /// Stage 4: what this device gives its own devices besides the library
    /// (mappings, kits, preferences); `None` gives nothing.
    pub items: Option<Items>,
    /// The folders each track's place is read inside (its path never goes);
    /// empty: no places.
    pub places: PlaceRoots,
}

/// The roots of the places a server gives, set by the app as its music
/// folders change.
pub type PlaceRoots = Arc<Mutex<fades_library::received::Roots>>;

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            name: "Fades".into(),
            gate: None,
            pacer: None,
            bind: SocketAddr::from(([0, 0, 0, 0], 0)),
            max_connections: 16,
            max_per_address: 4,
            idle: Duration::from_secs(30),
            devices: Arc::new(AtomicBool::new(true)),
            outgoing: Outgoing::new(),
            inbox: Inbox::new(),
            items: None,
            places: PlaceRoots::default(),
        }
    }
}

struct Shared {
    identity: Identity,
    pins: Pins,
    library: Arc<Mutex<Library>>,
    options: ServerOptions,
    pairing: Mutex<Option<PairingSession>>,
    stop: StopFlag,
    /// Where each open connection comes from.
    active: Mutex<Vec<IpAddr>>,
    served: AtomicU64,
    refused: AtomicU64,
    pairings: AtomicU64,
    last_pull: Mutex<Option<(std::time::SystemTime, String)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
pub struct Server {
    shared: Arc<Shared>,
    addr: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared(..)")
    }
}

impl Server {
    /// Binds and starts the accept thread. The library is shared with the
    /// app: it is locked for one batch at a time.
    pub fn start(
        identity: Identity,
        pins: Pins,
        library: Arc<Mutex<Library>>,
        options: ServerOptions,
        stop: StopFlag,
    ) -> Result<Self> {
        let listener = TcpListener::bind(options.bind)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            identity,
            pins,
            library,
            options,
            pairing: Mutex::new(None),
            stop,
            active: Mutex::new(Vec::new()),
            served: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            pairings: AtomicU64::new(0),
            last_pull: Mutex::new(None),
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("wifisync-server".into())
            .spawn(move || accept_loop(&listener, &worker))?;
        Ok(Self {
            shared,
            addr,
            thread: Some(thread),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.shared.identity.fingerprint()
    }

    /// Opens a pairing: a fresh secret (replacing any earlier one) and the
    /// payload for the QR code. `host` is the address the tablet should use.
    pub fn offer_pairing(&self, host: &str) -> PairingPayload {
        let secret = Secret::random();
        *lock(&self.shared.pairing) = Some(PairingSession::new(secret.clone(), Instant::now()));
        PairingPayload {
            host: host.to_string(),
            port: self.addr.port(),
            secret,
            fingerprint: self.fingerprint(),
        }
    }

    /// What the server has done so far.
    pub fn stats(&self) -> ServerStats {
        ServerStats {
            connections: lock(&self.shared.active).len(),
            pulls_served: self.shared.served.load(Ordering::SeqCst),
            pulls_refused: self.shared.refused.load(Ordering::SeqCst),
            pairings: self.shared.pairings.load(Ordering::SeqCst),
            last_pull: lock(&self.shared.last_pull).clone(),
        }
    }

    pub fn close_pairing(&self) {
        *lock(&self.shared.pairing) = None;
    }

    /// Ends the accept loop and the open connections, and waits for them.
    pub fn shutdown(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        self.shared.stop.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.finish();
    }
}

/// One open connection's place among those allowed, given back when dropped.
struct Seat {
    shared: Arc<Shared>,
    from: IpAddr,
}

impl Seat {
    /// `None`: no room, in all or for this address.
    fn take(shared: &Arc<Shared>, from: IpAddr) -> Option<Self> {
        let mut active = lock(&shared.active);
        let options = &shared.options;
        let same = active.iter().filter(|ip| **ip == from).count();
        if active.len() >= options.max_connections || same >= options.max_per_address {
            return None;
        }
        active.push(from);
        Some(Self {
            shared: Arc::clone(shared),
            from,
        })
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut active = lock(&self.shared.active);
        if let Some(at) = active.iter().position(|ip| *ip == self.from) {
            active.swap_remove(at);
        }
    }
}

fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>) {
    let mut handles: Vec<JoinHandle<()>> = Vec::new();
    while !shared.stop.is_stopped() {
        match listener.accept() {
            Ok((tcp, from)) => {
                let Some(seat) = Seat::take(shared, from.ip()) else {
                    log::warn!("wifisync: too many connections, one dropped");
                    continue;
                };
                let spawned = std::thread::Builder::new()
                    .name("wifisync-conn".into())
                    .spawn(move || {
                        if let Err(e) = serve(&seat.shared, tcp) {
                            log::debug!("wifisync: connection ended: {e}");
                        }
                    });
                match spawned {
                    Ok(handle) => handles.push(handle),
                    Err(e) => {
                        log::warn!("wifisync: cannot start a connection thread: {e}");
                    }
                }
                handles.retain(|h| !h.is_finished());
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(ACCEPT_POLL),
            Err(e) => {
                log::warn!("wifisync: accept failed: {e}");
                std::thread::sleep(ACCEPT_POLL);
            }
        }
    }
    for handle in handles {
        let _ = handle.join();
    }
}

fn send(io: &mut Box<dyn Io>, message: &Message) -> Result<()> {
    write_message(io, message)
}

/// An `answer` on an offer: `false` when the connection ends (the token is
/// not one this device may answer: the same `not_found` for every reason).
fn answer_offer(
    shared: &Shared,
    io: &mut Box<dyn Io>,
    peer: &Fingerprint,
    bound: &Mutex<Option<String>>,
    token: &str,
    answer: &str,
    reason: &str,
) -> Result<bool> {
    let now = Instant::now();
    if !shared
        .options
        .outgoing
        .answer(token, peer, answer, reason, now)
    {
        send(io, &Message::error("not_found", items::NOT_AVAILABLE))?;
        return Ok(false);
    }
    *lock(bound) = (answer == "accept").then(|| token.to_owned());
    send(io, &Message::AnswerOk)?;
    Ok(true)
}

/// A read request (pull, file, item list, item) for `who`.
fn serve_request(
    shared: &Shared,
    io: &mut Box<dyn Io>,
    ctl: &Ctl,
    who: &Who,
    name: &str,
    request: Message,
) -> Result<()> {
    // What was offered goes at the app's pace; held to the end of the request.
    let _turn = match who {
        Who::Offer { .. } => shared.options.pacer.as_ref().map(Pacer::take),
        Who::Device => None,
    };
    match request {
        Message::Pull { cursors, batch } => {
            match serve_pull(shared, io, ctl, who, &cursors, batch)? {
                PullEnd::Served => {
                    shared.served.fetch_add(1, Ordering::SeqCst);
                    *lock(&shared.last_pull) =
                        Some((std::time::SystemTime::now(), name.to_owned()));
                }
                // Counted by `refuse`, before the client hears it.
                PullEnd::Refused => {}
            }
        }
        Message::File { uid, offset } => {
            serve_file(shared, io, ctl, who, &uid, offset)?;
        }
        Message::Items { cat } => serve_item_list(shared, io, who, &cat)?,
        Message::Item { cat, name } => serve_item(shared, io, ctl, who, &cat, &name)?,
        _ => {}
    }
    Ok(())
}

fn serve(shared: &Shared, tcp: TcpStream) -> Result<()> {
    // The accepted socket must block (it inherits nothing from the listener
    // on most systems, but make it certain).
    tcp.set_nonblocking(false)?;
    // Where the other side is comes from the connection, never from a message.
    let remote = tcp.peer_addr().map_or_default(|a| a.ip().to_string());
    let tls::Secured { mut io, peer } =
        tls::accept(&shared.identity, tcp, HANDSHAKE_TIMEOUT, &|| {
            shared.stop.is_stopped()
        })?;
    // The token of the offer this connection took (by `answer accept`): it
    // reads that offer and nothing else, and ends the moment the offer does
    // (cancelled, expired, finished).
    let bound: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let (held, outgoing) = (Arc::clone(&bound), shared.options.outgoing.clone());
    let ctl =
        Ctl::new(shared.stop.clone(), shared.options.idle).with_revoked(Revoked::new(move || {
            lock(&held)
                .as_deref()
                .is_some_and(|t| outgoing.scope_for(t, &peer, Instant::now()).is_none())
        }));

    let Message::Hello { v, min, name } = read_message(&mut io, &ctl)? else {
        send(&mut io, &Message::error("protocol", "expected hello"))?;
        return Err(Error::Protocol("no hello".into()));
    };
    if negotiate(PROTOCOL_VERSION, MIN_PROTOCOL_VERSION, v, min).is_none() {
        send(
            &mut io,
            &Message::error("version", "no common protocol version"),
        )?;
        return Err(Error::Protocol("no common protocol version".into()));
    }
    send(&mut io, &Message::hello(&shared.options.name))?;

    loop {
        let message = match read_message(&mut io, &ctl) {
            Err(Error::Closed) => return Ok(()),
            Err(e) => return Err(e),
            Ok(message) => message,
        };
        match message {
            Message::Pair { proof, role } => {
                if !pair(shared, &proof, &role, &peer, &name) {
                    send(&mut io, &Message::error("pairing", "pairing refused"))?;
                    return Ok(());
                }
                send(&mut io, &Message::PairOk)?;
            }
            Message::Offer {
                token,
                kind,
                title,
                count,
                bytes,
                audio,
                port,
            } => {
                let raw = RawOffer {
                    token,
                    kind,
                    title,
                    count,
                    bytes,
                    audio,
                    port,
                };
                take_offer(shared, &mut io, &peer, &name, &remote, &raw)?;
            }
            Message::Answer {
                token,
                answer,
                reason,
            } => {
                if !answer_offer(shared, &mut io, &peer, &bound, &token, &answer, &reason)? {
                    return Ok(());
                }
            }
            request @ (Message::Pull { .. }
            | Message::File { .. }
            | Message::Items { .. }
            | Message::Item { .. }) => {
                let Some(who) = who_of(shared, &peer, &bound) else {
                    return unpaired(&mut io);
                };
                serve_request(shared, &mut io, &ctl, &who, &name, request)?;
            }
            _ => send(
                &mut io,
                &Message::error("unsupported", "message not understood"),
            )?,
        }
    }
}

/// Puts an offer from `peer` in the inbox, when Receive is on. The sender
/// is told only `ok` or `declined`: a refusal says nothing about why.
fn take_offer(
    shared: &Shared,
    io: &mut Box<dyn Io>,
    peer: &Fingerprint,
    name: &str,
    remote: &str,
    raw: &RawOffer,
) -> Result<()> {
    match shared
        .options
        .inbox
        .offer(*peer, name, remote, raw, Instant::now())
    {
        Ok(()) => send(io, &Message::OfferOk),
        Err(reason) => {
            log::debug!("wifisync: an offer was not taken: {reason:?}");
            send(
                io,
                &Message::error("declined", "this device does not take the offer"),
            )
        }
    }
}

/// Who a connection is: a device of the owner (full rights, when the switch
/// is on and it is pinned), or the receiver of one offer (its scope, looked
/// up now). An offer binding is the narrower right and wins.
fn who_of(shared: &Shared, peer: &Fingerprint, bound: &Mutex<Option<String>>) -> Option<Who> {
    if let Some(token) = lock(bound).clone() {
        let scope = shared
            .options
            .outgoing
            .scope_for(&token, peer, Instant::now())?;
        return Some(Who::Offer { scope });
    }
    (shared.options.devices.load(Ordering::SeqCst) && shared.pins.contains(peer))
        .then_some(Who::Device)
}

/// Who a request is served for: the whole library, or one offer's scope.
#[derive(Clone)]
enum Who {
    Device,
    Offer { scope: Scope },
}

fn unpaired(io: &mut Box<dyn Io>) -> Result<()> {
    send(io, &Message::error("unpaired", "this device is not paired"))
}

/// Handles a `pair` message: `true` when the peer is paired (or was already
/// and asks for what it is). Only while the devices switch is on, and only
/// with the device code: the old guest role is refused.
fn pair(shared: &Shared, proof: &str, role: &str, peer: &Fingerprint, name: &str) -> bool {
    if !shared.options.devices.load(Ordering::SeqCst) || role == "guest" {
        return false;
    }
    shared.pins.contains(peer) || try_pair(shared, proof, peer, name)
}

/// Checks the proof against the open pairing and, when right, pins the peer.
fn try_pair(shared: &Shared, proof: &str, peer: &Fingerprint, name: &str) -> bool {
    let mut guard = lock(&shared.pairing);
    let Some(session) = guard.as_mut() else {
        log::warn!("wifisync: a pairing came in but none is open");
        return false;
    };
    match session.verify(proof, peer, &shared.identity.fingerprint(), Instant::now()) {
        Ok(()) => {
            shared.pins.add(*peer, name);
            shared.pairings.fetch_add(1, Ordering::SeqCst);
            log::info!("wifisync: paired with {name}");
            true
        }
        Err(e) => {
            log::warn!("wifisync: pairing refused: {e}");
            false
        }
    }
}

/// How a pull ended, when it ended without an error.
enum PullEnd {
    Served,
    /// The gate said no, before the first batch or between two.
    Refused,
}

/// Tells the client why nothing is given out now. The refusal is counted
/// first, so the stats already say so when the client hears it.
fn refuse(shared: &Shared, io: &mut Box<dyn Io>, reason: &str) -> Result<PullEnd> {
    shared.refused.fetch_add(1, Ordering::SeqCst);
    send(io, &Message::error("busy", reason))?;
    Ok(PullEnd::Refused)
}

/// Why `who` is refused now: only a full sync of one of the owner's devices
/// waits for the set (the gate); what was offered is served.
fn gate_for(shared: &Shared, who: &Who) -> Option<String> {
    match who {
        Who::Device => shared.options.gate.as_ref().and_then(Gate::check),
        Who::Offer { .. } => None,
    }
}

/// The next batch of `table` for `who`, read in one step with the scope it
/// is cut by: an offer's scope is made from its playlists now, inside the
/// same lock as the read.
fn next_batch(
    shared: &Shared,
    who: &Who,
    table: Table,
    cursor: i64,
    limit: usize,
) -> Result<fades_library::remote::ExportBatch> {
    let roots = lock(&shared.options.places).clone();
    let library = lock(&shared.library);
    match who {
        Who::Device => Ok(library.export_in(table, cursor, limit, None, &roots)?),
        Who::Offer { scope, .. } => {
            let scope = library.shared_scope(scope.playlists())?;
            Ok(library.export_in(table, cursor, limit, Some(&scope), &roots)?)
        }
    }
}

fn serve_pull(
    shared: &Shared,
    io: &mut Box<dyn Io>,
    ctl: &Ctl,
    who: &Who,
    cursors: &std::collections::BTreeMap<String, i64>,
    batch: usize,
) -> Result<PullEnd> {
    let rows = if batch == 0 {
        DEFAULT_BATCH_ROWS
    } else {
        batch.min(MAX_BATCH_ROWS)
    };
    for table in Table::ALL {
        let mut cursor = cursors.get(table.as_str()).copied().unwrap_or(0);
        loop {
            if ctl.ended() {
                return Err(Error::Stopped);
            }
            // Sync is never to run during a set: asked before every batch,
            // so a deck started mid-pull ends it.
            if let Some(reason) = gate_for(shared, who) {
                return refuse(shared, io, &reason);
            }
            // A smart list's whole membership is one step of its own: the
            // cursor counts lists, not rows.
            let limit = if table == Table::Smart {
                MAX_BATCH_ROWS
            } else {
                rows
            };
            let exported = next_batch(shared, who, table, cursor, limit)?;
            if exported.rows.is_empty() {
                break;
            }
            cursor = exported.next;
            send(
                io,
                &Message::Batch {
                    table: table.as_str().to_string(),
                    rows: exported.rows,
                    next: exported.next,
                },
            )?;
        }
    }
    send(io, &Message::Done)?;
    Ok(PullEnd::Served)
}

/// Gives one audio file: the track is found by its identity in this
/// library (never by a path), then streamed in raw chunks from `offset`,
/// the SHA-256 of the whole file going last. Nothing is held in memory but
/// one chunk, and the library is not locked while the file goes out. The
/// gate is asked before the file and before every chunk, so a deck that
/// starts mid-transfer ends it.
fn serve_file(
    shared: &Shared,
    io: &mut Box<dyn Io>,
    ctl: &Ctl,
    who: &Who,
    uid: &str,
    offset: u64,
) -> Result<PullEnd> {
    let gate = || gate_for(shared, who);
    if let Some(reason) = gate() {
        return refuse(shared, io, &reason);
    }
    let missing = |io: &mut Box<dyn Io>, text: &str| {
        send(io, &Message::error("not_found", text)).map(|()| PullEnd::Served)
    };
    if !audio::valid_uid(uid) {
        return missing(io, "this track's audio is not available");
    }
    // An offer's file is looked up among the tracks of its playlists only; a
    // track outside them gets the same answer as an unknown one.
    let found = {
        let library = lock(&shared.library);
        match who {
            Who::Device => library.audio_file_of(uid),
            Who::Offer { scope, .. } => library
                .shared_scope(scope.playlists())
                .and_then(|scope| library.shared_audio_file_of(uid, &scope)),
        }
    };
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            log::warn!("wifisync: cannot look up a track: {e}");
            None
        }
    };
    let Some(path) = found else {
        return missing(io, "this track's audio is not available");
    };
    // A file written to since it was identified (its tags, say) is not the
    // identity listed: say so, and the library works the identity out again
    // for the next listing.
    let holds = lock(&shared.library)
        .uid_still_holds(uid, &path)
        .unwrap_or(true);
    if !holds {
        return send(
            io,
            &Message::error(
                "changed",
                "the file was edited on the computer after it was listed",
            ),
        )
        .map(|()| PullEnd::Served);
    }
    let Ok(mut file) = std::fs::File::open(&path) else {
        return missing(io, "this track's audio cannot be read");
    };
    let Ok(size) = file.metadata().map(|m| m.len()) else {
        return missing(io, "this track's audio cannot be read");
    };
    let offset = if offset > size { 0 } else { offset };
    send(
        io,
        &Message::FileInfo {
            uid: uid.to_owned(),
            size,
            offset,
            ext: audio::ext_of(&path),
        },
    )?;
    let mut refused = None;
    let sha256 = audio::stream_hashed(&mut file, size, offset, |chunk| {
        debug_assert!(chunk.len() <= CHUNK);
        // An offer cancelled mid-file ends it here (`ended` asks the offers).
        if ctl.ended() {
            return Err(Error::Stopped);
        }
        if let Some(reason) = gate() {
            refused = Some(reason);
            return Err(Error::Stopped);
        }
        write_blob(io, chunk, false)
    });
    if let Some(reason) = refused {
        return refuse(shared, io, &reason);
    }
    send(
        io,
        &Message::FileEnd {
            uid: uid.to_owned(),
            sha256: sha256?,
        },
    )?;
    Ok(PullEnd::Served)
}

/// The source to read items from, when `who` may read the category at all:
/// a device of the owner any known category, an offer only the mappings
/// (and then only its one table). `None` is answered `not_found`.
fn item_source<'a>(shared: &'a Shared, who: &Who, cat: &str) -> Option<&'a Items> {
    let allowed = match who {
        Who::Device => items::CATEGORIES.contains(&cat),
        Who::Offer { scope, .. } => {
            cat == items::CAT_MAPPINGS && matches!(scope, Scope::Mapping(_))
        }
    };
    allowed.then_some(())?;
    shared.options.items.as_ref()
}

fn serve_item_list(shared: &Shared, io: &mut Box<dyn Io>, who: &Who, cat: &str) -> Result<()> {
    if let Some(reason) = gate_for(shared, who) {
        refuse(shared, io, &reason)?;
        return Ok(());
    }
    let Some(source) = item_source(shared, who, cat) else {
        return send(io, &Message::error("not_found", items::NOT_AVAILABLE));
    };
    let mut listed: Vec<ItemInfo> = match who {
        Who::Device => source.list(cat),
        // An offer lists the one table in it, from the copies made fit to share.
        Who::Offer { scope, .. } => {
            let mut shared_now = source.list_shared();
            shared_now.retain(|i| scope.allows_mapping(&i.name));
            shared_now
        }
    };
    listed.truncate(items::MAX_ITEMS);
    send(
        io,
        &Message::ItemList {
            cat: cat.to_owned(),
            items: listed,
        },
    )
}

fn serve_item(
    shared: &Shared,
    io: &mut Box<dyn Io>,
    ctl: &Ctl,
    who: &Who,
    cat: &str,
    name: &str,
) -> Result<()> {
    if let Some(reason) = gate_for(shared, who) {
        refuse(shared, io, &reason)?;
        return Ok(());
    }
    let missing =
        |io: &mut Box<dyn Io>| send(io, &Message::error("not_found", items::NOT_AVAILABLE));
    let Some(source) = item_source(shared, who, cat) else {
        return missing(io);
    };
    // An offer's name is the one table in it.
    let shared_ok = match who {
        Who::Device => true,
        Who::Offer { scope, .. } => scope.allows_mapping(name),
    };
    if !shared_ok || !items::valid_name(name) {
        return missing(io);
    }
    let found = match who {
        Who::Device => source.read(cat, name),
        Who::Offer { .. } => source.read_shared(name),
    };
    let Some(bytes) = found else {
        return missing(io);
    };
    if bytes.len() as u64 > items::MAX_ITEM_BYTES {
        return missing(io);
    }
    items::send_item(io, cat, name, &bytes, || ctl.ended())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_cannot_take_every_place() {
        let shared = Arc::new(Shared {
            identity: Identity::generate().unwrap(),
            pins: Pins::new(),
            library: Arc::new(Mutex::new(Library::open_in_memory().unwrap())),
            options: ServerOptions {
                max_connections: 3,
                max_per_address: 2,
                ..ServerOptions::default()
            },
            pairing: Mutex::new(None),
            stop: StopFlag::new(),
            active: Mutex::new(Vec::new()),
            served: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            pairings: AtomicU64::new(0),
            last_pull: Mutex::new(None),
        });
        let [silent, friend, third] = [1, 2, 3].map(|n| IpAddr::from([127, 0, 0, n]));
        let first = Seat::take(&shared, silent).unwrap();
        let _second = Seat::take(&shared, silent).unwrap();
        assert!(Seat::take(&shared, silent).is_none(), "its share is full");
        let _friend = Seat::take(&shared, friend).expect("room for others");
        assert!(Seat::take(&shared, third).is_none(), "full in all");
        drop(first);
        assert!(Seat::take(&shared, third).is_some(), "a place given back");
    }
}

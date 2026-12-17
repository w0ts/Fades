//! The tablet's side: pairs with a desktop from its QR code, then pulls its
//! library into the read-only `remote_*` tables. Blocking, ended by a
//! [`StopFlag`]. A cut connection is resumed from the stored cursors.

use std::collections::BTreeMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use fades_library::Library;
use fades_library::remote::Table;

use crate::identity::{Fingerprint, Identity};
use crate::offers::RawOffer;
use crate::pairing::PairingPayload;
use crate::pins::Pins;
use crate::stop::StopFlag;
use crate::tls::{self, Io};
use crate::wire::{
    Ctl, DEFAULT_BATCH_ROWS, MIN_PROTOCOL_VERSION, Message, PROTOCOL_VERSION, negotiate,
    read_message, write_message,
};
use crate::{Error, Result};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// A desktop to pull from: where it is and the certificate it must show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub host: String,
    pub port: u16,
    pub fingerprint: Fingerprint,
}

/// A device that is now pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub fingerprint: Fingerprint,
    pub name: String,
}

/// How far a pull is, told after every stored batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// The table the last batch belonged to.
    pub table: String,
    /// Rows stored so far in that table (over all connections of this pull).
    pub table_rows: usize,
    /// Rows stored so far, all tables together.
    pub total_rows: usize,
    pub batches: usize,
    /// The connection in use (1 until one is cut).
    pub attempt: u32,
}

/// What a pull tells its caller after each batch. Runs on the pulling
/// thread, so it must be quick (store a number, wake the screen).
#[derive(Clone, Default)]
pub struct ProgressFn(Option<ProgressCallback>);

type ProgressCallback = Arc<dyn Fn(&Progress) + Send + Sync>;

impl ProgressFn {
    pub fn new(f: impl Fn(&Progress) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(f)))
    }

    fn tell(&self, progress: &Progress) {
        if let Some(f) = &self.0 {
            f(progress);
        }
    }
}

impl std::fmt::Debug for ProgressFn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "ProgressFn(..)"
        } else {
            "ProgressFn(none)"
        })
    }
}

/// The error a desktop's `error` message stands for.
pub(crate) fn refusal(code: &str, message: String) -> Error {
    match code {
        "busy" => Error::Busy(message),
        "unpaired" => Error::Unpaired,
        _ => Error::Refused(message),
    }
}

#[derive(Debug, Clone)]
pub struct PullOptions {
    /// Rows asked for per batch (the server clamps it).
    pub batch: usize,
    /// Reconnections after a cut connection before giving up.
    pub retries: u32,
    pub retry_delay: Duration,
    /// Continue an earlier pull that did not finish (after the app was
    /// closed) instead of starting from the beginning.
    pub resume_incomplete: bool,
    /// The peer is a person who sent playlists to this device (the person
    /// accepted their offer), not a computer of its owner: its rows are
    /// stored as a giver's.
    pub giver: bool,
    /// Told after every stored batch.
    pub progress: ProgressFn,
}

impl Default for PullOptions {
    fn default() -> Self {
        Self {
            batch: DEFAULT_BATCH_ROWS,
            retries: 5,
            retry_delay: Duration::from_millis(500),
            resume_incomplete: false,
            giver: false,
            progress: ProgressFn::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullReport {
    /// The device id the rows are stored under (the desktop's fingerprint, hex).
    pub device: String,
    /// Connections used (1 when nothing was cut).
    pub attempts: u32,
    pub batches: usize,
    /// Rows stored per table name.
    pub stored: BTreeMap<String, usize>,
    pub skipped: usize,
}

#[derive(Debug)]
pub struct Client {
    identity: Identity,
    pins: Pins,
    name: String,
    stop: StopFlag,
    idle: Duration,
    /// The one-time token of an offer being taken: every connection
    /// presents it first (`accept`) and then reads the offer and only it.
    token: Option<String>,
}

pub(crate) struct Session {
    pub(crate) io: Box<dyn Io>,
    peer_name: String,
    pub(crate) ctl: Ctl,
    /// The protocol version both sides speak on this connection.
    pub(crate) version: u32,
}

impl Client {
    pub fn new(identity: Identity, pins: Pins, name: &str, stop: StopFlag) -> Self {
        Self {
            identity,
            pins,
            name: name.to_string(),
            stop,
            idle: Duration::from_secs(30),
            token: None,
        }
    }

    /// A client that takes the offer with this token from its sender.
    #[must_use]
    pub fn with_token(mut self, token: &str) -> Self {
        self.token = Some(token.to_owned());
        self
    }

    pub fn pins(&self) -> &Pins {
        &self.pins
    }

    pub(crate) fn stop_flag(&self) -> &StopFlag {
        &self.stop
    }

    /// "Forget this device".
    pub fn forget(&self, fingerprint: &Fingerprint) -> bool {
        self.pins.forget(fingerprint)
    }

    pub(crate) fn open(&self, host: &str, port: u16, expected: Fingerprint) -> Result<Session> {
        let addrs: Vec<_> = (host, port)
            .to_socket_addrs()
            .map_err(|_| Error::NoAddress(host.to_string()))?
            .collect();
        let mut last = Error::NoAddress(host.to_string());
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
                Ok(tcp) => return self.handshake(tcp, expected),
                Err(e) => last = e.into(),
            }
        }
        Err(last)
    }

    fn handshake(&self, tcp: TcpStream, expected: Fingerprint) -> Result<Session> {
        let tls::Secured { mut io, peer } =
            tls::connect(&self.identity, expected, tcp, HANDSHAKE_TIMEOUT, &|| {
                self.stop.is_stopped()
            })?;
        debug_assert_eq!(
            peer, expected,
            "the verifier accepts only the expected certificate"
        );
        let ctl = Ctl::new(self.stop.clone(), self.idle);
        write_message(&mut io, &Message::hello(&self.name))?;
        match read_message(&mut io, &ctl)? {
            Message::Hello { v, min, name } => {
                let version = negotiate(PROTOCOL_VERSION, MIN_PROTOCOL_VERSION, v, min)
                    .ok_or_else(|| Error::Protocol("no common protocol version".into()))?;
                let mut session = Session {
                    io,
                    peer_name: name,
                    ctl,
                    version,
                };
                if let Some(token) = &self.token {
                    Self::present(&mut session, token, "accept", "")?;
                }
                Ok(session)
            }
            Message::Error { code, message } => Err(refusal(&code, message)),
            _ => Err(Error::Protocol("expected hello".into())),
        }
    }

    /// Sends the receiver's answer to an offer and waits for the sender's ok.
    fn present(session: &mut Session, token: &str, answer: &str, reason: &str) -> Result<()> {
        write_message(
            &mut session.io,
            &Message::Answer {
                token: token.to_owned(),
                answer: answer.to_owned(),
                reason: reason.to_owned(),
            },
        )?;
        match read_message(&mut session.io, &session.ctl)? {
            Message::AnswerOk => Ok(()),
            Message::Error { code, message } => Err(refusal(&code, message)),
            _ => Err(Error::Protocol("expected answer_ok".into())),
        }
    }

    /// Tells the sender what became of its offer: `decline`, `done` or
    /// `failed`. The sender is reached at `peer` and must show `peer`'s
    /// fingerprint, and the token must be the one of that offer.
    pub fn answer(&self, peer: &Peer, token: &str, answer: &str, reason: &str) -> Result<()> {
        let mut session = self.open(&peer.host, peer.port, peer.fingerprint)?;
        Self::present(&mut session, token, answer, reason)
    }

    /// Offers something to the receiver at `peer` (its fingerprint, from
    /// Bonjour, is the one its certificate must show). `Ok` means it was put
    /// in the receiver's queue, nothing more.
    pub fn offer(&self, peer: &Peer, token: &str, port: u16, what: &RawOffer) -> Result<()> {
        let mut session = self.open(&peer.host, peer.port, peer.fingerprint)?;
        write_message(
            &mut session.io,
            &Message::Offer {
                token: token.to_owned(),
                kind: what.kind.clone(),
                title: what.title.clone(),
                count: what.count,
                bytes: what.bytes,
                audio: what.audio,
                port,
            },
        )?;
        match read_message(&mut session.io, &session.ctl)? {
            Message::OfferOk => Ok(()),
            Message::Error { code, message } => Err(refusal(&code, message)),
            _ => Err(Error::Protocol("expected offer_ok".into())),
        }
    }

    /// Pairs with the desktop that showed the QR code and pins it. The
    /// connection accepts only the certificate the QR names, so a device in
    /// the middle is refused before anything is sent.
    pub fn pair(&self, payload: &PairingPayload) -> Result<PairedDevice> {
        let mut session = self.open(&payload.host, payload.port, payload.fingerprint)?;
        let proof = payload
            .secret
            .proof(&self.identity.fingerprint(), &payload.fingerprint);
        let role = String::new();
        write_message(&mut session.io, &Message::Pair { proof, role })?;
        match read_message(&mut session.io, &session.ctl)? {
            Message::PairOk => {
                self.pins.add(payload.fingerprint, &session.peer_name);
                Ok(PairedDevice {
                    fingerprint: payload.fingerprint,
                    name: session.peer_name,
                })
            }
            Message::Error { code, message } => Err(refusal(&code, message)),
            _ => Err(Error::Protocol("expected pair_ok".into())),
        }
    }

    /// Pulls the desktop's library into `library`'s `remote_*` tables.
    /// The desktop must be pinned (`pair` first). A cut connection is
    /// retried from the cursors already stored; every other error is final.
    pub fn pull(
        &self,
        peer: &Peer,
        library: &mut Library,
        options: &PullOptions,
    ) -> Result<PullReport> {
        if !self.pins.contains(&peer.fingerprint) {
            return Err(Error::Unpaired);
        }
        let device = peer.fingerprint.to_hex();
        let incomplete = library.remote_complete(&device)? == Some(false);
        let mut fresh = !(options.resume_incomplete && incomplete);
        let mut report = PullReport {
            device: device.clone(),
            ..PullReport::default()
        };
        loop {
            report.attempts += 1;
            let outcome =
                self.open(&peer.host, peer.port, peer.fingerprint)
                    .and_then(|mut session| {
                        Self::pull_once(&mut session, library, &device, fresh, options, &mut report)
                    });
            match outcome {
                Ok(()) => return Ok(report),
                Err(e) if e.is_retryable() && report.attempts <= options.retries => {
                    log::info!("wifisync: connection lost ({e}), resuming");
                    fresh = false;
                    self.wait(options.retry_delay)?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub(crate) fn wait(&self, delay: Duration) -> Result<()> {
        let step = Duration::from_millis(50);
        let mut left = delay;
        while !left.is_zero() {
            if self.stop.is_stopped() {
                return Err(Error::Stopped);
            }
            let now = step.min(left);
            std::thread::sleep(now);
            left -= now;
        }
        Ok(())
    }

    fn pull_once(
        session: &mut Session,
        library: &mut Library,
        device: &str,
        fresh: bool,
        options: &PullOptions,
        report: &mut PullReport,
    ) -> Result<()> {
        library.remote_begin(device, &session.peer_name, fresh)?;
        library.remote_set_role(
            device,
            if options.giver {
                fades_library::remote::ROLE_GIVER
            } else {
                fades_library::remote::ROLE_COMPUTER
            },
        )?;
        let cursors = library.remote_cursors(device)?;
        write_message(
            &mut session.io,
            &Message::Pull {
                cursors,
                batch: options.batch,
            },
        )?;
        loop {
            match read_message(&mut session.io, &session.ctl)? {
                Message::Batch { table, rows, next } => {
                    let Some(known) = Table::parse(&table) else {
                        log::debug!("wifisync: skipped a table of a later version");
                        continue;
                    };
                    let done = library.remote_import_batch(device, known, &rows, next)?;
                    report.batches += 1;
                    report.skipped += done.skipped;
                    let in_table = report.stored.entry(table.clone()).or_default();
                    *in_table += done.stored;
                    options.progress.tell(&Progress {
                        table,
                        table_rows: *in_table,
                        total_rows: report.stored.values().sum(),
                        batches: report.batches,
                        attempt: report.attempts,
                    });
                }
                Message::Done => {
                    library.remote_finish(device)?;
                    return Ok(());
                }
                Message::Error { code, message } => return Err(refusal(&code, message)),
                _ => {}
            }
        }
    }
}

//! The listener of Fades Share: while Receive is on (or an offer made here
//! is open) a server on a worker thread of its own takes offers that come in
//! and gives what was offered to the person who accepted it, and Bonjour
//! announces it as a receiver while Receive is on. Nothing here runs
//! otherwise.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fades_library::Library;
use fades_wifisync::{
    Gate, Identity, Inbox, Items, Outgoing, Pacer, Pins, Server, ServerOptions, StopFlag,
};

use crate::background_pace::{self, Pace};

use super::transport::{Announcement, Transport};
use super::{Config, LibrarySource, rules};

/// The shared parts of the app that the server reads (see
/// `fades_wifisync::ServerOptions`).
pub(crate) struct Shared {
    pub outgoing: Outgoing,
    pub inbox: Inbox,
    pub items: Items,
    pub places: fades_wifisync::PlaceRoots,
}

#[derive(Debug)]
pub(crate) struct Host {
    server: Server,
    /// Announced as a receiver of offers (only while Receive is on).
    receiver: Option<Announcement>,
}

impl Host {
    pub fn start(
        config: &Config,
        identity: &Identity,
        name: &str,
        playing: &Arc<AtomicBool>,
        pace: &Pace,
        shared: Shared,
    ) -> Result<Self, String> {
        let library = match &config.library {
            LibrarySource::File(path) => Arc::new(Mutex::new(
                Library::open(path).map_err(|e| format!("Cannot open the library: {e}"))?,
            )),
            LibrarySource::Shared(shared) => Arc::clone(shared),
        };
        let deck = Arc::clone(playing);
        let pace = pace.clone();
        let options = ServerOptions {
            name: name.to_owned(),
            bind: config.bind,
            // Only a full sync of one of the person's devices waits for the set.
            gate: Some(Gate::new(move || {
                rules::refusal_reason(deck.load(Ordering::Relaxed))
            })),
            // What was shared goes during the set too, as background work:
            // one turn among the analysis, the measures and the rescan, at
            // the lowest priority while it plays.
            pacer: Some(Pacer::new(move || background_pace::low_turn(&pace))),
            outgoing: shared.outgoing,
            inbox: shared.inbox,
            items: Some(shared.items),
            places: shared.places,
            // No device ever reads the library as its owner's: only the
            // token of an accepted offer opens anything.
            devices: Arc::new(AtomicBool::new(false)),
            ..ServerOptions::default()
        };
        let server = Server::start(
            identity.clone(),
            Pins::new(),
            library,
            options,
            StopFlag::new(),
        )
        .map_err(|e| format!("Cannot listen: {e}"))?;
        log::info!("wifi sync: listening on port {}", server.addr().port());
        Ok(Self {
            server,
            receiver: None,
        })
    }

    /// Announces this host as a receiver only while Receive is on.
    pub fn announce(&mut self, config: &Config, name: &str, receive: bool) {
        if !config.bonjour {
            return;
        }
        if !receive {
            self.receiver = None;
        } else if self.receiver.is_none() {
            let label = rules::host_label(name);
            let (port, fingerprint) = (self.server.addr().port(), self.server.fingerprint());
            self.receiver = Transport::Lan.announce(name, &label, port, &fingerprint);
        }
    }

    pub fn end_announcement(&mut self) {
        self.receiver = None;
    }

    pub fn announced_receiver(&self) -> bool {
        self.receiver.is_some()
    }

    pub fn port(&self) -> u16 {
        self.server.addr().port()
    }
}

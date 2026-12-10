//! How a receiver is announced and how senders find receivers. Today there
//! is one way, the local network with Bonjour (`_fades-share._tcp`); the
//! enum is where another way (a no-Wi-Fi "Nearby" link between Apple
//! devices) is added later, with its own switch. Nothing else in the app
//! names Bonjour for send and accept.

use std::time::Duration;

use fades_wifisync::Fingerprint;
use fades_wifisync::discovery::{Advertiser, Browser, Found};

/// A way devices reach each other for send and accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    /// The same Wi-Fi network, found with Bonjour.
    Lan,
}

/// A receiver being announced. Dropping it stops the announcement.
#[derive(Debug)]
pub(crate) struct Announcement {
    /// Kept only so that dropping the announcement stops it.
    _up: Advertiser,
}

/// Looks for receivers until dropped.
#[derive(Debug)]
pub(crate) enum Finder {
    Lan(Browser),
}

impl Transport {
    /// Starts announcing this device as a receiver, listening on `port`.
    pub fn announce(
        self,
        name: &str,
        host_label: &str,
        port: u16,
        fingerprint: &Fingerprint,
    ) -> Option<Announcement> {
        match self {
            Self::Lan => Advertiser::start_share(name, host_label, port, fingerprint)
                .map_err(|e| log::warn!("wifi sync: not announced as a receiver: {e}"))
                .ok()
                .map(|up| Announcement { _up: up }),
        }
    }

    /// Starts looking for receivers.
    pub fn find(self) -> Result<Finder, String> {
        match self {
            Self::Lan => Browser::start_share()
                .map(Finder::Lan)
                .map_err(|e| e.to_string()),
        }
    }
}

impl Finder {
    /// The next receiver seen, waiting up to `timeout`.
    pub fn next(&self, timeout: Duration) -> Option<Found> {
        match self {
            Self::Lan(browser) => browser.next(timeout),
        }
    }
}

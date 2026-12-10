//! The browse for nearby devices, which runs only while the Add device
//! dialog is open: it starts with the dialog and stops when it closes (the
//! session is dropped on its own thread, so closing never waits). It
//! browses only: this device is not announced by it, whatever Discoverable
//! says.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use fades_bep::MdnsTransport;
use fades_bep::mdns::Found;
#[cfg(all(not(test), not(any(target_os = "ios", target_os = "macos"))))]
use fades_bep::mdns::SystemMdns;

/// The transport for a browse on this platform: the system's Bonjour on iOS and macOS,
/// `mdns-sd` elsewhere; in tests one that hears nothing (no network).
#[cfg(all(not(test), not(any(target_os = "ios", target_os = "macos"))))]
pub(crate) fn default_transport() -> Arc<dyn MdnsTransport> {
    Arc::new(SystemMdns)
}

#[cfg(all(not(test), any(target_os = "ios", target_os = "macos")))]
pub(crate) fn default_transport() -> Arc<dyn MdnsTransport> {
    Arc::new(super::bonjour_dnssd::Bonjour)
}

#[cfg(test)]
pub(crate) fn default_transport() -> Arc<dyn MdnsTransport> {
    Arc::new(Feed(Arc::new(Scripted::default())))
}

/// A transport for tests: it never touches the network and hears what the
/// test puts in `found`.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct Scripted {
    pub found: std::sync::Mutex<std::collections::VecDeque<Found>>,
    /// How many browses were started.
    pub starts: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
struct ScriptedSession(Arc<Scripted>);

/// The transport over what the test scripted.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Feed(pub Arc<Scripted>);

#[cfg(test)]
impl MdnsTransport for Feed {
    fn start(
        &self,
        _advert: &fades_bep::mdns::Advert,
    ) -> fades_bep::Result<Box<dyn fades_bep::mdns::MdnsSession>> {
        Err(fades_bep::Error::Config("scripted: browse only".to_owned()))
    }

    fn browse(&self) -> fades_bep::Result<Box<dyn fades_bep::mdns::MdnsSession>> {
        self.0.starts.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(ScriptedSession(Arc::clone(&self.0))))
    }
}

#[cfg(test)]
impl fades_bep::mdns::MdnsSession for ScriptedSession {
    fn next(&mut self, wait: Duration) -> Option<Found> {
        let next = self.0.found.lock().ok().and_then(|mut q| q.pop_front());
        if next.is_none() {
            std::thread::sleep(wait.min(Duration::from_millis(20)));
        }
        next
    }
}

/// A running browse; dropping it stops it.
pub(crate) struct Browse {
    found: Receiver<Found>,
    stop: Arc<AtomicBool>,
    denied: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

impl Browse {
    /// Starts browsing on its own thread.
    pub fn start(transport: Arc<dyn MdnsTransport>) -> Self {
        let (tx, found) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let denied = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let (s, d, f) = (stop.clone(), denied.clone(), failed.clone());
        let spawned = std::thread::Builder::new()
            .name("fades-nearby".to_owned())
            .spawn(move || {
                let Ok(mut session) = transport.browse() else {
                    f.store(true, Ordering::Relaxed);
                    return;
                };
                while !s.load(Ordering::Relaxed) {
                    if let Some(found) = session.next(Duration::from_millis(200))
                        && tx.send(found).is_err()
                    {
                        break;
                    }
                    d.store(session.denied(), Ordering::Relaxed);
                }
            });
        if spawned.is_err() {
            failed.store(true, Ordering::Relaxed);
        }
        Self {
            found,
            stop,
            denied,
            failed,
        }
    }

    /// What was heard since the last call.
    pub fn heard(&self) -> Vec<Found> {
        self.found.try_iter().collect()
    }

    /// The system refuses this app the local network.
    pub fn denied(&self) -> bool {
        self.denied.load(Ordering::Relaxed)
    }

    /// The browse could not start.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Browse {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl std::fmt::Debug for Browse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browse").finish_non_exhaustive()
    }
}

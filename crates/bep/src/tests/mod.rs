//! Tests against an in-process counterpart on loopback (see `peer`). No
//! outside program is involved.

mod backup_tests;
mod crash_tests;
mod engine_tests;
mod net_features;
mod net_tests;
mod peer;
mod pending_tests;
mod restore_tests;
mod sequence_tests;

use std::path::Path;
use std::time::Duration;

use crate::{CancelToken, Config, Event, Identity, Mode, Report, Result, Tuning};
use peer::Peer;

pub const FOLDER: &str = "fades-test";

pub fn fast() -> Tuning {
    Tuning {
        connect_timeout: Duration::from_secs(2),
        handshake_timeout: Duration::from_secs(5),
        ping_interval: Duration::from_secs(90),
        receive_timeout: Duration::from_secs(20),
        folder_wait: Duration::from_secs(1),
        settle: Duration::from_secs(1),
        backoff_start: Duration::from_millis(30),
        backoff_max: Duration::from_millis(100),
        max_attempts: 4,
        window_requests: 4,
        max_restore_bytes: 1 << 40,
        upgrade_interval: Duration::from_millis(300),
    }
}

pub fn config_for(peer: &Peer, dir: &Path, mode: Mode) -> Config {
    let mut config = Config::new(
        Identity::generate().unwrap(),
        peer.addr.clone(),
        peer.id,
        FOLDER,
        dir,
        mode,
    );
    config.tuning = fast();
    config
}

pub fn new_peer(opts: peer::Opts) -> Peer {
    Peer::start(Identity::generate().unwrap(), opts)
}

pub fn run_collect(config: &Config, cancel: &CancelToken) -> (Result<Report>, Vec<Event>) {
    let mut events = Vec::new();
    let result = crate::run(config, cancel, &mut |e| events.push(e));
    (result, events)
}

/// Waits up to five seconds for something another thread does.
pub fn wait_until(mut condition: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(std::time::Instant::now() < end, "timed out waiting");
        std::thread::sleep(Duration::from_millis(10));
    }
}

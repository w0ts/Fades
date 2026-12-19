//! Shutdown work that may wait on a network thread runs here: it gets a
//! limit, then is left to the process exit (which ends it anyway), so
//! quitting never waits on a peer.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// How long quitting waits for one slow stop.
pub(crate) const QUIT_WAIT: Duration = Duration::from_millis(300);

/// Runs `work` on a thread of its own and waits at most `limit` for it.
/// Gives whether it finished; a late one is left running, detached.
pub(crate) fn run_within(
    name: &str,
    limit: Duration,
    work: impl FnOnce() + Send + 'static,
) -> bool {
    let (done, finished) = channel();
    let spawned = std::thread::Builder::new()
        .name(format!("quit-{name}"))
        .spawn(move || {
            work();
            let _ = done.send(());
        });
    if spawned.is_err() {
        log::warn!("quit: {name}: no thread to stop it on");
        return false;
    }
    let started = Instant::now();
    let in_time = finished.recv_timeout(limit).is_ok();
    let ms = started.elapsed().as_millis();
    if in_time {
        log::info!("quit: {name} {ms} ms");
    } else {
        log::warn!("quit: {name} still stopping after {ms} ms, left to the exit");
    }
    in_time
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_stop_finishes_in_time() {
        assert!(run_within("quick", Duration::from_secs(5), || {}));
    }

    #[test]
    fn a_slow_stop_is_left_behind_after_the_limit() {
        let (go_on, waits) = channel::<()>();
        let in_time = run_within("slow", Duration::from_millis(50), move || {
            let _ = waits.recv_timeout(Duration::from_secs(30));
        });
        assert!(!in_time);
        assert!(go_on.send(()).is_ok(), "it is still stopping");
    }
}

//! A stop signal (`kill`, Ctrl+C in a terminal) closes Fades the way its
//! window does: settings are saved and the log records a clean close, so the
//! next start does not offer a crash report.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::Context;

/// Set once a stop signal has arrived.
#[derive(Clone, Default)]
pub struct StopSignal(Arc<AtomicBool>);

impl StopSignal {
    /// Starts listening; each signal wakes the window so it closes at once.
    pub fn listen(ctx: Context) -> Self {
        let stop = Self::default();
        listen(&stop, ctx);
        stop
    }

    pub fn received(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[cfg(unix)]
fn listen(stop: &StopSignal, ctx: Context) {
    use signal_hook::consts::{SIGINT, SIGTERM};
    match signal_hook::iterator::Signals::new([SIGTERM, SIGINT]) {
        Ok(mut signals) => {
            let flag = Arc::clone(&stop.0);
            let started = std::thread::Builder::new()
                .name("stop signal".into())
                .spawn(move || {
                    for _ in signals.forever() {
                        flag.store(true, Ordering::Relaxed);
                        ctx.request_repaint();
                    }
                });
            if let Err(e) = started {
                log::warn!("stop signals not watched: {e}");
            }
        }
        Err(e) => log::warn!("stop signals not watched: {e}"),
    }
}

#[cfg(not(unix))]
fn listen(_: &StopSignal, _: Context) {}

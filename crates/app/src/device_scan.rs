//! Listing the system's devices without making the UI wait: the audio
//! outputs are listed on a thread of their own, and a listing that stays on
//! the UI thread (MIDI ports) is timed and logged when it is slow. Listing
//! can take long while a USB device is waking up or going away.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// A listing slower than this is logged.
pub(crate) const SLOW_SCAN: Duration = Duration::from_millis(50);

/// Runs `list`, and logs how long it took when that was slow. The watchdog
/// can name it if it never ends.
pub(crate) fn timed<T>(what: &'static str, list: impl FnOnce() -> T) -> T {
    crate::audio_watch::note(what);
    let started = Instant::now();
    let listed = list();
    let took = started.elapsed();
    if took >= SLOW_SCAN {
        log::warn!("listing {what} took {} ms", took.as_millis());
    }
    listed
}

/// The audio outputs, listed every `every` on a thread of their own. The
/// thread ends when the scan is dropped.
#[derive(Debug)]
pub(crate) struct OutputScan {
    latest: Receiver<Vec<String>>,
}

impl OutputScan {
    pub(crate) fn start(every: Duration, wake: eframe::egui::Context) -> Self {
        Self::with(every, fades_engine::output_devices, move || {
            wake.request_repaint();
        })
    }

    /// `list` lists the devices; `wake` tells the UI a listing arrived.
    pub(crate) fn with(
        every: Duration,
        list: fn() -> Vec<String>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, latest) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("device-scan".into())
            .spawn(move || {
                loop {
                    let devices = timed("the audio devices", list);
                    if tx.send(devices).is_err() {
                        return;
                    }
                    wake();
                    std::thread::sleep(every);
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot start the device scan: {e}");
        }
        Self { latest }
    }

    /// The newest listing since the last call, if one arrived.
    pub(crate) fn poll(&self) -> Option<Vec<String>> {
        self.latest.try_iter().last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Vec<String> {
        vec!["Speakers".to_owned(), "S4".to_owned()]
    }

    #[test]
    fn outputs_arrive_from_the_scan_without_waiting() {
        let scan = OutputScan::with(Duration::from_millis(5), two, || {});
        let started = Instant::now();
        let mut got = None;
        while got.is_none() && started.elapsed() < Duration::from_secs(5) {
            got = scan.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(got, Some(two()));
    }

    #[test]
    fn a_slow_listing_is_still_returned() {
        let listed = timed("test", || {
            std::thread::sleep(SLOW_SCAN);
            7
        });
        assert_eq!(listed, 7);
    }
}

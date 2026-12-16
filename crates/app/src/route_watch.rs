//! Noticing that the iPad's audio route changed (a USB interface plugged
//! in or out). The engine opens its input once, with the channel count the
//! session had then, so a new route needs the audio reopened. The system's
//! own notice for a plugged-in device does not reach the streams, so the
//! route is read now and then and compared.

use std::time::{Duration, Instant};

/// How often the route is read.
pub(crate) const CHECK: Duration = Duration::from_secs(1);

/// The route as one line for the log and for comparing:
/// `48000 Hz | in 4: Name [USBAudio] 4ch | out 4: Name [USBAudio] 4ch`.
pub(crate) fn describe(rate: f64, inputs: (u16, &[String]), outputs: (u16, &[String])) -> String {
    let side = |label: &str, (channels, ports): (u16, &[String])| {
        let list = if ports.is_empty() {
            "none".to_owned()
        } else {
            ports.join(", ")
        };
        format!("{label} {channels}: {list}")
    };
    format!(
        "{rate:.0} Hz | {} | {}",
        side("in", inputs),
        side("out", outputs)
    )
}

/// Whether a route line (`describe`) is one the audio can run on: a rate
/// above 0 and an output. A route that is still moving reads 0 Hz or no
/// output; the audio waits for the next read instead of starting on it.
pub(crate) fn settled(route: &str) -> bool {
    let rate = route
        .split(" Hz")
        .next()
        .and_then(|r| r.trim().parse::<f64>().ok());
    let output = route.split("| out ").nth(1);
    rate.is_some_and(|r| r > 0.0)
        && output.is_some_and(|o| !o.starts_with("0:") && !o.trim_end().ends_with(": none"))
}

/// Remembers the last route seen.
#[derive(Debug)]
pub(crate) struct RouteWatch {
    seen: Option<String>,
    /// A different route seen once: it counts when the next read agrees.
    pending: Option<String>,
    checked: Instant,
}

impl RouteWatch {
    pub(crate) fn new() -> Self {
        Self {
            seen: None,
            pending: None,
            checked: Instant::now(),
        }
    }

    /// The next route seen is the starting point again.
    pub(crate) fn forget(&mut self) {
        (self.seen, self.pending) = (None, None);
    }

    /// True once per `CHECK` interval: time to read the route.
    pub(crate) fn due(&mut self) -> bool {
        if self.checked.elapsed() < CHECK {
            return false;
        }
        self.checked = Instant::now();
        true
    }

    /// True when `now` differs from the route seen before and the next read
    /// agrees (a route that is still moving is not acted on). The first
    /// route seen is the starting point, not a change; one that is not
    /// `settled` is ignored.
    pub(crate) fn changed(&mut self, now: &str) -> bool {
        if !settled(now) {
            return false;
        }
        let Some(seen) = &self.seen else {
            self.seen = Some(now.to_owned());
            return false;
        };
        if seen == now {
            self.pending = None;
            return false;
        }
        if self.pending.as_deref() == Some(now) {
            self.seen = self.pending.take();
            return true;
        }
        self.pending = Some(now.to_owned());
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_route_is_not_a_change_a_different_one_is_once_it_holds() {
        let (a, b) = (
            "48000 Hz | in 0: none | out 2: Speaker [Speaker] 2ch",
            "44100 Hz | in 6: S4 [USBAudio] 6ch | out 4: S4 [USBAudio] 4ch",
        );
        let mut watch = RouteWatch::new();
        assert!(!watch.changed(a));
        assert!(!watch.changed(a));
        assert!(!watch.changed(b), "seen once: still moving");
        assert!(watch.changed(b), "seen twice: it holds");
        assert!(!watch.changed(b));
        assert!(!watch.changed(a));
        assert!(!watch.changed(b), "a flicker back and forth is no change");
        assert!(!watch.changed(a));
        assert!(watch.changed(a));
    }

    #[test]
    fn a_forgotten_route_starts_again_without_a_change() {
        let mut watch = RouteWatch::new();
        assert!(!watch.changed("48000 Hz | in 0: none | out 2: Speaker [Speaker] 2ch"));
        watch.forget();
        let headphones = "44100 Hz | in 0: none | out 2: Headphones [Headphones] 2ch";
        assert!(!watch.changed(headphones));
        assert!(!watch.changed(headphones), "the new starting point");
    }

    #[test]
    fn a_route_without_a_rate_or_an_output_is_not_settled() {
        assert!(settled(
            "48000 Hz | in 0: none | out 2: Speaker [Speaker] 2ch"
        ));
        assert!(!settled(
            "0 Hz | in 6: S4 [USBAudio] 6ch | out 4: S4 [USBAudio] 4ch"
        ));
        assert!(!settled(
            "48000 Hz | in 1: Mic [MicrophoneBuiltIn] 1ch | out 2: none"
        ));
        assert!(!settled("48000 Hz | in 1: none | out 0: none"));
        assert!(!settled("nonsense"));
        let mut watch = RouteWatch::new();
        assert!(!watch.changed("0 Hz | in 0: none | out 2: none"));
        assert!(
            watch.seen.is_none(),
            "an unsettled route is no starting point"
        );
    }

    #[test]
    fn a_route_reads_as_one_line_with_both_sides() {
        let usb = ["S4 [USBAudio] 4ch".to_owned()];
        assert_eq!(
            describe(48_000.0, (4, &usb), (4, &usb)),
            "48000 Hz | in 4: S4 [USBAudio] 4ch | out 4: S4 [USBAudio] 4ch"
        );
        assert_eq!(
            describe(
                44_100.0,
                (0, &[]),
                (2, &["Speaker [Speaker] 2ch".to_owned()])
            ),
            "44100 Hz | in 0: none | out 2: Speaker [Speaker] 2ch"
        );
    }

    #[test]
    fn the_check_is_not_due_right_after_a_read() {
        let mut watch = RouteWatch::new();
        assert!(!watch.due());
    }
}

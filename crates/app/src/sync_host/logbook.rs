//! The one log of the Fades Sync page: time-stamped lines of what happened
//! (connections, each discovery server's answer, this network, relays,
//! errors, devices accepted or rejected, rounds and audio files), the last
//! [`LOG_LINES`] of them. A line said again right after itself is counted,
//! not repeated. Only what the node and the host say goes in: device IDs
//! (short), addresses and plain reasons; never a key or a certificate.

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use fades_bep::NodeEvent;

/// The most lines kept; the oldest go first.
pub(crate) const LOG_LINES: usize = 500;

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    /// The local time it was said at, `HH:MM:SS`.
    pub clock: String,
    pub text: String,
    /// How many times it was said in a row (1: once).
    pub times: u32,
}

impl Line {
    /// The line as shown and copied: "14:03:07  Connected to iPad (x3)".
    pub fn shown(&self) -> String {
        if self.times > 1 {
            format!("{}  {} (x{})", self.clock, self.text, self.times)
        } else {
            format!("{}  {}", self.clock, self.text)
        }
    }
}

/// The last lines, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Logbook {
    lines: VecDeque<Line>,
}

/// `at` as local `HH:MM:SS`.
pub(crate) fn clock_of(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let s = fades_library::clock::LocalTime::from_unix(secs).seconds;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

impl Logbook {
    /// Adds `text`, said at `at`.
    pub fn add(&mut self, at: SystemTime, text: impl AsRef<str>) {
        self.add_at(clock_of(at), text.as_ref());
    }

    /// Adds `text` at the clock time `clock`: a line the same as the last
    /// one counts once more (with the newer time).
    pub fn add_at(&mut self, clock: String, text: &str) {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.lines.back_mut()
            && last.text == text
        {
            last.times = last.times.saturating_add(1);
            last.clock = clock;
            return;
        }
        // The same lines go to the program's log, so a run that nobody
        // watches can be read afterwards.
        log::info!("fades sync: {text}");
        if self.lines.len() == LOG_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(Line {
            clock,
            text,
            times: 1,
        });
    }

    /// A node event, when it is worth a line: every one but the dialling
    /// itself (its failure is told).
    pub fn node_event(&mut self, at: SystemTime, event: &NodeEvent) {
        if !matches!(event, NodeEvent::Dialing { .. }) {
            self.add(at, event.message());
        }
    }

    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.lines.iter()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The whole log as text, one line each, oldest first (Copy log).
    pub fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&line.shown());
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(log: &mut Logbook, clock: &str, text: &str) {
        log.add_at(clock.to_owned(), text);
    }

    #[test]
    fn the_log_keeps_the_last_lines_and_counts_repeats() {
        let mut log = Logbook::default();
        add(&mut log, "10:00:00", "Connected to iPad");
        add(&mut log, "10:00:05", "Connected to iPad");
        add(&mut log, "10:00:09", "  ");
        add(&mut log, "10:01:00", "Disconnected from ABCDEFG: closed");
        let shown: Vec<String> = log.lines().map(Line::shown).collect();
        assert_eq!(
            shown,
            [
                "10:00:05  Connected to iPad (x2)",
                "10:01:00  Disconnected from ABCDEFG: closed"
            ]
        );
        assert_eq!(
            log.text(),
            "10:00:05  Connected to iPad (x2)\n10:01:00  Disconnected from ABCDEFG: closed\n"
        );
        for n in 0..(LOG_LINES + 20) {
            add(&mut log, "11:00:00", &format!("line {n}"));
        }
        assert_eq!(log.len(), LOG_LINES, "bounded");
        assert_eq!(
            log.lines().next().map(|l| l.text.as_str()),
            Some("line 20"),
            "the oldest went first"
        );
    }

    #[test]
    fn node_events_are_logged_but_not_the_dialling() {
        let mut log = Logbook::default();
        let peer = fades_bep::DeviceId::from_bytes([4; 32]);
        let at = SystemTime::UNIX_EPOCH;
        log.node_event(
            at,
            &NodeEvent::Dialing {
                peer,
                addr: "tcp://1.2.3.4:22000".into(),
            },
        );
        assert_eq!(log.len(), 0);
        log.node_event(
            at,
            &NodeEvent::DiscoveryFailed {
                server: "discovery.example.net".into(),
                reason: "timed out".into(),
            },
        );
        let line = log.lines().next().expect("a line");
        assert_eq!(
            line.text,
            "Discovery server discovery.example.net: timed out"
        );
        assert_eq!(line.clock.len(), 8, "HH:MM:SS");
    }
}
